//! The jobs: encode, decode, list, verify and fetch.
//!
//! Every job takes a [`Meter`] for progress and cancellation, and returns a
//! report instead of printing, so the command line and the desktop app show
//! the same results in their own way.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::ValueEnum;
use lz4_flex::frame::FrameEncoder;
use pellicula_archive::{ArchiveError, Summary};
pub use pellicula_codec::DecodeStats;
use pellicula_codec::{EncodeParams, Encoder2, Layout, Params2, StreamEncoder};

use crate::ffmpeg::VideoWriter;
use crate::meter::{Cancelled, Meter, is_cancelled};
use crate::padding::{Counting, Unpadded};
use crate::pipe;
use crate::reason::Reason;
use crate::source::VideoSource;
use crate::stop::Unfinished;

/// Ready-made settings. Faster ones need the host to keep a higher bitrate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Preset {
    /// About 29 kB/s; decoded after H.264 re-encodes down to about 1.2 Mbit/s
    /// at 1080p and 2.7 at 720p.
    Safe,
    /// About 88 kB/s; about 2.7 Mbit/s at 1080p and 6.5 at 720p.
    Balanced,
    /// About 350 kB/s; about 11 Mbit/s at 1080p (YouTube was seen to give
    /// 10.7 and 11.5) and 21 at 720p.
    #[default]
    Fast,
    /// About 700 kB/s at 60 frames per second; about 24 Mbit/s at 1080p, and
    /// no 720p copy up to 30 kept it.
    Max,
}

impl Preset {
    /// Cell edge, hold and frames per second.
    #[must_use]
    pub fn settings(self) -> (u8, u8, u8) {
        match self {
            Self::Safe => (8, 3, 30),
            Self::Balanced => (8, 1, 30),
            Self::Fast => (4, 1, 30),
            Self::Max => (4, 1, 60),
        }
    }
}

/// What to encode, where, and how.
#[derive(Clone, Debug)]
pub struct EncodeJob {
    /// File or directory to store.
    pub input: PathBuf,
    /// Video to write. With volumes, `name.001.mp4` and so on next to it.
    pub output: PathBuf,
    /// Edge of a data cell in pixels: one of [`Layout::CELLS`].
    pub cell: u8,
    /// Video frames each data frame is shown for.
    pub hold: u8,
    /// Frames per second of the video.
    pub fps: u8,
    /// Video frames per volume, or one video for everything.
    pub volume_frames: Option<u64>,
    /// Data frames per protection group.
    pub group_data: u8,
    /// Parity frames per group.
    pub group_parity: u8,
    /// x264 quality, lower is better.
    pub crf: u8,
    /// Replace videos that already exist.
    pub force: bool,
    /// Format of the video: 1, or 2 (FORMAT-2.md).
    pub format: u8,
    /// Format 2: groups per superblock, 1, 7, 11 or 13.
    pub depth: u8,
    /// Format 2: store file modification times.
    pub times: bool,
    /// Format 2: begin every volume with the cards and the description for people.
    pub leader: bool,
}

impl EncodeJob {
    /// A job with the settings of `preset` and the usual protection.
    #[must_use]
    pub fn new(input: PathBuf, output: PathBuf, preset: Preset) -> Self {
        let (cell, hold, fps) = preset.settings();
        Self {
            input,
            output,
            cell,
            hold,
            fps,
            volume_frames: None,
            group_data: 223,
            group_parity: 32,
            crf: 12,
            force: false,
            format: 1,
            depth: 11,
            times: true,
            leader: true,
        }
    }

    /// Start a new video every `minutes` minutes.
    pub fn split_every(&mut self, minutes: u32) {
        self.volume_frames = Some(u64::from(minutes) * 60 * u64::from(self.fps));
    }
}

/// What [`encode`] did.
#[derive(Clone, Debug)]
pub struct Encoded {
    /// Files stored.
    pub files: u64,
    /// Bytes of file content stored.
    pub bytes: u64,
    /// Data frames written.
    pub frames: u64,
    /// Length of the video.
    pub seconds: u64,
    /// The videos written, in order.
    pub videos: Vec<PathBuf>,
    /// Entries left out because they are not regular files or directories.
    pub skipped: Vec<PathBuf>,
}

