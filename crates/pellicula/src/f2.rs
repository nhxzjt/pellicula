//! Reading format 2 videos (FORMAT-2.md).
//!
//! The writer is in `ops::encode`. Reading: find out which format a video is
//! in, read its first body frame and its last frames (the final marker and the
//! header copy), then either read the frames in order through [`Reader2`] or,
//! to list a video or take some files out of it, jump to the frames the table
//! and the files lie in ([`SeekSource`]).

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use pellicula_archive::container2::{self, Entry, Index};
use pellicula_codec::{
    Anchor, COPY_PARITY, DecodeStats, FRAME_LEN, Layout, LossMap, Plan2, Reader2, Salvage2,
    SeekSource, StreamInfo, VideoAt, VideoSource as FrameSource, frame_version, probe_tail,
};

use crate::ffmpeg::VideoReader;
use crate::film::Damage;
use crate::meter::Meter;
use crate::ops::{
    Damaged, Health, LossReport, Recovered, explain, into_place, open_stream, open_stream_seekable,
};
use crate::probe;
use crate::reason::reason;
use crate::vols::{Frames, Multi, Part, Set, label};

/// How many video frames to look at before giving up on finding a header.
const DETECT_FRAMES: u64 = 3000;

/// The version of the first frame that reads within a few frames after the cards of a leader.
fn version_after_cards(ffmpeg: &OsStr, input: &Path, meter: &Meter) -> Option<u8> {
    let mut video = VideoReader::open_at(ffmpeg, input, crate::vols::cards_end()).ok()?;
    let mut luma = vec![0u8; FRAME_LEN];
    for read in 1..=4u64 {
        if !video.read(&mut luma).ok()? {
            break;
        }
        video.show_on(meter, &luma);
        if let Some(version) = frame_version(&luma) {
            meter.add(8 + read);
            return (version == 2).then_some(2);
        }
    }
    None
}

/// The format a video is in: the version of the first frame whose header
/// envelope reads, within the first frames. `None` if there is none.
pub(crate) fn detect(ffmpeg: &OsStr, input: &Path, meter: &Meter) -> Result<Option<u8>> {
    let mut video = VideoReader::open(ffmpeg, input)?;
    let mut luma = vec![0u8; FRAME_LEN];
    for read in 1..=DETECT_FRAMES {
        if !video.read(&mut luma)? {
            break;
        }
        video.show_on(meter, &luma);
        if read == 8 && frame_version(&luma).is_none() {
            // still pictures so far: the cards of the leader, which end after CARDS_END seconds
            if let Some(version) = version_after_cards(ffmpeg, input, meter) {
                return Ok(Some(version));
            }
        }
        if let Some(version) = frame_version(&luma) {
            // format 1 counts its own frames from the start; format 2 counts these as read
            if version == 2 {
                meter.add(8 + read);
            }
            return Ok(Some(version));
        }
    }
    Ok(None)
}

/// The format of a set of videos: that of the first one in which a frame can be read, so that
/// a first volume that is damaged beyond reading does not hide the others.
pub(crate) fn detect_any(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Option<u8>> {
    let mut failure = None;
    for input in inputs {
        match detect(ffmpeg, input, meter) {
            Ok(Some(version)) => return Ok(Some(version)),
            Ok(None) => {}
            Err(e) => failure = Some(e),
        }
    }
    match failure {
        Some(e) if inputs.len() == 1 => Err(e),
        _ => Ok(None),
    }
}

/// Where the first and the last body frame of a video were seen while probing.
struct Edges {
    /// Video frames before the first body frame, and its sequence number.
    first: (u64, u64),
    /// Its time in seconds, where the probe worked it out (else the number over the frame rate).
    first_time: Option<f64>,
    /// Seconds before the end where the last stretch began, video frames of that stretch
    /// before the last body frame, and its sequence number.
    last: Option<(f64, u64, u64)>,
}

/// The last frames of one video, in windows that widen until the thing looked for is in one:
/// the final marker (the last volume has it) or just a last body frame (the others).
fn probe_end(
    ffmpeg: &OsStr,
    path: &Path,
    head: &pellicula_codec::Header2,
    meter: &Meter,
    want_end: bool,
) -> Result<(pellicula_codec::Tail, f64)> {
    let fps = probe::timing(ffmpeg, path).map_or(30.0, |(_, fps)| fps);
    let mut seconds = 13.0 * f64::from(head.hold) / fps + 0.5;
    let mut last = None;
    let mut widened = false;
    for _ in 0..4 {
        let tail = probe_tail(
            Frames::new(VideoReader::open_tail(ffmpeg, path, seconds)?, Some(meter)),
            head,
        );
        let found = if want_end { tail.stream_len.is_some() } else { tail.last_body.is_some() };
        if found {
            // the end of the stream is there but no body frame before it (the last frames are
            // lost): look once more, in a window four times as long, for one to measure from
            if want_end && tail.last_body.is_none() && !widened {
                widened = true;
                last = Some((tail, seconds));
                seconds *= 4.0;
                continue;
            }
            return Ok((tail, seconds));
        }
        last = Some((tail, seconds));
        seconds *= 4.0;
    }
    last.context("no window of the video could be read")
}

/// What the videos say about their stream: from the first body frame of the first and the last
/// frames of the last (the final marker and the header copy), and the edges of every volume.
fn probe(ffmpeg: &OsStr, set: &Set, meter: &Meter) -> Result<(StreamInfo, Vec<Edges>)> {
    let head = set.first().header;
    let layout = Layout::from_profile(head.profile).context("unsupported cell size")?;
    let info = |stream_len: u64, copy: Vec<Option<Vec<u8>>>| StreamInfo {
        layout,
        stream_id: head.stream_id,
        k: head.k,
        m: head.m,
        depth: head.depth,
        hold: head.hold,
        stream_len,
        copy,
    };
    let mut edges = Vec::new();
    let mut found = None;
    for (i, volume) in set.volumes.iter().enumerate() {
        let is_last = i + 1 == set.volumes.len();
        let (tail, seconds) = probe_end(ffmpeg, &volume.path, &head, meter, is_last)?;
        edges.push(Edges {
            first: (volume.first_index, volume.first_seq()),
            first_time: volume.first_time,
            last: tail.last_body.map(|(seq, index)| (seconds, index, seq)),
        });
        if is_last {
            found = tail.stream_len.map(|len| info(len, tail.copy));
        }
    }
    match found {
        Some(info) => Ok((info, edges)),
        None => Err(EndMissing(Box::new(info(0, Vec::new()))).into()),
    }
}

/// The video has no final frame: the length of the stream is not known and the table is gone.
/// What is known of the stream is kept, for reading it from the start.
#[derive(Debug)]
struct EndMissing(Box<StreamInfo>);

impl std::fmt::Display for EndMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the end of the video is missing or unreadable: the length of the stream is not \
             known and the table is gone (`decode` still writes the files that are complete)",
        )
    }
}

