//! Volumes of one format 2 stream (FORMAT-2.md, chapter 4): finding out which videos belong
//! together and in what order, reading their frames as one run, and jumping to a frame in the
//! volume that holds it. A volume that is not there is a stretch of frames that cannot be read,
//! and costs what those frames cost.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use pellicula_codec::{
    BodySource, FRAME_LEN, Glimpse, Head, Header2, SeekSource, VideoAt, glimpse, probe_head,
};

use crate::ffmpeg::VideoReader;
use crate::meter::Meter;
use crate::probe;

/// Video frames to look at in a video before giving up on finding a body frame.
const HEAD_FRAMES: usize = 20_000;

/// Video frames as the codec wants them, counted on the meter: one video, or several in a row.
pub(crate) struct Frames<'m> {
    ffmpeg: OsString,
    rest: VecDeque<PathBuf>,
    video: Option<VideoReader>,
    meter: Option<&'m Meter>,
    count: u64,
    starts: Arc<Mutex<Vec<u64>>>,
}

impl<'m> Frames<'m> {
    /// The frames of one reader.
    pub(crate) fn new(video: VideoReader, meter: Option<&'m Meter>) -> Self {
        Self {
            ffmpeg: OsString::new(),
            rest: VecDeque::new(),
            video: Some(video),
            meter,
            count: 0,
            starts: Arc::default(),
        }
    }

    /// The frames of the videos `paths` one after the other.
    pub(crate) fn chain(
        ffmpeg: &OsStr,
        paths: &[PathBuf],
        meter: Option<&'m Meter>,
    ) -> Result<Self> {
        let mut rest: VecDeque<PathBuf> = paths.iter().cloned().collect();
        let first = rest.pop_front().ok_or_else(|| anyhow::anyhow!("no video given"))?;
        let mut frames = Self::new(VideoReader::open(ffmpeg, &first)?, meter);
        ffmpeg.clone_into(&mut frames.ffmpeg);
        frames.rest = rest;
        Ok(frames)
    }

    /// The number of the video frame, counted over all videos of the run, where each video
    /// after the first begins. Filled in as the frames are read.
    pub(crate) fn starts(&self) -> Arc<Mutex<Vec<u64>>> {
        Arc::clone(&self.starts)
    }
}

impl Iterator for Frames<'_> {
    type Item = io::Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let video = self.video.as_mut()?;
            if let Some(meter) = self.meter {
                if let Err(e) = meter.check() {
                    self.video = None;
                    return Some(Err(e));
                }
            }
            let mut luma = vec![0u8; FRAME_LEN];
            match video.read(&mut luma) {
                Ok(true) => {
                    if let Some(meter) = self.meter {
                        meter.add(1);
                        video.show_on(meter, &luma);
                    }
                    self.count += 1;
                    return Some(Ok(luma));
                }
                Ok(false) => {
                    let Some(path) = self.rest.pop_front() else {
                        self.video = None;
                        return None;
                    };
                    match VideoReader::open(&self.ffmpeg, &path) {
                        Ok(next) => {
                            if let Ok(mut starts) = self.starts.lock() {
                                starts.push(self.count);
                            }
                            self.video = Some(next);
                        }
                        Err(e) => {
                            self.video = None;
                            return Some(Err(io::Error::other(e)));
                        }
                    }
                }
                Err(e) => {
                    self.video = None;
                    return Some(Err(io::Error::other(e)));
                }
            }
        }
    }
}

/// Where the description begins in a video that has its whole leader (FORMAT-2.md, chapter 8).
pub(crate) fn cards_end() -> f64 {
    f64::from(pellicula_codec::CARDS_SECONDS)
}
/// Video frames looked at in one place when searching for the end of the leader.
const SAMPLE: usize = 4;
const STEPS_TO_SETTLE: usize = 10;
const SETTLED: f64 = 0.15;
const ENOUGH_FOR_A_RATE: u64 = 10;