/// Pack, compress, pad, encrypt and draw `job.input` into a video.
///
/// Progress is counted in input bytes. Videos are written under temporary
/// names and appear under their final names only when everything succeeded.
///
/// # Errors
///
/// When the input cannot be read, a video cannot be written, FFmpeg fails
/// or the meter is cancelled.
pub fn encode(
    ffmpeg: &OsStr,
    job: &EncodeJob,
    encryptor: age::Encryptor,
    meter: &Meter,
) -> Result<Encoded> {
    ensure!(
        usize::from(job.group_data) + usize::from(job.group_parity) <= 255,
        "a group can have at most 255 frames in total"
    );
    ensure!(job.group_data > 0, "a group needs at least one data frame");
    ensure!(job.hold > 0 && job.fps > 0, "hold and frames per second must be positive");
    let layout = Layout::from_profile(job.cell).context("unsupported cell size")?;
    ensure!(job.input.exists(), "{} does not exist", job.input.display());
    ensure!(job.format == 1 || job.format == 2, "the format must be 1 or 2");
    let mut stream_id = [0u8; 8];
    getrandom::fill(&mut stream_id).context("no random numbers from the system")?;
    let params = EncodeParams {
        layout,
        group_data: job.group_data,
        group_parity: job.group_parity,
        stream_id,
    };
    meter.set_total(input_size(&job.input));

    let limit = job.volume_frames.filter(|&frames| frames > 0);
    if let Some(taken) = first_volume_there(&job.output).filter(|_| limit.is_some() && !job.force) {
        bail!("{} exists; pass --force to replace it", taken.display());
    }
    let mut volumes = Volumes {
        output: job.output.clone(),
        limit,
        force: job.force,
        made: Vec::new(),
        _unfinished: Unfinished::begin(),
    };
    let done = if job.format == 2 {
        draw2(ffmpeg, job, &mut volumes, encryptor, stream_id, meter)
    } else {
        draw(ffmpeg, job, &mut volumes, encryptor, params, meter)
    }
    .and_then(|report| volumes.commit().map(|()| report));
    if done.is_err() {
        volumes.discard();
    }
    let (frames, leading, summary) = done?;
    Ok(Encoded {
        files: summary.files,
        bytes: summary.bytes,
        frames,
        seconds: (frames * u64::from(job.hold) + leading) / u64::from(job.fps),
        videos: volumes.made.into_iter().map(|(_, place)| place).collect(),
        skipped: summary.skipped,
    })
}

fn draw(
    ffmpeg: &OsStr,
    job: &EncodeJob,
    volumes: &mut Volumes,
    encryptor: age::Encryptor,
    params: EncodeParams,
    meter: &Meter,
) -> Result<(u64, u64, Summary)> {
    let (sealed_out, sealed_in) = pipe::pipe();
    let input = job.input.as_path();

    // One thread packs, compresses and encrypts; this one draws frames. The
    // pipe between them keeps memory use flat and fails loudly if either
    // side stops early.
    let (drawn, sealed) = thread::scope(|scope| {
        let sealing = scope.spawn(move || -> Result<Summary> {
            let sealed = encryptor.wrap_output(sealed_out)?;
            let mut packed = FrameEncoder::new(Counting::new(sealed));
            let summary = pellicula_archive::pack(input, Metered::new(&mut packed, meter))?;
            packed.finish()?.pad()?.finish()?.close();
            Ok(summary)
        });
        let drawn = (|| -> Result<u64> {
            let mut encoder = StreamEncoder::new(sealed_in, params)?;
            let mut video: Option<VideoWriter> = None;
            let (mut frames, mut in_volume) = (0u64, 0u64);
            while let Some(luma) = encoder.next_frame()? {
                meter.check()?;
                for _ in 0..job.hold {
                    if volumes.limit.is_some_and(|limit| in_volume >= limit) {
                        if let Some(full) = video.take() {
                            full.finish()?;
                        }
                        in_volume = 0;
                    }
                    let writer = match &mut video {
                        Some(writer) => writer,
                        None => video.insert(VideoWriter::create(
                            ffmpeg,
                            &volumes.start_on(meter)?,
                            job.crf,
                            job.fps,
                            None,
                        )?),
                    };
                    writer.write(&luma)?;
                    show(meter, &luma, job.fps);
                    in_volume += 1;
                }
                frames += 1;
            }
            video.context("nothing to encode")?.finish()?;
            Ok(frames)
        })();
        let sealed = sealing.join().unwrap_or_else(|_| Err(anyhow!("the packing thread died")));
        (drawn, sealed)
    });

    // Each side sees the other's failure as a broken pipe; report the cause.
    match (drawn, sealed) {
        (Ok(frames), Ok(summary)) => Ok((frames, 0, summary)),
        (Err(drawing), Ok(_)) => Err(drawing),
        (Err(drawing), Err(_)) if !has_io_kind(&drawing, pipe::ABORTED) => Err(drawing),
        (_, Err(sealing)) => Err(sealing.context("cannot pack the input")),
    }
}