impl std::error::Error for EndMissing {}

fn end_is_missing(error: &anyhow::Error) -> Option<StreamInfo> {
    error.downcast_ref::<EndMissing>().map(|e| (*e.0).clone())
}

/// Frames of a video from any time on, for [`SeekSource`].
struct At<'m> {
    ffmpeg: OsString,
    input: PathBuf,
    meter: &'m Meter,
}

impl<'m> VideoAt for At<'m> {
    type Frames = Frames<'m>;

    fn open_at(&mut self, start: f64) -> io::Result<Frames<'m>> {
        let video =
            VideoReader::open_at(&self.ffmpeg, &self.input, start).map_err(io::Error::other)?;
        Ok(Frames::new(video, Some(self.meter)))
    }
}

/// Why a read through the table did not work.
enum Failure {
    /// The table or the timing was not usable: the stream can still be read from the start.
    Fallback(anyhow::Error),
    /// Nothing can be done: wrong key, cancelled, no video.
    Fatal(anyhow::Error),
}

impl Failure {
    fn error(&self) -> &anyhow::Error {
        match self {
            Self::Fallback(e) | Self::Fatal(e) => e,
        }
    }

    fn into_error(self) -> anyhow::Error {
        match self {
            Self::Fallback(e) | Self::Fatal(e) => e,
        }
    }
}

/// A reader that jumps to the frames it needs, in the volume that holds each.
fn seek_reader<'m>(
    ffmpeg: &OsStr,
    set: &Set,
    meter: &'m Meter,
) -> Result<(StreamInfo, Reader2<Multi<At<'m>>>), Failure> {
    let (info, edges) = probe(ffmpeg, set, meter).map_err(Failure::Fatal)?;
    let mut parts = Vec::new();
    // Where the last body frame of a volume is when none could be read at its end: one before the
    // volume that follows it, or the last of the stream, as the table says; and how far before the
    // end of the video it lies (the header copy comes after it, in the last volume).
    let total = info.plan().map(|plan| plan.total_frames());
    let guess = |i: usize| -> (Option<u64>, u64) {
        match set.volumes.get(i + 1) {
            Some(next) => (Some(next.first_seq().saturating_sub(1)), 0),
            None => {
                (total.map(|t| t.saturating_sub(1)), u64::try_from(info.copy.len()).unwrap_or(0))
            }
        }
    };
    let seeker = |path: &Path,
                  edge: &Edges,
                  guess: (Option<u64>, u64)|
     -> Result<SeekSource<At<'m>>, Failure> {
        let Some((duration, fps)) = probe::timing(ffmpeg, path) else {
            return Err(Failure::Fallback(anyhow::anyhow!(
                "the length and frame rate of the video could not be read (ffprobe is needed to \
                 read only a part of a video)"
            )));
        };
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
        let at = |index: u64| index as f64 / fps;
        let first =
            Anchor { time: edge.first_time.unwrap_or_else(|| at(edge.first.0)), seq: edge.first.1 };
        let last = if let Some((seconds, index, seq)) = edge.last {
            Anchor { time: (duration - seconds).max(0.0) + at(index), seq }
        } else {
            // nothing of the end could be read: the frames there are lost. The stream says where
            // its last frame is, and a wrong guess of the time only costs a jump more.
            #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
            let gap = guess.1 as f64 * f64::from(info.hold) / fps;
            Anchor {
                time: (duration - gap).max(first.time),
                seq: guess.0.unwrap_or(first.seq).max(first.seq),
            }
        };
        if let Some(window) = meter.window() {
            window.anchor(path, first, last);
        }
        let video = At { ffmpeg: ffmpeg.to_owned(), input: path.to_owned(), meter };
        Ok(SeekSource::new(video, info.clone(), first, last, fps, duration))
    };
    for (i, (volume, edge)) in set.volumes.iter().zip(&edges).enumerate() {
        let src = seeker(&volume.path, edge, guess(i))?;
        // a second copy that cannot be used is no loss: it is only a help
        let spare = set.spares.get(&i).and_then(|copy| {
            let (tail, seconds) =
                probe_end(ffmpeg, &copy.path, &set.first().header, meter, false).ok()?;
            let edge = Edges {
                first: (copy.first_index, copy.first_seq()),
                first_time: copy.first_time,
                last: tail.last_body.map(|(seq, index)| (seconds, index, seq)),
            };
            seeker(&copy.path, &edge, guess(i)).ok()
        });
        // the sequence numbers this volume answers for: from its own first frame (the whole
        // start for volume 0 or a video alone) to where the next volume begins, or, when volumes
        // lie between, to its own last frame
        let start =
            if i == 0 && (set.is_one() || volume.number == 0) { 0 } else { volume.first_seq() };
        let end = match set.volumes.get(i + 1) {
            None => u64::MAX,
            Some(next) if next.number == volume.number.saturating_add(1) => next.first_seq(),
            Some(next) => {
                edge.last.map_or(next.first_seq(), |(_, _, seq)| seq + 1).min(next.first_seq())
            }
        };
        parts.push(Part { start, end, source: src, spare });
    }
    let reader =
        Reader2::new(info.clone(), Multi::new(parts)).map_err(|e| Failure::Fatal(e.into()))?;
    Ok((info, reader))
}

/// The table of contents of the video, read from the end of the stream.
fn open_table<'m>(
    ffmpeg: &OsStr,
    set: &Set,
    identities: &[Box<dyn age::Identity>],
    meter: &'m Meter,
    check_head: bool,
) -> Result<(StreamInfo, impl Read + Seek + use<'m>, Index, Vec<Entry>), Failure> {
    let (info, reader) = seek_reader(ffmpeg, set, meter)?;
    let (stream, index, entries) = table_through(&info, reader, identities, check_head)?;
    Ok((info, stream, index, entries))
}

/// The table of contents through any reader of the stream.
fn table_through<S: pellicula_codec::BodySource>(
    info: &StreamInfo,
    reader: Reader2<S>,
    identities: &[Box<dyn age::Identity>],
    check_head: bool,
) -> Result<(impl Read + Seek + use<S>, Index, Vec<Entry>), Failure> {
    let mut stream = open_stream_seekable(reader, identities).map_err(|e| {
        // a wrong key stays wrong when the whole video is read; anything else may be the seeking
        let is_key = e.chain().any(|c| c.downcast_ref::<age::DecryptError>().is_some());
        if is_key || crate::meter::is_cancelled(&e) {
            Failure::Fatal(e)
        } else {
            Failure::Fallback(e)
        }
    })?;
    let fallback = |e| Failure::Fallback(explain(e));
    let total =
        stream.seek(SeekFrom::End(0)).map_err(|e| Failure::Fallback(anyhow::Error::new(e)))?;
    let index = if check_head {
        Index::open(&mut stream, total, Some(info.stream_id))
    } else {
        Index::open_without_head(&mut stream, total)
    }
    .map_err(fallback)?;
    let mut entries = Vec::new();
    index
        .entries(&mut stream, |e| {
            entries.push(e);
            Ok(())
        })
        .map_err(fallback)?;
    Ok((stream, index, entries))
}