/// What the frames of `path` from `start` seconds on begin with.
fn glimpse_at(ffmpeg: &OsStr, path: &Path, start: f64, meter: &Meter) -> Option<Glimpse> {
    let video = VideoReader::open_at(ffmpeg, path, start).ok()?;
    Some(glimpse(Frames::new(video, Some(meter)).take(SAMPLE)))
}

#[allow(clippy::cast_precision_loss, clippy::as_conversions)]
fn read_on(
    ffmpeg: &OsStr,
    path: &Path,
    meter: &Meter,
    fps: f64,
    from: f64,
) -> Option<(Head, Option<f64>)> {
    let head_after = |start: f64| {
        let video = VideoReader::open_at(ffmpeg, path, start).ok()?;
        probe_head(Frames::new(video, Some(meter)).take(HEAD_FRAMES))
    };
    let first = head_after(from)?;
    let (mut start, mut frames) = (from, first.index);
    let (mut too_late, mut rate) = (None::<f64>, fps);
    for _ in 0..STEPS_TO_SETTLE {
        let seconds = frames as f64 / rate;
        if seconds <= SETTLED {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let skipped = (start * fps).round() as u64;
            return Some((Head { index: frames + skipped, ..first }, Some(start + seconds)));
        }
        let guess = start + seconds - SETTLED * 0.7;
        let next = too_late.filter(|&end| guess >= end).map_or(guess, |end| start.midpoint(end));
        let again = head_after(next)?;
        if again.index == 0 || again.header.sequence != first.header.sequence {
            too_late = Some(next);
        } else {
            let passed = frames.saturating_sub(again.index);
            if passed >= ENOUGH_FOR_A_RATE {
                rate = passed as f64 / (next - start);
            }
            (start, frames) = (next, again.index);
        }
    }
    None
}

/// The first body frame of a video, without reading the leader: a few frames at a few places
/// tell where the pictures of the cards and the description end, and only the last stretch
/// before the first body frame is read through. A video that was cut, or has no leader, or
/// whose leader cannot be told from damage is read from its first frame, as before.
///
/// With the head comes the time of that frame where it is known: the frame was found a second or
/// so after a place that was jumped to, and the time of that place plus the frames since is
/// right whatever the frame rate did before (the number of the frame over the frame rate of the
/// whole video is not, where the rate changes: a video slowed down in the middle of the leader).
pub(crate) fn find_head(ffmpeg: &OsStr, path: &Path, meter: &Meter) -> Option<(Head, Option<f64>)> {
    let from_start = || {
        let video = VideoReader::open(ffmpeg, path).ok()?;
        let head = probe_head(Frames::new(video, Some(meter)).take(HEAD_FRAMES))?;
        // the number of the frame is exact, its time is not the number over the frame rate where
        // the rate changed before it: the packets say
        let time = probe::time_of_frame(ffmpeg, path, head.index);
        Some((head, time))
    };
    let Some((duration, fps)) = probe::timing(ffmpeg, path).filter(|&(d, f)| d > 1.0 && f > 1.0)
    else {
        return from_start();
    };
    // a video that begins with the stream (no leader, or a cut one) is read from its start
    if glimpse_at(ffmpeg, path, 0.0, meter) != Some(Glimpse::Nothing) {
        return from_start();
    }
    let (mut lo, mut hi, mut at) = (0.0f64, None::<f64>, cards_end().min(duration / 2.0));
    let (mut tried, mut stride) = (false, 0.25f64);
    for _ in 0..40 {
        if hi.is_some_and(|h| h - lo <= 1.0) {
            break;
        }
        let Some(seen) = glimpse_at(ffmpeg, path, at, meter) else { return from_start() };
        match seen {
            Glimpse::Stream => {
                if at <= lo {
                    return from_start();
                }
                hi = Some(at);
                at = lo.midpoint(at);
            }
            Glimpse::Description { index, remaining } => {
                // the frame read is of the description, so the body is later than it; the next
                // place to look is where the description certainly goes on to, a group further
                #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
                let (after, ahead) = ((index + 1) as f64 / fps, (remaining + 3) as f64 / fps);
                lo = lo.max(at + after);
                if !tried {
                    tried = true;
                    if let Some(found) = read_on(ffmpeg, path, meter, fps, lo) {
                        return Some(found);
                    }
                }
                at = lo + ahead.max(stride);
                stride *= 2.0;
                if let Some(h) = hi.filter(|&h| at >= h) {
                    at = lo.midpoint(h);
                }
            }
            Glimpse::Nothing => {
                lo = lo.max(at);
                at = hi.map_or(lo + 4.0, |h| lo.midpoint(h));
            }
        }
        if hi.is_none() && at >= duration {
            return from_start();
        }
    }
    if hi.is_none() {
        return from_start();
    }
    // the last second or so before the first body frame, read through
    let skipped = (lo * fps).round();
    let video = VideoReader::open_at(ffmpeg, path, lo).ok()?;
    let found = probe_head(Frames::new(video, Some(meter)).take(HEAD_FRAMES))?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::as_conversions)]
    let skipped = skipped as u64;
    #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
    let time = lo + found.index as f64 / fps;
    Some((Head { index: found.index + skipped, ..found }, Some(time)))
}