/// Counts what passes through into the meter.
/// The same as [`draw`] for format 2: the container is planned and every limit checked
/// before the first frame is drawn.
/// The most video frames between key frames in a format 2 video. A reader that takes a few
/// files out of a video starts decoding at a key frame, so a shorter interval means fewer
/// frames decoded for nothing; a shorter interval also makes the video larger. Measured on
/// re-encodes of three test videos (FORMAT-2.md, 6): 60 against FFmpeg's 250 costs +1.6 % at
/// `fast`, +2.9 % at `balanced` and +6.8 % at `safe`; 120 costs +1.8 % at `safe`.
const fn keyframe_interval(hold: u8) -> u16 {
    if hold >= 3 { 120 } else { 60 }
}

fn draw2(
    ffmpeg: &OsStr,
    job: &EncodeJob,
    volumes: &mut Volumes,
    encryptor: age::Encryptor,
    stream_id: [u8; 8],
    meter: &Meter,
) -> Result<(u64, u64, Summary)> {
    ensure!(
        matches!(job.depth, 0 | 1 | 7 | 11 | 13),
        "the depth of format 2 must be 1, 7, 11 or 13"
    );
    let params = Params2 {
        layout: Layout::from_profile(job.cell).context("unsupported cell size")?,
        k: job.group_data,
        m: job.group_parity,
        depth: job.depth,
        hold: job.hold,
        volume: 0,
        stream_id,
    };
    Encoder2::new(io::empty(), params).map_err(|e| anyhow!("{e}"))?;
    let plan = pellicula_archive::container2::plan(&job.input, job.times).map_err(explain)?;
    let summary = plan.summary.clone();
    let (sealed_out, sealed_in) = pipe::pipe();
    let (drawn, sealed) = thread::scope(|scope| {
        let sealing = scope.spawn(move || -> Result<()> {
            let mut sealed = encryptor.wrap_output(sealed_out)?;
            pellicula_archive::container2::write(
                &plan,
                stream_id,
                Metered::new(&mut sealed, meter),
            )
            .map_err(explain)?;
            sealed.finish()?.close();
            Ok(())
        });
        let drawn = (|| -> Result<(u64, u64)> {
            let mut encoder = Encoder2::new(sealed_in, params).map_err(|e| anyhow!("{e}"))?;
            if let Some(limit) = job.volume_frames.filter(|&frames| frames > 0) {
                encoder = encoder.with_volume_frames(limit / u64::from(job.hold));
            }
            let leader = if job.leader { crate::cards::leader(job.fps)? } else { Vec::new() };
            let mut video: Option<VideoWriter> = None;
            let mut volume = 0u16;
            let (mut frames, mut leading) = (0u64, 0u64);
            while let Some((number, luma)) =
                encoder.next_frame_in_volume().map_err(|e| anyhow!("{e}"))?
            {
                meter.check()?;
                if number != volume {
                    // a new volume: the old one ends here, on a whole frame
                    volume = number;
                    video.take().context("nothing to encode")?.finish()?;
                }
                for _ in 0..job.hold {
                    if video.is_none() {
                        let mut writer = VideoWriter::create(
                            ffmpeg,
                            &volumes.start_on(meter)?,
                            job.crf,
                            job.fps,
                            Some(keyframe_interval(job.hold)),
                        )?;
                        // every volume begins with what a person needs to understand it
                        for (luma, shown) in &leader {
                            for _ in 0..*shown {
                                meter.check()?;
                                writer.write(luma)?;
                                show(meter, luma, job.fps);
                                leading += 1;
                            }
                        }
                        video = Some(writer);
                    }
                    let writer = video.as_mut().context("nothing to encode")?;
                    writer.write(&luma)?;
                    show(meter, &luma, job.fps);
                }
                frames += 1;
            }
            video.context("nothing to encode")?.finish()?;
            Ok((frames, leading))
        })();
        let sealed = sealing.join().unwrap_or_else(|_| Err(anyhow!("the packing thread died")));
        (drawn, sealed)
    });
    match (drawn, sealed) {
        (Ok((frames, leading)), Ok(())) => Ok((frames, leading, summary)),
        (Err(drawing), Ok(())) => Err(drawing),
        (Err(drawing), Err(_)) if !has_io_kind(&drawing, pipe::ABORTED) => Err(drawing),
        (_, Err(sealing)) => Err(sealing.context("cannot pack the input")),
    }
}