fn stats_for(info: &StreamInfo, meter: &Meter) -> DecodeStats {
    DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        video_frames: meter.frames_read(),
        ..DecodeStats::default()
    }
}

fn source<'m>(
    ffmpeg: &OsStr,
    set: &Set,
    info: &StreamInfo,
    meter: Option<&'m Meter>,
) -> Result<FrameSource<Frames<'m>>> {
    let frames = Frames::chain(ffmpeg, &set.paths(), meter)?;
    Ok(FrameSource::new(frames, info.clone()))
}

fn stats_of(info: &StreamInfo, reader: &Reader2<impl pellicula_codec::BodySource>) -> DecodeStats {
    let s = reader.stats();
    DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        rebuilt_frames: s.rebuilt,
        good_frames: s.fetched,
        ..DecodeStats::default()
    }
}

/// The data frame a read failed on, if it failed because a frame is lost beyond repair.
fn lost_frame(error: &anyhow::Error) -> Option<u64> {
    error.chain().find_map(|cause| {
        let io = cause.downcast_ref::<io::Error>()?;
        io.get_ref()?.downcast_ref::<pellicula_codec::FrameLost>().map(|f| f.0)
    })
}

/// Where in the video each body frame was seen: one pass over every frame.
struct Seen {
    good: Vec<bool>,
    at: Vec<u64>,
    fps: f64,
    hold: u8,
    /// The video frame, counted over all volumes, where each volume begins, and its number.
    volumes: Vec<(u64, u16)>,
    /// Stretches of sequence numbers that lie in volumes that are not there: first and one past
    /// the last number, and the volumes it can be.
    gone: Vec<(u64, u64, Vec<u16>)>,
}

/// Where a lost frame lies.
enum Spot {
    /// In a volume that is not there (one of these).
    Gone(Vec<u16>),
    /// In a video: the number of its volume (`None` if the video is alone) and the seconds in it.
    In(Option<u16>, f64),
}

impl Seen {
    fn scan(ffmpeg: &OsStr, set: &Set, info: &StreamInfo, meter: &Meter) -> Result<Self> {
        let plan = info.plan().context("impossible group shape")?;
        let total = plan.total_frames();
        ensure!(total <= 1 << 25, "the video holds more frames than the map can follow");
        let size = usize::try_from(total).context("too many frames")?;
        let mut good = vec![false; size];
        let mut at = vec![u64::MAX; size];
        let payload = info.layout.payload_len();
        let frames = Frames::chain(ffmpeg, &set.paths(), Some(meter))?;
        let marks = frames.starts();
        let mut scan = FrameSource::new(frames, info.clone());
        while let Some((seq, body, when)) = scan.next_body_at()? {
            if let Some(slot) = usize::try_from(seq).ok().filter(|&i| i < size) {
                good[slot] = body.is_some_and(|b| b.len() == payload);
                at[slot] = when;
                if let Some(window) = meter.window().filter(|_| !good[slot]) {
                    window.hurt_here();
                }
            }
        }
        let fps = probe::timing(ffmpeg, &set.first().path).map_or(30.0, |(_, fps)| fps);
        let starts: Vec<u64> = marks.lock().map(|m| m.clone()).unwrap_or_default();
        let volumes: Vec<(u64, u16)> =
            std::iter::once(0).chain(starts).zip(set.volumes.iter().map(|v| v.number)).collect();
        // the last body frame seen in each volume, to tell where the missing volumes begin
        let mut last_seen = vec![None::<u64>; volumes.len()];
        for (seq, &when) in (0u64..).zip(&at) {
            if when != u64::MAX {
                let v = volumes.iter().rposition(|&(start, _)| start <= when).unwrap_or(0);
                last_seen[v] = Some(last_seen[v].map_or(seq, |l| l.max(seq)));
            }
        }
        let mut gone = Vec::new();
        for i in 0..set.volumes.len() {
            let numbers = set.missing_between(i);
            if numbers.is_empty() {
                continue;
            }
            let from = i.checked_sub(1).and_then(|p| last_seen[p]).map_or(0, |l| l + 1);
            gone.push((from, set.volumes[i].first_seq(), numbers));
        }
        Ok(Self { good, at, fps, hold: info.hold, volumes, gone })
    }

    /// The video frame, counted over every volume, where body frame `seq` stands, from the
    /// frames around it (a cut breaks any straight line).
    fn frame_of(&self, seq: u64) -> f64 {
        let total = u64::try_from(self.at.len()).unwrap_or(u64::MAX);
        let index = |s: u64| usize::try_from(s).ok().and_then(|i| self.at.get(i)).copied();
        let before = (0..seq).rev().find(|&s| index(s).is_some_and(|a| a != u64::MAX));
        let after = (seq + 1..total).find(|&s| index(s).is_some_and(|a| a != u64::MAX));
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
        match (before, after) {
            (Some(b), Some(a)) => {
                let (ab, aa) = (index(b).unwrap_or(0) as f64, index(a).unwrap_or(0) as f64);
                ab + (seq - b) as f64 * (aa - ab) / (a - b) as f64
            }
            (Some(b), None) => {
                index(b).unwrap_or(0) as f64 + (seq - b) as f64 * f64::from(self.hold)
            }
            (None, Some(a)) => {
                (index(a).unwrap_or(0) as f64 - (a - seq) as f64 * f64::from(self.hold)).max(0.0)
            }
            (None, None) => 0.0,
        }
    }

    /// Seconds into the video where body frame `seq` stands (into its volume, if there are
    /// several).
    fn seconds(&self, seq: u64) -> f64 {
        match self.spot(seq) {
            Spot::In(_, seconds) => seconds,
            Spot::Gone(_) => 0.0,
        }
    }

    fn spot(&self, seq: u64) -> Spot {
        if let Some((_, _, numbers)) = self.gone.iter().find(|g| g.0 <= seq && seq < g.1) {
            return Spot::Gone(numbers.clone());
        }
        let frame = self.frame_of(seq);
        if self.volumes.len() == 1 {
            return Spot::In(None, frame / self.fps);
        }
        #[allow(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            clippy::cast_sign_loss,
            clippy::cast_possible_truncation
        )]
        let whole = frame.max(0.0) as u64;
        let v = self.volumes.iter().rposition(|&(start, _)| start <= whole).unwrap_or(0);
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
        let local = (frame - self.volumes[v].0 as f64).max(0.0);
        Spot::In(Some(self.volumes[v].1), local / self.fps)
    }

    /// Where the loss of body frame `seq` is, in words.
    fn phrase(&self, seq: u64) -> String {
        match self.spot(seq) {
            Spot::Gone(numbers) => gone_phrase(&numbers),
            Spot::In(None, seconds) => format!("lost at {} of the video", clock(seconds)),
            Spot::In(Some(number), seconds) => {
                format!("lost at {} of volume {}", clock(seconds), label(number))
            }
        }
    }
}