/// What the start of one video says about itself.
#[derive(Debug, Clone)]
pub(crate) struct Volume {
    pub(crate) path: PathBuf,
    /// The number in its frames' headers, from 0 (a hint: the sequence decides the order).
    pub(crate) number: u16,
    /// The first body frame that could be read.
    pub(crate) header: Header2,
    /// Video frames before it.
    pub(crate) first_index: u64,
    /// Its time in seconds, where it was worked out from a place jumped to.
    pub(crate) first_time: Option<f64>,
}

impl Volume {
    pub(crate) fn first_seq(&self) -> u64 {
        u64::from(self.header.sequence)
    }
}

/// The name of volume `number` as a person sees it: the files are `name.001.mp4` for the volume
/// numbered 0 in the headers.
pub(crate) fn label(number: u16) -> u32 {
    u32::from(number) + 1
}

/// The videos given, found to be volumes of one stream, in the order of their frames.
#[derive(Debug, Clone)]
pub(crate) struct Set {
    pub(crate) volumes: Vec<Volume>,
    /// A second copy of a volume, by the index of the volume it copies: what a frame lost in
    /// the first is taken from.
    pub(crate) spares: BTreeMap<usize, Volume>,
}

fn short(id: [u8; 8]) -> String {
    id.iter().take(4).fold(String::new(), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

fn names(paths: &[&Path]) -> String {
    paths
        .iter()
        .map(|p| {
            p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl Set {
    /// Read the start of every video given and sort out which volumes they are. What is not
    /// right and can be lived with (a different order, a volume given twice, a video that
    /// holds nothing readable, a volume missing) is said on standard error as a note; videos of
    /// different streams cannot be read together and are refused.
    ///
    /// # Errors
    ///
    /// No video holds a frame of format 2, or the videos belong to different streams.
    pub(crate) fn open(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Self> {
        let mut found: Vec<Volume> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        for path in inputs {
            let head = find_head(ffmpeg, path, meter);
            match head {
                Some((h, time)) => found.push(Volume {
                    path: path.clone(),
                    number: h.header.volume,
                    header: h.header,
                    first_index: h.index,
                    first_time: time,
                }),
                None if inputs.len() == 1 => {
                    bail!("no frame of format 2 could be read at the start of the video")
                }
                None => notes.push(format!(
                    "{} holds no readable frame of this format: it is read as a volume that is \
                     missing",
                    names(&[path])
                )),
            }
        }
        if found.is_empty() {
            bail!("none of the {} videos holds a frame of format 2 that can be read", inputs.len());
        }
        // one stream only
        let mut by_stream: BTreeMap<[u8; 8], Vec<&Path>> = BTreeMap::new();
        for v in &found {
            by_stream.entry(v.header.stream_id).or_default().push(&v.path);
        }
        if by_stream.len() > 1 {
            let groups: Vec<String> = by_stream
                .iter()
                .map(|(id, paths)| format!("{} (set {})", names(paths), short(*id)))
                .collect();
            bail!(
                "these videos are not volumes of one set: {}. Every encode makes a set of its \
                 own, even of the same files; give the volumes of one set at a time",
                groups.join(" and ")
            );
        }
        let first = found[0].header;
        if found.iter().any(|v| {
            let h = v.header;
            (h.profile, h.k, h.m, h.depth, h.hold)
                != (first.profile, first.k, first.m, first.depth, first.hold)
        }) {
            bail!("the volumes disagree about how the stream is laid out; they are not one set");
        }
        // in the order of their frames; a volume given twice is read once
        let given: Vec<PathBuf> = found.iter().map(|v| v.path.clone()).collect();
        found.sort_by_key(Volume::first_seq);
        let mut volumes: Vec<Volume> = Vec::new();
        let mut spares: BTreeMap<usize, Volume> = BTreeMap::new();
        for v in found {
            match volumes.last() {
                Some(last) if last.number == v.number || last.first_seq() == v.first_seq() => {
                    notes.push(format!(
                        "volume {} was given twice ({} and {}): {} is read only for the frames \
                         that {} has lost",
                        label(v.number),
                        names(&[&last.path]),
                        names(&[&v.path]),
                        names(&[&v.path]),
                        names(&[&last.path])
                    ));
                    spares.entry(volumes.len() - 1).or_insert(v);
                }
                _ => volumes.push(v),
            }
        }
        let read: Vec<&PathBuf> = volumes.iter().map(|v| &v.path).collect();
        if volumes.len() > 1 && read.iter().zip(&given).any(|(a, b)| *a != b) {
            notes.push(
                "the videos were not given in order of their volumes: they are read by the \
                 number inside each, not by the name"
                    .to_owned(),
            );
        }
        let set = Self { volumes, spares };
        let gone = set.missing();
        if let Some(window) = meter.window() {
            window.lay_out(ffmpeg, &set.layout(&gone));
        }
        if !gone.is_empty() {
            let list = gone.iter().map(|n| label(*n).to_string()).collect::<Vec<_>>().join(", ");
            notes.push(format!(
                "volume {list} {} missing: the files that lie in {} cannot be given back, every \
                 other file can",
                if gone.len() == 1 { "is" } else { "are" },
                if gone.len() == 1 { "it" } else { "them" }
            ));
        }
        let mut err = io::stderr();
        for note in notes {
            let _ = writeln!(err, "note: {note}");
        }
        Ok(set)
    }

    fn layout(&self, gone: &[u16]) -> Vec<(Option<u32>, Option<PathBuf>)> {
        if self.is_one() && gone.is_empty() {
            return vec![(None, Some(self.first().path.clone()))];
        }
        let there = self.volumes.iter().map(|v| (v.number, Some(v.path.clone())));
        let mut all: Vec<_> = there.chain(gone.iter().map(|&n| (n, None))).collect();
        all.sort_by_key(|(number, _)| *number);
        all.into_iter().map(|(number, path)| (Some(label(number)), path)).collect()
    }

    /// A set of one video, as a single video is read.
    pub(crate) fn is_one(&self) -> bool {
        self.volumes.len() == 1
    }

    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.volumes.iter().map(|v| v.path.clone()).collect()
    }

    pub(crate) fn first(&self) -> &Volume {
        &self.volumes[0]
    }

    /// Numbers of the volumes that are not there: below the first one found and in the gaps
    /// between them. Volumes after the last one found cannot be known.
    pub(crate) fn missing(&self) -> Vec<u16> {
        let mut gone: Vec<u16> = (0..self.first().number).collect();
        for pair in self.volumes.windows(2) {
            gone.extend(pair[0].number.saturating_add(1)..pair[1].number);
        }
        gone
    }

    /// The volumes that are missing and could hold body frame `seq`, which lies after the last
    /// frame `before` seen of the volume ahead of it and ahead of the first one of the next.
    pub(crate) fn missing_between(&self, index: usize) -> Vec<u16> {
        match index.checked_sub(1).and_then(|i| self.volumes.get(i).zip(self.volumes.get(index))) {
            Some((a, b)) => (a.number.saturating_add(1)..b.number).collect(),
            None => (0..self.first().number).collect(),
        }
    }
}

/// One volume as a seeking source, and a second copy of it that is asked for what the first
/// has lost.
pub(crate) struct Part<V: VideoAt> {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) source: SeekSource<V>,
    pub(crate) spare: Option<SeekSource<V>>,
}

/// A source of frames made of one seeking source for each volume, each answering for the
/// sequence numbers its volume holds, and nothing for the others.
pub(crate) struct Multi<V: VideoAt> {
    parts: Vec<Part<V>>,
}

impl<V: VideoAt> Multi<V> {
    pub(crate) fn new(parts: Vec<Part<V>>) -> Self {
        Self { parts }
    }
}

impl<V: VideoAt> BodySource for Multi<V> {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        for part in &mut self.parts {
            if (part.start..part.end).contains(&seq) {
                let found = part.source.payload(seq)?;
                if found.is_none() {
                    if let Some(spare) = &mut part.spare {
                        return spare.payload(seq);
                    }
                }
                return Ok(found);
            }
        }
        Ok(None)
    }

    fn sequential(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::print_stdout,
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions
    )]

    use std::process::{Command, Stdio};

    use pellicula_codec::{Encoder2, Layout, Params2};

    use super::*;
    use crate::ffmpeg::VideoWriter;

    const FFMPEG: &str = "ffmpeg";

    fn have_ffmpeg() -> bool {
        // the confinement starts this program again, and a test program cannot be started so
        crate::sandbox::set_mode(crate::sandbox::Mode::Off);
        let found = Command::new(FFMPEG).arg("-version").output().is_ok_and(|o| o.status.success());
        assert!(
            found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
            "ffmpeg is required but was not found"
        );
        found
    }

    /// A volume as the program writes it: the leader, then 40 body frames shown 3 times each, at 30 fps.
    fn write_source(path: &Path) {
        let params = Params2 {
            layout: Layout::from_profile(8).unwrap(),
            k: 10,
            m: 4,
            depth: 7,
            hold: 3,
            volume: 0,
            stream_id: [5; 8],
        };
        let bytes: Vec<u8> =
            (0..40 * 3000_u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let mut encoder = Encoder2::new(&bytes[..], params).unwrap();
        let mut writer = VideoWriter::create(OsStr::new(FFMPEG), path, 18, 30, Some(9)).unwrap();
        for (luma, shown) in crate::cards::leader(30).unwrap() {
            for _ in 0..shown {
                writer.write(&luma).unwrap();
            }
        }
        for _ in 0..40 {
            let Some(luma) = encoder.next_frame().unwrap() else { break };
            for _ in 0..3 {
                writer.write(&luma).unwrap();
            }
        }
        writer.finish().unwrap();
    }

    /// Presentation times of the video frames, from the first, in seconds.
    fn times(path: &Path) -> Vec<f64> {
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time"])
            .args(["-of", "csv=p=0"])
            .arg(path)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let mut t: Vec<f64> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect();
        t.sort_by(f64::total_cmp);
        let first = t[0];
        println!("  the first video frame is at {first:.3} s");
        t.iter().map(|x| x - first).collect()
    }

    /// (what was said, what is true) of the first body frame of a re-encode of the source: its
    /// number as `find_head` works it out, its number from a read of every frame, and the error
    /// of the time the number gives, in video frames (the seeker places the frame by that time).
    fn judge(dir: &Path, name: &str, filter: &str, extra: &[&str]) -> (i64, f64) {
        let src = dir.join("source.mp4");
        let out = dir.join(format!("{name}.mp4"));
        let status = Command::new(FFMPEG)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(extra)
            .arg("-i")
            .arg(&src)
            .args(["-vf", filter, "-c:v", "libx264", "-preset", "veryfast", "-crf", "23"])
            .args(["-pix_fmt", "yuv420p", "-fps_mode", "vfr"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success(), "{name}: ffmpeg");
        let meter = Meter::new();
        let ff = OsStr::new(FFMPEG);
        let video = VideoReader::open(ff, &out).unwrap();
        let truth = probe_head(Frames::new(video, None).take(HEAD_FRAMES)).unwrap();
        let (said, said_time) = find_head(ff, &out, &meter).unwrap();
        assert_eq!(said.header.sequence, truth.header.sequence, "{name}: another frame");
        let (_, fps) = probe::timing(ff, &out).unwrap();
        let t = times(&out);
        // the time the seeker is given: the one worked out from the place jumped to, else the number over the rate
        let shown = said_time.unwrap_or(said.index as f64 / fps);
        let real = t[truth.index as usize];
        let error = (shown - real) * fps;
        let offset = said.index.cast_signed() - truth.index.cast_signed();
        println!(
            "{name}: first body frame is {} (said {}), {offset:+} frames; its time is {real:.3} s, \
             the number gives {shown:.3} s: {error:+.2} frames at {fps:.3} fps",
            truth.index, said.index
        );
        (offset, error)
    }

    fn run(label: &str, cases: &[(&str, &str, &[&str])]) {
        if !have_ffmpeg() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("pellicula-head-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_source(&dir.join("source.mp4"));
        let mut worst = 0.0f64;
        let mut failures = Vec::new();
        for (name, filter, extra) in cases {
            let (offset, error) = judge(&dir, name, filter, extra);
            worst = worst.max(error.abs());
            // the number of frames is only a way to the time (it is out by one where the rate is
            // not whole and by more where the rate varies); what the seeker uses is the time
            if error.abs() > 3.0 {
                failures.push(format!("{name}: {offset:+} frames, time {error:+.2} frames out"));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        println!("worst time error {worst:.2} video frames");
        assert!(failures.is_empty(), "more than 3 frames out: {failures:?}");
    }

    /// The number of the first body frame that `find_head` works out from a time is what the
    /// seeker needs, to within the 3 frames it is shown to bear (tests/seek2.rs), after a re-encode
    /// at other frame rates, with a start time that is not 0, and with a variable frame rate.
    #[test]
    fn the_first_body_frame_is_placed_within_three_frames() {
        run(
            "some",
            &[
                ("29.97", "fps=30000/1001", &[]),
                ("start at 1.4 s", "null", &["-itsoffset", "1.4"]),
                ("slower from 10 s", "setpts='if(gte(T,10),10/TB+(PTS-10/TB)*1.25,PTS)'", &[]),
            ],
        );
    }

    #[test]
    #[ignore = "slow: thirteen re-encodes of a 33 s video; run before a release"]
    fn the_first_body_frame_is_placed_within_three_frames_at_every_rate() {
        run(
            "every",
            &[
                ("24", "fps=24", &[]),
                ("25", "fps=25", &[]),
                ("30", "null", &[]),
                ("50", "fps=50", &[]),
                ("60", "fps=60", &[]),
                ("23.976", "fps=24000/1001", &[]),
                ("29.97", "fps=30000/1001", &[]),
                ("59.94", "fps=60000/1001", &[]),
                ("start at 1.4 s", "null", &["-itsoffset", "1.4"]),
                ("start at 0.033 s, 25 fps", "fps=25", &["-itsoffset", "0.033"]),
                ("slower from 10 s", "setpts='if(gte(T,10),10/TB+(PTS-10/TB)*1.25,PTS)'", &[]),
                ("faster from 20 s", "setpts='if(gte(T,20),20/TB+(PTS-20/TB)*0.8,PTS)'", &[]),
                ("slower from 26 s", "setpts='if(gte(T,26),26/TB+(PTS-26/TB)*1.5,PTS)'", &[]),
            ],
        );
    }
}