fn show(meter: &Meter, luma: &[u8], fps: u8) {
    if let Some(window) = meter.window() {
        window.wrote(luma, fps);
    }
}

fn lay_out(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) {
    if let Some(window) = meter.window() {
        let number = |i: usize| (inputs.len() > 1).then(|| u32::try_from(i + 1).unwrap_or(0));
        let volumes: Vec<_> =
            inputs.iter().enumerate().map(|(i, p)| (number(i), Some(p.clone()))).collect();
        window.lay_out(ffmpeg, &volumes);
    }
}

#[allow(missing_docs, clippy::missing_errors_doc)]
pub fn look(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Option<u8>> {
    ensure!(!inputs.is_empty(), "no video given");
    lay_out(ffmpeg, inputs, meter);
    let format = crate::f2::detect_any(ffmpeg, inputs, meter)?;
    if format == Some(2) {
        crate::vols::Set::open(ffmpeg, inputs, meter)?;
    }
    Ok(format)
}

pub(crate) struct Metered<'a, W> {
    inner: W,
    meter: &'a Meter,
    closed: bool,
}

impl<'a, W> Metered<'a, W> {
    pub(crate) fn new(inner: W, meter: &'a Meter) -> Self {
        Self { inner, meter, closed: false }
    }
}

impl<W: Write> Write for Metered<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let n = self.inner.write(buf).inspect_err(|_| self.closed = true)?;
        self.meter.add(u64::try_from(n).unwrap_or(u64::MAX));
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Bytes of regular files under `path`, not following links, for progress.
pub(crate) fn input_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    fs::read_dir(path).map_or(0, |entries| {
        entries.filter_map(Result::ok).map(|entry| input_size(&entry.path())).sum()
    })
}

/// Where a video goes: one file, or numbered volumes of limited length.
/// Everything is written under temporary names until the whole run succeeds.
struct Volumes {
    output: PathBuf,
    /// Video frames per volume.
    limit: Option<u64>,
    force: bool,
    /// Temporary and final name of every volume started.
    made: Vec<(PathBuf, PathBuf)>,
    _unfinished: Unfinished,
}

impl Volumes {
    /// Start the next volume and return the temporary path to write it to.
    fn start(&mut self) -> Result<PathBuf> {
        let place = if self.limit.is_some() {
            volume_name(&self.output, self.made.len() + 1)
        } else {
            self.output.clone()
        };
        ensure!(
            self.force || !place.exists(),
            "{} exists; pass --force to replace it",
            place.display()
        );
        let partial = partial_of(&place)?;
        remove(&partial);
        self.made.push((partial.clone(), place));
        Ok(partial)
    }

    fn start_on(&mut self, meter: &Meter) -> Result<PathBuf> {
        let partial = self.start()?;
        if let Some((window, (_, place))) = meter.window().zip(self.made.last()) {
            let number = self.limit.and_then(|_| u32::try_from(self.made.len()).ok());
            window.begin(number, place);
        }
        Ok(partial)
    }

    /// Put every volume in place, or none: files that were there are set
    /// aside first, and if any step fails the new ones are removed and the
    /// old ones put back.
    fn commit(&self) -> Result<()> {
        let mut aside: Vec<(&Path, PathBuf)> = Vec::new();
        let mut placed: Vec<&Path> = Vec::new();
        let result = (|| -> Result<()> {
            for (_, place) in &self.made {
                if place.exists() {
                    let old = {
                        let mut name =
                            place.file_name().context("output has no name")?.to_os_string();
                        name.push(".replaced");
                        place.with_file_name(name)
                    };
                    remove(&old);
                    fs::rename(place, &old)
                        .with_context(|| format!("cannot replace {}", place.display()))?;
                    aside.push((place, old));
                }
            }
            for (partial, place) in &self.made {
                fs::rename(partial, place)
                    .with_context(|| format!("cannot write {}", place.display()))?;
                placed.push(place);
            }
            Ok(())
        })();
        if result.is_ok() {
            for (_, old) in &aside {
                remove(old);
            }
        } else {
            for place in placed {
                remove(place);
            }
            for (place, old) in &aside {
                let _ = fs::rename(old, place);
            }
        }
        result
    }

    fn discard(&self) {
        for (partial, _) in &self.made {
            remove(partial);
        }
    }
}