/// "in volume 2, which is missing", or the volumes it can be.
fn gone_phrase(numbers: &[u16]) -> String {
    match numbers {
        [one] => format!("in volume {}, which is missing", label(*one)),
        many => {
            let list = many.iter().map(|n| label(*n).to_string()).collect::<Vec<_>>().join(", ");
            format!("in one of the missing volumes {list}")
        }
    }
}

/// Files that were not given back, with where in the video the loss is.
fn name_damaged(
    ffmpeg: &OsStr,
    set: &Set,
    info: &StreamInfo,
    meter: &Meter,
    lost: Vec<(String, u64, u64)>,
) -> Vec<Damaged> {
    let seen = if lost.is_empty() { None } else { Seen::scan(ffmpeg, set, info, meter).ok() };
    let plan = info.plan();
    if let Some((seen, plan)) = seen.as_ref().zip(plan.as_ref()) {
        losses(info, plan, seen).settle(meter, seen);
    }
    lost.into_iter()
        .map(|(path, size, frame)| {
            let at = seen.as_ref().zip(plan.as_ref()).and_then(|(seen, plan)| {
                let (_, _, _, seq) = plan.locate_data(frame)?;
                Some(seen.phrase(seq))
            });
            Damaged { path, size, at }
        })
        .collect()
}

struct Losses {
    map: LossMap,
    runs: Vec<(u64, u64)>,
    beyond: std::collections::HashSet<u64>,
}

fn losses(info: &StreamInfo, plan: &Plan2, seen: &Seen) -> Losses {
    let copy_data = info
        .copy
        .len()
        .checked_sub(usize::from(COPY_PARITY))
        .filter(|&kh| info.copy.iter().filter(|f| f.is_some()).count() >= kh);
    let copy_covers = copy_data.map_or(0, |kh| u64::try_from(kh).unwrap_or(0));
    let map = pellicula_codec::loss_map(
        plan,
        |seq| usize::try_from(seq).ok().and_then(|i| seen.good.get(i)).copied().unwrap_or(false),
        copy_covers,
    );
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for &seq in &map.lost {
        match runs.last_mut() {
            Some(run) if run.1 + 1 == seq => run.1 = seq,
            _ => runs.push((seq, seq)),
        }
    }
    let beyond = map
        .unrecoverable
        .iter()
        .filter_map(|&n| plan.locate_data(n).map(|(_, _, _, seq)| seq))
        .collect();
    Losses { map, runs, beyond }
}

impl Losses {
    fn hard(&self, (first, last): (u64, u64)) -> u64 {
        u64::try_from((first..=last).filter(|s| self.beyond.contains(s)).count()).unwrap_or(0)
    }

    fn settle(&self, meter: &Meter, seen: &Seen) {
        let Some(window) = meter.window() else { return };
        let found: Vec<(Option<u32>, Damage)> = self
            .runs
            .iter()
            .filter_map(|&run| {
                let Spot::In(volume, from) = seen.spot(run.0) else { return None };
                let to = seen.seconds(run.1) + f64::from(seen.hold) / seen.fps;
                let lost = self.hard(run);
                let rebuilt = run.1 - run.0 + 1 - lost;
                Some((volume.map(label), Damage { from, to: to.max(from), rebuilt, lost }))
            })
            .collect();
        window.settle(&found);
    }
}

fn lay_files(meter: &Meter, info: &StreamInfo, entries: &[Entry]) {
    let Some((window, plan)) = meter.window().zip(info.plan()) else { return };
    let payload = u64::try_from(info.layout.payload_len()).unwrap_or(1).max(1);
    let last = plan.data_frames().saturating_sub(1);
    let seq = |plain: u64| {
        let frame = (plain / CHUNK * CHUNK_CIPHER + plain % CHUNK) / payload;
        plan.locate_data(frame.min(last)).map_or(0, |(_, _, _, seq)| seq)
    };
    let files = entries.iter().filter(|e| !e.dir);
    window
        .lay_files(files.map(|e| (e.path.clone(), seq(e.offset), seq(e.end().saturating_sub(1)))));
}

struct Telling<'m, S> {
    inner: S,
    meter: &'m Meter,
}

impl<S: pellicula_codec::BodySource> pellicula_codec::BodySource for Telling<'_, S> {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        let found = self.inner.payload(seq)?;
        if let Some(window) = self.meter.window().filter(|_| found.is_none()) {
            window.hurt_here();
        }
        Ok(found)
    }

    fn sequential(&self) -> bool {
        self.inner.sequential()
    }
}

/// What `extract_each` gave back.
struct Gave {
    files: u64,
    bytes: u64,
    lost: Vec<(usize, u64)>,
}

/// Give back every file of `wanted` that is whole into the new folder `partial`, through the
/// table: a file is written under its name only when all of it was read and checked, and a
/// file whose data is lost is skipped, whatever happened to the others. Directories last.
fn extract_each(
    index: &Index,
    stream: &mut (impl Read + Seek),
    wanted: &[&Entry],
    partial: &Path,
    patience: usize,
) -> Result<Gave> {
    fs::create_dir(partial).with_context(|| format!("cannot create {}", partial.display()))?;
    let scratch = container2::Scratch::beside(partial).map_err(explain)?;
    let place = |e: &Entry| e.path.split('/').fold(partial.to_owned(), |p, part| p.join(part));
    let mut gave = Gave { files: 0, bytes: 0, lost: Vec::new() };
    for (i, e) in wanted.iter().copied().enumerate().filter(|(_, e)| !e.dir) {
        let target = place(e);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        let part = scratch.path().join(i.to_string());
        match index.extract(stream, e, &part) {
            Ok(()) => {
                fs::rename(&part, &target)
                    .with_context(|| format!("cannot create {}", target.display()))?;
                gave.files += 1;
                gave.bytes += e.size;
            }
            Err(err) => {
                let _ = fs::remove_file(&part);
                let err = explain(err);
                match lost_frame(&err) {
                    Some(_) if gave.lost.len() >= patience => return Err(err.context(SeekFailed)),
                    Some(frame) => gave.lost.push((i, frame)),
                    None => return Err(err),
                }
            }
        }
    }
    // directories last, deepest first, so that the times of their contents do not undo theirs
    for e in wanted.iter().rev().copied().filter(|e| e.dir) {
        index.extract(stream, e, &place(e)).map_err(explain)?;
    }
    Ok(gave)
}

/// Jumping to the frames did not work (timing unknown, a damaged index, a table that cannot be
/// reached this way): the video may still be readable from the start.
#[derive(Debug)]
struct SeekFailed;

impl std::fmt::Display for SeekFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("reading only part of the video did not work")
    }
}

/// Nothing at all could be given back: no folder is made.
#[derive(Debug)]
struct NothingWhole;

impl std::fmt::Display for NothingWhole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no file could be given back whole")
    }
}

impl std::error::Error for NothingWhole {}

/// The table cannot be read: walk the records from the head through the seekable stream, step
/// over every file whose data is lost (its record's head says where the next one starts) and
/// give back the ones that are whole.
fn walk_records(
    ffmpeg: &OsStr,
    set: &Set,
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    let (info, reader) = seek_reader(ffmpeg, set, meter).map_err(Failure::into_error)?;
    walk_through(ffmpeg, set, &info, reader, output, identities, max_bytes, meter)
}

/// [`walk_records`] over any reader of the stream.
#[allow(clippy::too_many_arguments)]
fn walk_through<S: pellicula_codec::BodySource>(
    ffmpeg: &OsStr,
    set: &Set,
    info: &StreamInfo,
    reader: Reader2<S>,
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    let mut stream = open_stream_seekable(reader, identities)?;
    let mut found = None;
    let placed = into_place(output, |partial| {
        let lost =
            |e: &io::Error| e.get_ref()?.downcast_ref::<pellicula_codec::FrameLost>().map(|f| f.0);
        let walked = container2::salvage_seek(
            &mut stream,
            partial,
            max_bytes,
            Some(info.stream_id),
            &lost,
            |_, _| {},
        )
        .map_err(explain)?;
        let nothing = walked.files.is_empty() && walked.dirs == 0;
        found = Some(walked);
        if nothing { Err(NothingWhole.into()) } else { Ok(()) }
    });
    let walked = match (placed, found) {
        (Ok(()), Some(w)) => w,
        (Err(e), Some(w)) if e.downcast_ref::<NothingWhole>().is_some() => w,
        (Err(e), _) => return Err(e),
        (Ok(()), None) => bail!("nothing was recovered"),
    };
    Ok(Recovered {
        files: u64::try_from(walked.files.len()).unwrap_or(u64::MAX),
        bytes: walked.files.iter().map(|f| f.1).sum(),
        stats: stats_for(info, meter),
        listed_frames: None,
        damaged: name_damaged(ffmpeg, set, info, meter, walked.damaged),
        names_lost: walked.lost_head,
    })
}

/// Every body frame of a video, read once and kept in a scratch file: the slow way to the
/// table and the files when jumping about in the video did not work. Memory: one number for
/// each frame.
struct Stored {
    file: fs::File,
    at: std::sync::Arc<std::collections::HashMap<u64, u64>>,
    len: usize,
}

impl Stored {
    /// Another reader of the same frames (one at a time uses the file: every read seeks first).
    fn share(&self) -> io::Result<Self> {
        Ok(Self { file: self.file.try_clone()?, at: self.at.clone(), len: self.len })
    }
}

impl pellicula_codec::BodySource for Stored {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        let Some(&at) = self.at.get(&seq) else { return Ok(None) };
        self.file.seek(SeekFrom::Start(at))?;
        let mut body = vec![0u8; self.len];
        self.file.read_exact(&mut body)?;
        Ok(Some(body))
    }

    fn sequential(&self) -> bool {
        false
    }
}

/// Read the whole video once, in order, and keep what could be read of every body frame in
/// `file`.
fn store(
    ffmpeg: &OsStr,
    set: &Set,
    info: &StreamInfo,
    meter: &Meter,
    file: fs::File,
) -> Result<Stored> {
    let mut writer = io::BufWriter::new(file);
    let mut at = std::collections::HashMap::new();
    let (mut end, mut len) = (0u64, 0usize);
    let copies: Vec<PathBuf> = set.spares.values().map(|v| v.path.clone()).collect();
    for paths in [set.paths(), copies].into_iter().filter(|p| !p.is_empty()) {
        let mut frames =
            FrameSource::new(Frames::chain(ffmpeg, &paths, Some(meter))?, info.clone());
        while let Some((seq, body)) = frames.next_body()? {
            if let Some(body) = body {
                if at.contains_key(&seq) {
                    continue;
                }
                len = body.len();
                writer.write_all(&body)?;
                at.insert(seq, end);
                end += u64::try_from(body.len()).unwrap_or(0);
            }
        }
    }
    let file = writer.into_inner().map_err(io::IntoInnerError::into_error)?;
    Ok(Stored { file, at: std::sync::Arc::new(at), len })
}

/// Give back what the table lists, from the whole video read once (see [`store`]).
#[allow(clippy::too_many_arguments)]
fn recover_stored(
    ffmpeg: &OsStr,
    set: &Set,
    output: &Path,
    only: &[String],
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
    why: &anyhow::Error,
) -> Result<Recovered> {
    let _ = match lost_frame(why) {
        Some(_) => writeln!(
            io::stderr(),
            "note: part of this video is lost beyond repair; reading all of it once and giving \
             back the files that are whole"
        ),
        None => writeln!(
            io::stderr(),
            "note: reading only part of this video did not work ({}); reading all of it once",
            why.root_cause()
        ),
    };
    let (info, _) = probe(ffmpeg, set, meter)?;
    meter.expect_all_frames();
    let scratch = container2::Scratch::beside(output)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(scratch.path().join("frames"))
        .context("cannot make the scratch file for the frames")?;
    let stored = store(ffmpeg, set, &info, meter, file)?;
    let again = stored.share()?;
    let reader = Reader2::new(info.clone(), stored)?;
    match table_through(&info, reader, identities, false) {
        Ok((mut stream, index, entries)) => extract_picked(
            ffmpeg,
            set,
            &info,
            &mut stream,
            &index,
            &entries,
            output,
            only,
            max_bytes,
            usize::MAX,
            meter,
        ),
        Err(failure) => {
            let is_key = matches!(failure, Failure::Fatal(_));
            let error = failure.into_error();
            // the table itself is in the lost part: walk the records instead
            if !is_key && only.is_empty() && lost_frame(&error).is_some() {
                let reader = Reader2::new(info.clone(), again)?;
                walk_through(ffmpeg, set, &info, reader, output, identities, max_bytes, meter)
            } else {
                Err(error)
            }
        }
    }
}