/// Name of volume `number` of `output`: `name.001.mp4` for `name.mp4`.
#[must_use]
pub fn volume_name(output: &Path, number: usize) -> PathBuf {
    let kind = output.extension().and_then(OsStr::to_str);
    output.with_extension(
        kind.map_or_else(|| format!("{number:03}"), |kind| format!("{number:03}.{kind}")),
    )
}

#[allow(missing_docs)]
#[must_use]
pub fn first_volume_there(output: &Path) -> Option<PathBuf> {
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stem = output.file_stem()?.to_str()?;
    let kind = output.extension().and_then(OsStr::to_str);
    let is_volume = |name: &str| {
        let rest = name.strip_prefix(stem).and_then(|rest| rest.strip_prefix('.'));
        let number = rest.and_then(|rest| match kind {
            Some(kind) => rest.strip_suffix(kind)?.strip_suffix('.'),
            None => Some(rest),
        });
        number.is_some_and(|n| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut there: Vec<PathBuf> = fs::read_dir(parent)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(is_volume))
        .map(|entry| output.with_file_name(entry.file_name()))
        .collect();
    there.sort();
    there.into_iter().next()
}

fn partial_of(output: &Path) -> Result<PathBuf> {
    let mut name = output.file_name().context("output has no name")?.to_os_string();
    name.push(".partial");
    Ok(output.with_file_name(name))
}

/// Run `work` against a temporary neighbour of `output` and move it into
/// place only on success, so a failed run never leaves partial results under
/// the final name.
///
/// # Errors
///
/// What `work` returns, or a failure to move the result into place.
pub fn into_place(output: &Path, work: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let partial = partial_of(output)?;
    let _unfinished = Unfinished::begin();
    remove(&partial);
    let result = work(&partial).and_then(|()| {
        fs::rename(&partial, output).with_context(|| format!("cannot write {}", output.display()))
    });
    if result.is_err() {
        remove(&partial);
    }
    result
}

/// Best-effort removal of a file or directory tree.
pub(crate) fn remove(path: &Path) {
    for _ in 0..20 {
        let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        if fs::symlink_metadata(path).is_err() {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
}

pub(crate) fn was_cut_off(error: &anyhow::Error) -> bool {
    has_io_kind(error, pipe::ABORTED)
}

fn has_io_kind(error: &anyhow::Error, kind: io::ErrorKind) -> bool {
    error.chain().any(|cause| cause.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == kind))
}

/// What [`decode`] or [`list`] found.
#[derive(Clone, Debug)]
pub struct Recovered {
    /// Files in the video.
    pub files: u64,
    /// Bytes of file content.
    pub bytes: u64,
    /// How the video held up.
    pub stats: DecodeStats,
    /// Video frames a listing read, for formats that read only a part (else `None`).
    pub listed_frames: Option<u64>,
    /// Files that could not be given back whole (not written). Empty when everything came.
    pub damaged: Vec<Damaged>,
    /// The records after the last one read could not be named (a loss in a record's head and
    /// no table): files may be missing that are not in `damaged`.
    pub names_lost: bool,
}

/// A file the video holds but whose data is lost beyond repair.
#[derive(Clone, Debug)]
pub struct Damaged {
    /// Its path in the video.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where in the video the loss is, as `h:mm:ss`, when it could be found.
    pub at: Option<String>,
}

/// Recover and decrypt what `inputs` store into the new directory `output`.
/// Progress is counted in video frames.
///
/// # Errors
///
/// When `output` exists, the video is damaged beyond repair or was
/// modified, the key is wrong, more than `max_bytes` would be written, or
/// the meter is cancelled. Nothing is left at `output` then.
pub fn decode(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    ensure!(!output.exists(), "{} already exists", output.display());
    lay_out(ffmpeg, inputs, meter);
    if !inputs.is_empty() {
        match crate::f2::detect_any(ffmpeg, inputs, meter)? {
            Some(1) | None => {}
            Some(2) => {
                return crate::f2::decode(ffmpeg, inputs, output, identities, max_bytes, meter);
            }
            Some(other) => return Err(newer(other)),
        }
    }
    let mut recovered = None;
    into_place(output, |partial| {
        let mut source = VideoSource::open(ffmpeg, inputs, meter)?;
        let mut unpacked = Unpadded::new(open_stream(&mut source, identities)?);
        // Every chunk is authenticated before it reaches the unpacker; the
        // last one also proves that nothing was cut off.
        let summary =
            pellicula_archive::unpack(&mut unpacked, partial, max_bytes).map_err(explain)?;
        drop(unpacked);
        let stats = source.finish()?;
        recovered = Some(Recovered {
            files: summary.files,
            bytes: summary.bytes,
            stats,
            listed_frames: None,
            damaged: Vec::new(),
            names_lost: false,
        });
        Ok(())
    })?;
    recovered.context("nothing was recovered")
}

/// Recover only the files and directories named in `only` (and everything below a
/// directory) into the new directory `output`, reading only the frames they lie in.
/// Format 2 videos only.
///
/// # Errors
///
/// As for [`decode`]; also when a name is not in the video or the video is in format 1.
pub fn decode_only(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    only: &[String],
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    ensure!(!output.exists(), "{} already exists", output.display());
    ensure!(!inputs.is_empty(), "no video given");
    lay_out(ffmpeg, inputs, meter);
    match crate::f2::detect_any(ffmpeg, inputs, meter)? {
        Some(2) => {
            crate::f2::decode_only(ffmpeg, inputs, output, only, identities, max_bytes, meter)
        }
        Some(1) | None => {
            bail!("--only works on videos in format 2; decode this one completely instead")
        }
        Some(other) => Err(newer(other)),
    }
}

/// How much `decode` may write by default into the folder that will hold
/// `output`: the free space there, less a margin, so that a video that
/// declares more than the disk holds is refused instead of filling the disk.
/// `None` when the free space cannot be read.
#[must_use]
pub fn default_limit(output: &Path) -> Option<u64> {
    const MARGIN: u64 = 64 << 20;
    let folder = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs4::available_space(folder).ok().map(|free| free.saturating_sub(MARGIN))
}

/// Call `visit` with the path and size (`None` for a directory) of every
/// entry `inputs` store, without extracting anything.
///
/// # Errors
///
/// As for [`decode`].
pub fn list(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
    meter: &Meter,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Recovered> {
    lay_out(ffmpeg, inputs, meter);
    if !inputs.is_empty() {
        match crate::f2::detect_any(ffmpeg, inputs, meter)? {
            Some(1) | None => {}
            Some(2) => return crate::f2::list(ffmpeg, inputs, identities, meter, visit),
            Some(other) => return Err(newer(other)),
        }
    }
    let mut source = VideoSource::open(ffmpeg, inputs, meter)?;
    let mut unpacked = Unpadded::new(open_stream(&mut source, identities)?);
    let lies_here = |path: &str, is_file| {
        if let Some(window) = meter.window() {
            window.lies_here(path, is_file);
        }
    };
    let summary = pellicula_archive::list(&mut unpacked, |path, size| {
        lies_here(path, size.is_some());
        visit(path, size);
    })
    .map_err(explain)?;
    lies_here("", false);
    drop(unpacked);
    let stats = source.finish()?;
    Ok(Recovered {
        files: summary.files,
        bytes: summary.bytes,
        stats,
        listed_frames: None,
        damaged: Vec::new(),
        names_lost: false,
    })
}

/// Decrypt the age file read from `source`.
pub(crate) fn open_stream<R: io::Read>(
    source: R,
    identities: &[Box<dyn age::Identity>],
) -> Result<impl io::Read + use<R>> {
    let decryptor = age::Decryptor::new(source).map_err(|e| unwrap_io(e, "not decryptable"))?;
    decryptor
        .decrypt(identities.iter().map(|identity| &**identity))
        .map_err(|e| unwrap_io(e, "cannot decrypt"))
}

/// Decrypt the age file read from `source`, which can be searched.
pub(crate) fn open_stream_seekable<R: io::Read + io::Seek>(
    source: R,
    identities: &[Box<dyn age::Identity>],
) -> Result<impl io::Read + io::Seek + use<R>> {
    let decryptor = age::Decryptor::new(source).map_err(|e| unwrap_io(e, "not decryptable"))?;
    decryptor
        .decrypt(identities.iter().map(|identity| &**identity))
        .map_err(|e| unwrap_io(e, "cannot decrypt"))
}

/// What [`verify`] found.
#[derive(Clone, Debug)]
pub struct Health {
    /// Encrypted bytes the video carries.
    pub bytes: u64,
    /// How the video held up.
    pub stats: DecodeStats,
}

impl Health {
    /// More than half of the protection of some group is used up: the video
    /// still decodes, but one more round of damage may make it unreadable.
    #[must_use]
    pub fn is_worn(&self) -> bool {
        self.stats.worst_group_missing * 2 > u32::from(self.stats.group_parity)
    }
}

/// The lost frames of a video, as `verify --map` shows them.
#[derive(Clone, Debug)]
pub struct LossReport {
    /// The map, in words.
    pub text: String,
    /// Data frames that cannot be rebuilt: the video does not decode completely.
    pub beyond_repair: u64,
    #[allow(missing_docs)]
    pub files: Vec<String>,
    #[allow(missing_docs)]
    pub names_unread: Option<Reason>,
}

/// As [`verify`], and a map of the lost frames as times in the video; with a key, the
/// files that lie in data that cannot be rebuilt. Format 2 videos only.
///
/// # Errors
///
/// When the video is in format 1, cannot be read, or the meter is cancelled.
pub fn verify_map(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
    meter: &Meter,
) -> Result<(Health, LossReport)> {
    ensure!(!inputs.is_empty(), "no video given");
    lay_out(ffmpeg, inputs, meter);
    match crate::f2::detect_any(ffmpeg, inputs, meter)? {
        Some(2) => crate::f2::verify_map(ffmpeg, inputs, identities, meter),
        Some(1) | None => bail!("--map works on videos in format 2"),
        Some(other) => Err(newer(other)),
    }
}

/// Check that `inputs` decode completely, without a key.
///
/// # Errors
///
/// When the stream cannot be recovered, or the meter is cancelled.
pub fn verify(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Health> {
    lay_out(ffmpeg, inputs, meter);
    if !inputs.is_empty() {
        match crate::f2::detect_any(ffmpeg, inputs, meter)? {
            Some(1) | None => {}
            Some(2) => return crate::f2::verify(ffmpeg, inputs, meter),
            Some(other) => return Err(newer(other)),
        }
    }
    let mut source = VideoSource::open(ffmpeg, inputs, meter)?;
    let bytes = io::copy(&mut source, &mut io::sink())?;
    let stats = source.finish()?;
    Ok(Health { bytes, stats })
}

/// Download the video at `url` (`https://` only) to the new file `output`
/// with yt-dlp, at most `height` pixels high.
///
/// # Errors
///
/// When `output` exists, the address is refused or yt-dlp fails.
pub fn fetch(ffmpeg: &OsStr, yt_dlp: &OsStr, url: &str, output: &Path, height: u16) -> Result<()> {
    ensure!(!output.exists(), "{} already exists", output.display());
    crate::fetch::fetch(ffmpeg, yt_dlp, url, output, height, &Meter::new())
}

#[allow(missing_docs, clippy::missing_errors_doc)]
pub fn fetch_watched(
    ffmpeg: &OsStr,
    yt_dlp: &OsStr,
    url: &str,
    output: &Path,
    height: u16,
    meter: &Meter,
) -> Result<()> {
    ensure!(!output.exists(), "{} already exists", output.display());
    crate::fetch::fetch(ffmpeg, yt_dlp, url, output, height, meter)
}

/// Mark failures that come from the stored stream, not from this machine.
pub(crate) fn explain(error: ArchiveError) -> anyhow::Error {
    let stream_fault = matches!(&error, ArchiveError::Malformed(_))
        || matches!(&error, ArchiveError::Io { what, .. } if what == "cannot read the archive");
    let too_large = matches!(&error, ArchiveError::TooLarge { .. });
    let error = anyhow::Error::new(error);
    if too_large {
        error.context(
            "the partial output was removed; the files need more room than the folder has free, \
             or than --max-size allows",
        )
    } else if is_cancelled(&error) {
        anyhow::Error::new(Cancelled)
    } else if stream_fault {
        error.context("the data is damaged or was modified")
    } else {
        error
    }
}

/// age wraps failures of the underlying reader; show those as they are,
/// since "the video is damaged" is not a decryption problem.
fn unwrap_io(error: age::DecryptError, what: &'static str) -> anyhow::Error {
    match error {
        age::DecryptError::Io(e) => anyhow::Error::new(e),
        other => anyhow::Error::new(other).context(what),
    }
}

fn newer(version: u8) -> anyhow::Error {
    anyhow!(
        "This video was made in format {version}. This program reads formats 1 and 2. Get a newer Pellicula."
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_taken_when_any_part_of_it_is_there() {
        let dir = std::env::temp_dir().join(format!("pellicula-taken-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        for name in ["v.1.mp4", "v.0001.mp4", "v.002.mkv", "w.001.mp4", "v.abc.mp4", "v.mp4"] {
            fs::write(dir.join(name), "x").unwrap();
        }
        assert_eq!(first_volume_there(&dir.join("v.mp4")), None);
        fs::write(dir.join("v.003.mp4"), "x").unwrap();
        assert_eq!(first_volume_there(&dir.join("v.mp4")), Some(dir.join("v.003.mp4")));
        assert_eq!(first_volume_there(&dir.join("no folder").join("v.mp4")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn volumes_are_all_in_place_or_none_is() {
        let dir = std::env::temp_dir().join(format!("pellicula-vols-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let at = |name: &str| dir.join(name);
        let volumes = |second_exists: bool| {
            fs::write(at("v.001.mp4.partial"), "new1").unwrap();
            if second_exists {
                fs::write(at("v.002.mp4.partial"), "new2").unwrap();
            }
            Volumes {
                output: at("v.mp4"),
                limit: Some(1),
                force: true,
                made: vec![
                    (at("v.001.mp4.partial"), at("v.001.mp4")),
                    (at("v.002.mp4.partial"), at("v.002.mp4")),
                ],
                _unfinished: Unfinished::begin(),
            }
        };
        // The second volume cannot be moved into place: nothing changes,
        // and the volume that was already there comes back.
        fs::write(at("v.001.mp4"), "old1").unwrap();
        assert!(volumes(false).commit().is_err());
        assert_eq!(fs::read_to_string(at("v.001.mp4")).unwrap(), "old1");
        assert!(!at("v.002.mp4").exists());
        assert!(!at("v.001.mp4.replaced").exists());
        // Without trouble both arrive and the old copy is gone.
        volumes(true).commit().unwrap();
        assert_eq!(fs::read_to_string(at("v.001.mp4")).unwrap(), "new1");
        assert_eq!(fs::read_to_string(at("v.002.mp4")).unwrap(), "new2");
        assert!(!at("v.001.mp4.replaced").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn volumes_are_numbered_before_the_extension() {
        assert_eq!(volume_name(Path::new("a/v.mp4"), 2), Path::new("a/v.002.mp4"));
        assert_eq!(volume_name(Path::new("v"), 12), Path::new("v.012"));
    }

    #[test]
    fn presets_and_splitting_set_the_video_timing() {
        let mut job = EncodeJob::new("in".into(), "out.mp4".into(), Preset::Max);
        assert_eq!((job.cell, job.hold, job.fps), (4, 1, 60));
        job.split_every(10);
        assert_eq!(job.volume_frames, Some(36_000));
        assert_eq!(Preset::default(), Preset::Fast);
        assert_eq!(Preset::Safe.settings(), (8, 3, 30));
        assert_eq!(Preset::Balanced.settings(), (8, 1, 30));
    }

    #[test]
    fn input_size_counts_regular_files_only() {
        let dir = std::env::temp_dir().join(format!("pellicula-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a"), [0u8; 10]).unwrap();
        fs::write(dir.join("sub/b"), [0u8; 5]).unwrap();
        assert_eq!(input_size(&dir), 15);
        assert_eq!(input_size(&dir.join("a")), 10);
        assert_eq!(input_size(&dir.join("missing")), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn worn_means_more_than_half_of_the_parity_is_used() {
        let health = |missing| Health {
            bytes: 0,
            stats: DecodeStats {
                worst_group_missing: missing,
                group_parity: 32,
                ..DecodeStats::default()
            },
        };
        assert!(!health(16).is_worn());
        assert!(health(17).is_worn());
    }

    #[test]
    #[cfg(windows)]
    fn a_half_file_that_is_still_open_is_removed_when_it_is_let_go() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let path = std::env::temp_dir().join(format!("pellicula-held-{}", std::process::id()));
        let held =
            fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(&path).unwrap();
        let letting_go = thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(400));
            drop(held);
        });
        remove(&path);
        letting_go.join().unwrap();
        assert!(!path.exists());
    }

    struct Stops {
        after: usize,
    }

    impl Write for Stops {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.after == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = buf.len().min(self.after);
            self.after -= n;
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn nothing_is_packed_after_the_way_out_has_closed() {
        let file = std::env::temp_dir().join(format!("pellicula-stops-{}", std::process::id()));
        let mut state = 88_172_645_463_325_252_u64;
        let bytes = std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()
        });
        fs::write(&file, bytes.take(100_000).flatten().collect::<Vec<u8>>()).unwrap();
        let meter = Meter::default();
        for after in (0..700_000).step_by(35_000) {
            let mut packed = FrameEncoder::new(Stops { after });
            let out = Metered::new(&mut packed, &meter);
            assert!(pellicula_archive::pack(&file, out).is_err(), "closed after {after} bytes");
        }
        let _ = fs::remove_file(&file);
    }
}