/// Read the table and give back every file that is whole (see [`extract_each`]).
fn recover_whole(
    ffmpeg: &OsStr,
    set: &Set,
    output: &Path,
    only: &[String],
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    let can_keep = |info: &StreamInfo| room_for_all(info, output);
    // the head may be in the lost part: the table is bound to the data by age, not by it
    let table = open_table(ffmpeg, set, identities, meter, false);
    let (info, mut stream, index, entries) = match table {
        Ok(found) => found,
        Err(failure) => {
            let is_fallback = matches!(failure, Failure::Fallback(_));
            let error = failure.into_error();
            // the table itself is in the lost part: walk the records instead
            return if only.is_empty() && lost_frame(&error).is_some() {
                walk_records(ffmpeg, set, output, identities, max_bytes, meter)
            } else if is_fallback {
                Err(error.context(SeekFailed))
            } else {
                Err(error)
            };
        }
    };
    extract_picked(
        ffmpeg,
        set,
        &info,
        &mut stream,
        &index,
        &entries,
        output,
        only,
        max_bytes,
        if can_keep(&info) { PATIENCE } else { usize::MAX },
        meter,
    )
}

const PATIENCE: usize = 1;

fn room_for_all(info: &StreamInfo, output: &Path) -> bool {
    let data = info.data_frames();
    let parity = data.div_ceil(u64::from(info.k.max(1))).saturating_mul(u64::from(info.m));
    let frame = u64::try_from(info.layout.payload_len()).unwrap_or(u64::MAX);
    let needed = data.saturating_add(parity).saturating_mul(frame).saturating_add(info.stream_len);
    crate::ops::default_limit(output).is_some_and(|free| free >= needed)
}

/// Give back the files of `entries` that `only` names (all when empty) and are whole.
#[allow(clippy::too_many_arguments)]
fn extract_picked(
    ffmpeg: &OsStr,
    set: &Set,
    info: &StreamInfo,
    stream: &mut (impl Read + Seek),
    index: &Index,
    entries: &[Entry],
    output: &Path,
    only: &[String],
    max_bytes: u64,
    patience: usize,
    meter: &Meter,
) -> Result<Recovered> {
    let picked: Vec<&Entry> =
        if only.is_empty() { entries.iter().collect() } else { select(entries, only)? };
    let total = picked.iter().filter(|e| !e.dir).try_fold(0u64, |sum, e| sum.checked_add(e.size));
    ensure!(
        total.is_some_and(|t| t <= max_bytes),
        "the files are larger than the limit of {max_bytes} bytes: what the folder has free, or \
         what --max-size allows"
    );
    let mut gave = None;
    let placed = into_place(output, |partial| {
        let g = extract_each(index, stream, &picked, partial, patience)?;
        let nothing = g.files == 0 && !g.lost.is_empty();
        gave = Some(g);
        // nothing whole: no folder is made
        if nothing { Err(NothingWhole.into()) } else { Ok(()) }
    });
    let g = match (placed, gave) {
        (Ok(()), Some(g)) => g,
        (Err(e), Some(g)) if e.downcast_ref::<NothingWhole>().is_some() => g,
        (Err(e), _) => return Err(e),
        (Ok(()), None) => bail!("nothing was recovered"),
    };
    let lost = g.lost.iter().map(|&(i, f)| (picked[i].path.clone(), picked[i].size, f)).collect();
    Ok(Recovered {
        files: g.files,
        bytes: g.bytes,
        stats: stats_for(info, meter),
        listed_frames: None,
        damaged: name_damaged(ffmpeg, set, info, meter, lost),
        names_lost: false,
    })
}

/// Recover everything a format 2 video stores, into a new directory.
pub(crate) fn decode(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    ensure!(!output.exists(), "{} already exists", output.display());
    let set = &Set::open(ffmpeg, inputs, meter)?;
    let (info, _) = match probe(ffmpeg, set, meter) {
        Ok(found) => found,
        Err(e) => match end_is_missing(&e) {
            Some(info) => {
                let walk =
                    Walk { ffmpeg, set, info: &info, output: Some(output), identities, max_bytes };
                bail!("{}", salvage(&walk, meter, |_, _| {})?);
            }
            None => return Err(e),
        },
    };
    let mut unpacked = None;
    meter.expect_all_frames();
    let linear = into_place(output, |partial| {
        let frames = Telling { inner: source(ffmpeg, set, &info, Some(meter))?, meter };
        let reader = Reader2::new(info.clone(), frames)?;
        let mut stream = open_stream(reader, identities)?;
        let summary = container2::unpack(
            &mut stream,
            Some(partial),
            max_bytes,
            Some(info.stream_id),
            |_, _| {},
        )
        .map_err(explain)?;
        unpacked = Some(summary);
        Ok(())
    });
    if let Err(e) = linear {
        // a hole that cannot be repaired: give back every file that is whole
        if lost_frame(&e).is_none() {
            return Err(e);
        }
        meter.expect_nothing();
        if room_for_all(&info, output) {
            return recover_stored(ffmpeg, set, output, &[], identities, max_bytes, meter, &e);
        }
        return match recover_whole(ffmpeg, set, output, &[], identities, max_bytes, meter) {
            Err(e) if e.downcast_ref::<SeekFailed>().is_some() => {
                recover_stored(ffmpeg, set, output, &[], identities, max_bytes, meter, &e)
            }
            other => other,
        };
    }
    let summary = unpacked.context("nothing was recovered")?;
    Ok(Recovered {
        files: summary.files,
        bytes: summary.bytes,
        stats: stats_for(&info, meter),
        listed_frames: None,
        damaged: Vec::new(),
        names_lost: false,
    })
}

/// List what a format 2 video stores, from its table: only the frames at the start
/// (the age header) and at the end of the stream are read. A table that cannot be
/// read, or a video whose timing is unknown, falls back to reading from the start.
pub(crate) fn list(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
    meter: &Meter,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Recovered> {
    let set = &Set::open(ffmpeg, inputs, meter)?;
    let mut table = open_table(ffmpeg, set, identities, meter, true);
    // the head of the stream may be in a lost part (the first volume is missing): the table at
    // the end is bound to the data by the encryption, so it can be read without it
    if table.as_ref().is_err_and(|f| lost_frame(f.error()).is_some()) {
        table = open_table(ffmpeg, set, identities, meter, false);
    }
    match table {
        Ok((info, _, _, entries)) => {
            lay_files(meter, &info, &entries);
            let (mut files, mut bytes) = (0u64, 0u64);
            for e in &entries {
                visit(&e.path, (!e.dir).then_some(e.size));
                if !e.dir {
                    files += 1;
                    bytes = bytes.saturating_add(e.size);
                }
            }
            return Ok(Recovered {
                files,
                bytes,
                stats: stats_for(&info, meter),
                listed_frames: Some(meter.done()),
                damaged: Vec::new(),
                names_lost: false,
            });
        }
        Err(Failure::Fatal(e)) => match end_is_missing(&e) {
            Some(info) => {
                let walk = Walk {
                    ffmpeg,
                    set,
                    info: &info,
                    output: None,
                    identities,
                    max_bytes: u64::MAX,
                };
                bail!("{}", salvage(&walk, meter, &mut visit)?);
            }
            None => return Err(e),
        },
        Err(Failure::Fallback(_)) => {}
    }
    let (info, _) = probe(ffmpeg, set, meter)?;
    let reader = Reader2::new(info.clone(), source(ffmpeg, set, &info, Some(meter))?)?;
    let mut stream = open_stream(reader, identities)?;
    let summary = container2::unpack(&mut stream, None, u64::MAX, Some(info.stream_id), visit)
        .map_err(|e| {
            let error = explain(e);
            match lost_frame(&error) {
                Some(frame) => anyhow::anyhow!(
                    "the table of contents cannot be read without data frame {frame}, which is \
                     lost: files after the last one listed cannot be named, there may be more"
                ),
                None => error,
            }
        })?;
    Ok(Recovered {
        files: summary.files,
        bytes: summary.bytes,
        stats: stats_for(&info, meter),
        listed_frames: None,
        damaged: Vec::new(),
        names_lost: false,
    })
}

/// The entries `only` names: each path itself, and everything below a directory.
pub(crate) fn select<'e>(entries: &'e [Entry], only: &[String]) -> Result<Vec<&'e Entry>> {
    let mut picked = vec![false; entries.len()];
    for wanted in only {
        let clean = wanted.replace('\\', "/");
        let clean = clean.trim_start_matches("./").trim_end_matches('/');
        let below = format!("{clean}/");
        let mut hit = false;
        for (e, mark) in entries.iter().zip(&mut picked) {
            if e.path == clean || e.path.starts_with(&below) {
                *mark = true;
                hit = true;
            }
        }
        ensure!(hit, "{wanted} is not in the video (see `pellicula list`)");
    }
    Ok(entries.iter().zip(picked).filter_map(|(e, keep)| keep.then_some(e)).collect())
}

/// Recover only the named files and directories, reading only the frames they lie in.
pub(crate) fn decode_only(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    only: &[String],
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    ensure!(!output.exists(), "{} already exists", output.display());
    let set = &Set::open(ffmpeg, inputs, meter)?;
    match recover_whole(ffmpeg, set, output, only, identities, max_bytes, meter) {
        Err(e) if e.downcast_ref::<SeekFailed>().is_some() => {
            // jumping did not settle: the whole video is read once and kept, then the table and
            // the files are read from that
            recover_stored(ffmpeg, set, output, only, identities, max_bytes, meter, &e)
        }
        other => other.context(
            "reading only part of the video did not work; `decode` without `--only` reads all of \
             it and is the reference",
        ),
    }
}

/// Read every data frame of a format 2 video, repairing what can be repaired.
pub(crate) fn verify(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Health> {
    let set = &Set::open(ffmpeg, inputs, meter)?;
    let (info, _) = probe(ffmpeg, set, meter)?;
    meter.expect_all_frames();
    let frames = Telling { inner: source(ffmpeg, set, &info, Some(meter))?, meter };
    let mut reader = Reader2::new(info.clone(), frames)?;
    let bytes =
        io::copy(&mut reader, &mut io::sink()).context("a data frame is lost beyond repair")?;
    let stats = DecodeStats { video_frames: meter.frames_read(), ..stats_of(&info, &reader) };
    Ok(Health { bytes, stats })
}

/// `h:mm:ss` for a number of seconds.
fn clock(seconds: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::as_conversions)]
    let whole = seconds.max(0.0) as u64;
    format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60)
}

/// What can be read of a video whose end is gone: the records from the start of the
/// stream. Complete files are written into `output` (when given); the file the data
/// stops in is not. Returns what was found and the words to tell the user.
struct Walk<'a> {
    ffmpeg: &'a OsStr,
    set: &'a Set,
    info: &'a StreamInfo,
    output: Option<&'a Path>,
    identities: &'a [Box<dyn age::Identity>],
    max_bytes: u64,
}

fn salvage(walk: &Walk<'_>, meter: &Meter, visit: impl FnMut(&str, Option<u64>)) -> Result<String> {
    let Walk { ffmpeg, set, info, output, identities, max_bytes } = *walk;
    let frames = Frames::chain(ffmpeg, &set.paths(), Some(meter))?;
    let marks = frames.starts();
    let mut reader = Salvage2::new(frames, info.clone());
    let walked = {
        let stream = open_stream(&mut reader, identities)?;
        container2::salvage(stream, output, max_bytes, Some(info.stream_id), visit).map_err(explain)
    };
    let found = match walked {
        Ok(found) => found,
        Err(e) => {
            if let Some(output) = output {
                let _ = fs::remove_dir_all(output);
            }
            return Err(e);
        }
    };
    let stop = reader.stop();
    let fps = probe::timing(ffmpeg, &set.first().path).map_or(30.0, |(_, fps)| fps);
    let ended = stop.last_seen_at + u64::from(info.hold);
    let starts: Vec<u64> = marks.lock().map(|m| m.clone()).unwrap_or_default();
    let volume = starts.iter().filter(|&&s| s <= ended).count().min(set.volumes.len() - 1);
    let begins = if volume == 0 { 0 } else { starts[volume - 1] };
    #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
    let upto = clock((ended - begins) as f64 / fps);
    let upto = if set.is_one() {
        format!("{upto} of the video")
    } else {
        format!("{upto} of volume {}", label(set.volumes[volume].number))
    };
    let names = |list: &[String]| {
        let shown = list.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
        match list.len().checked_sub(12) {
            Some(more) if more > 0 => format!("{shown} and {more} more"),
            _ => shown,
        }
    };
    let whole: Vec<String> = found.files.iter().map(|(path, _)| path.clone()).collect();
    let more = if set.is_one() {
        String::new()
    } else {
        format!(
            "The set goes on after volume {}: the next video is not here, or the end of this \
             one is cut off. ",
            label(set.volumes[set.volumes.len() - 1].number)
        )
    };
    let mut said = format!(
        "the video has no end: its last frames are missing or unreadable, and with them the \
         table of contents. {more}The data can be read up to {upto}. Whole files: {}",
        if whole.is_empty() {
            "none".to_owned()
        } else {
            format!("{} ({})", whole.len(), names(&whole))
        }
    );
    if let Some(cut) = &found.cut {
        let _ = write!(
            said,
            ". Cut short and not written: {} ({} of {} bytes came)",
            cut.path, cut.got, cut.stored
        );
    }
    said.push_str(". Files after that point cannot be named or recovered");
    if let Some(output) = output {
        let _ = write!(said, ". The whole files are in {}", output.display());
    }
    Ok(said)
}

/// Where the age header ends: the start of the first encrypted chunk (header, then a 16-byte nonce).
fn age_payload_start(prefix: &[u8]) -> Option<u64> {
    let mac = prefix.windows(5).position(|w| w == b"\n--- ")?;
    let end = prefix[mac + 1..].iter().position(|&b| b == b'\n')?;
    u64::try_from(mac + 1 + end + 1 + 16).ok()
}

/// Bytes of plaintext in an age chunk, and bytes of ciphertext.
const CHUNK: u64 = 65_536;
const CHUNK_CIPHER: u64 = CHUNK + 16;

/// The files whose records lie in plaintext chunks that touch the lost stream bytes.
fn files_hit(
    entries: &[Entry],
    payload_start: u64,
    stream_len: u64,
    payload: u64,
    unrecoverable: &[u64],
) -> Vec<String> {
    let mut hit = vec![false; entries.len()];
    for &frame in unrecoverable {
        let from = frame.saturating_mul(payload);
        let to = from.saturating_add(payload).min(stream_len);
        if to <= from {
            continue;
        }
        let first = from.saturating_sub(payload_start) / CHUNK_CIPHER * CHUNK;
        let last = (to - 1).saturating_sub(payload_start) / CHUNK_CIPHER * CHUNK + CHUNK;
        for (e, mark) in entries.iter().zip(&mut hit) {
            if !e.dir && e.offset < last && e.end() > first {
                *mark = true;
            }
        }
    }
    entries.iter().zip(hit).filter(|&(_, h)| h).map(|(e, _)| e.path.clone()).collect()
}

#[allow(clippy::too_many_lines)]
/// Read every frame of a format 2 video and say which are gone, as times in the video and,
/// when a key is given, which files lie in the data that cannot be rebuilt.
pub(crate) fn verify_map(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
    meter: &Meter,
) -> Result<(Health, LossReport)> {
    let set = &Set::open(ffmpeg, inputs, meter)?;
    let (info, _) = probe(ffmpeg, set, meter)?;
    let plan = info.plan().context("impossible group shape")?;
    let payload = info.layout.payload_len();
    meter.expect_all_frames();
    let seen = Seen::scan(ffmpeg, set, &info, meter)?;
    let losses = losses(&info, &plan, &seen);
    losses.settle(meter, &seen);
    let (map, runs) = (&losses.map, &losses.runs);
    let fps = seen.fps;
    let lost = u64::try_from(map.lost.len()).unwrap_or(u64::MAX);
    let beyond = u64::try_from(map.unrecoverable.len()).unwrap_or(u64::MAX);
    let mut text = String::new();
    {
        use std::fmt::Write as _;
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
        let share = lost as f64 * 100.0 / map.body_frames.max(1) as f64;
        let _ =
            writeln!(text, "lost frames {lost} of {} body frames ({share:.2} %)", map.body_frames);
        let at_of = |seq: u64| seen.seconds(seq);
        for &(first, last) in runs.iter().take(40) {
            let count = last - first + 1;
            let hard = losses.hard((first, last));
            let verdict = if hard == 0 {
                "rebuilt from the other frames of their groups".to_owned()
            } else {
                format!("{hard} data frames cannot be rebuilt")
            };
            let (from, to) = (at_of(first), at_of(last) + f64::from(info.hold) / fps);
            let when = match seen.spot(first) {
                Spot::Gone(numbers) => gone_phrase(&numbers),
                Spot::In(volume, _) => {
                    let of = volume.map_or_else(String::new, |n| format!("volume {} ", label(n)));
                    if to - from < 1.0 / fps {
                        // frames missing from the video itself (a cut) take no time in it
                        format!("{of}at {}", clock(from))
                    } else {
                        format!("{of}{} to {}", clock(from), clock(to))
                    }
                }
            };
            let _ = writeln!(text, "  {when}  {count} frames  {verdict}");
        }
        if runs.len() > 40 {
            let _ = writeln!(text, "  and {} more places", runs.len() - 40);
        }
        if beyond == 0 {
            let _ = writeln!(text, "everything that is gone can be rebuilt");
        } else {
            let first = map.unrecoverable.first().copied().unwrap_or(0);
            let final_frame = map.unrecoverable.last().copied().unwrap_or(0);
            let p = u64::try_from(payload).unwrap_or(1);
            let _ = writeln!(
                text,
                "{beyond} data frames cannot be rebuilt: bytes {} to {} of the encrypted stream",
                first * p,
                ((final_frame + 1) * p).min(info.stream_len)
            );
        }
    }
    let mut hit_files = Vec::new();
    let mut names_unread = None;
    if beyond == 0 && !identities.is_empty() && meter.window().is_some() {
        match open_table(ffmpeg, set, identities, meter, true) {
            Ok((_, _, _, entries)) => lay_files(meter, &info, &entries),
            Err(failure) => names_unread = Some(reason(failure.error())),
        }
    }
    if beyond > 0 && !identities.is_empty() {
        use std::fmt::Write as _;
        let said = match open_table(ffmpeg, set, identities, meter, true) {
            Ok((_, _, _, entries)) => {
                lay_files(meter, &info, &entries);
                let start = seek_reader(ffmpeg, set, meter).ok().and_then(|(_, mut r)| {
                    let mut head =
                        vec![0u8; 4096usize.min(usize::try_from(info.stream_len).unwrap_or(4096))];
                    r.read_exact(&mut head).ok()?;
                    age_payload_start(&head)
                });
                match start {
                    Some(start) => {
                        let hit = files_hit(
                            &entries,
                            start,
                            info.stream_len,
                            u64::try_from(payload).unwrap_or(1),
                            &map.unrecoverable,
                        );
                        let said = if hit.is_empty() {
                            "files hit: none (the lost data lies in padding or the table)"
                                .to_owned()
                        } else {
                            format!("files hit ({}):\n  {}", hit.len(), hit.join("\n  "))
                        };
                        hit_files = hit;
                        said
                    }
                    None => {
                        "files hit: not known (the start of the stream cannot be read)".to_owned()
                    }
                }
            }
            Err(failure) => {
                let error = failure.into_error();
                let said = format!("files hit: not known (the table cannot be read: {error})");
                names_unread = Some(reason(&error));
                said
            }
        };
        let _ = writeln!(text, "{said}");
    }
    let rebuilt = lost.saturating_sub(beyond);
    let stats = DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        video_frames: meter.frames_read(),
        good_frames: map.body_frames.saturating_sub(lost),
        rebuilt_frames: rebuilt,
        bad_frames: beyond,
        worst_group_missing: u32::try_from(map.worst_group_missing).unwrap_or(u32::MAX),
        ..DecodeStats::default()
    };
    let report = LossReport { text, beyond_repair: beyond, files: hit_files, names_unread };
    Ok((Health { bytes: info.stream_len, stats }, report))
}
