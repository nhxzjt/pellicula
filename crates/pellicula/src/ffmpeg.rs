//! Running FFmpeg as a child process.
//!
//! FFmpeg parses untrusted video, so it is kept at arm's length: a separate
//! process, given exact file paths (never interpreted as options or URLs),
//! and allowed to open only local files, a short list of containers and a
//! short list of video codecs.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result, bail};
use pellicula_codec::FRAME_LEN;

use crate::film::Start;
use crate::meter::Meter;
use crate::sandbox::{self, Grant};

const SIZE: &str = "1920x1080";
/// Containers the decoder may open: MP4/MOV, Matroska/WebM and MPEG-TS.
pub(crate) const FORMATS: &str = "mov,matroska,mpegts";
/// Video codecs and decoders FFmpeg may use. The whitelist is checked against
/// the names of decoders as well as codecs, and the one that reads AV1 in
/// software is `libdav1d` (or `libaom-av1`), not `av1`, which only does
/// hardware; leaving them out made every AV1 video unreadable.
pub(crate) const CODECS: &str = "h264,hevc,vp8,vp9,av1,libdav1d,libaom-av1";

/// Said when FFmpeg refuses a codec or cannot open its decoder.
fn explain(said: &str) -> Option<&'static str> {
    let lower = said.to_ascii_lowercase();
    if lower.contains("format not on whitelist") {
        Some("the file is not an MP4, MOV, MKV, WebM or TS video, and no other kind is opened")
    } else if lower.contains("not on whitelist") || lower.contains("error while opening decoder") {
        Some(
            "this FFmpeg cannot decode the video's codec; for AV1 it needs libdav1d or libaom \
             (`pellicula doctor` shows which decoders it has)",
        )
    } else {
        None
    }
}

/// `file:` makes FFmpeg treat the rest as a plain path, whatever it looks like.
fn file_url(path: &Path) -> OsString {
    // Whole paths: a confined FFmpeg does not start in this folder.
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut url = OsString::from("file:");
    url.push(whole);
    url
}

fn base(program: &OsStr, grant: &Grant<'_>) -> Result<(Command, sandbox::Hold)> {
    let (mut cmd, hold) = sandbox::command(program, grant)?;
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    Ok((cmd, hold))
}

fn spawn(mut cmd: Command, program: &OsStr) -> Result<Child> {
    cmd.spawn().with_context(|| {
        format!(
            "cannot run {}; install FFmpeg or pass --ffmpeg <path>",
            Path::new(program).display()
        )
    })
}

fn finish(child: &mut Child, what: &str) -> Result<()> {
    let status = child.wait().with_context(|| format!("waiting for FFmpeg ({what})"))?;
    if !status.success() {
        bail!("FFmpeg failed while {what} ({status})");
    }
    Ok(())
}

fn disk_is_full(file: &Path) -> bool {
    const NEARLY_NOTHING: u64 = 4 << 20;
    let whole = std::path::absolute(file).unwrap_or_else(|_| file.to_owned());
    whole
        .parent()
        .and_then(|folder| fs4::available_space(folder).ok())
        .is_some_and(|free| free < NEARLY_NOTHING)
}

fn stopped(output: &Path) -> String {
    if disk_is_full(output) {
        format!("the disk is full: the video cannot be written to {}", output.display())
    } else {
        "FFmpeg stopped accepting frames".to_owned()
    }
}

pub(crate) fn transport_stream_to_mp4(program: &OsStr, stream: &Path, output: &Path) -> Result<()> {
    let source = std::fs::File::open(stream).context("cannot open the downloaded video")?;
    std::fs::File::create(output).with_context(|| format!("cannot create {}", output.display()))?;
    let (mut cmd, _hold) = base(program, &Grant::Write(output))?;
    cmd.args(["-y", "-protocol_whitelist", "pipe", "-format_whitelist", "mpegts"])
        .args(["-f", "mpegts", "-i", "pipe:0", "-map", "0:v:0", "-c", "copy"])
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(file_url(output))
        .stdin(source)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    finish(&mut spawn(cmd, program)?, "packing the downloaded video as MP4")
}

/// Encodes luma frames into an MP4 file.
pub(crate) struct VideoWriter {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    output: PathBuf,
    _hold: sandbox::Hold,
}

impl VideoWriter {
    /// `keyint`: at most this many video frames between key frames (FFmpeg decides when `None`).
    pub(crate) fn create(
        program: &OsStr,
        output: &Path,
        crf: u8,
        fps: u8,
        keyint: Option<u16>,
    ) -> Result<Self> {
        // The file exists before FFmpeg starts, so that FFmpeg can be
        // allowed to write this one file and nothing else.
        std::fs::File::create(output)
            .with_context(|| format!("cannot create {}", output.display()))?;
        let (mut cmd, hold) = base(program, &Grant::Write(output))?;
        cmd.args(["-y", "-f", "rawvideo", "-pix_fmt", "gray", "-video_size", SIZE])
            .args(["-framerate", &fps.to_string(), "-i", "pipe:0", "-an"])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", &crf.to_string()])
            .args(keyint.map(|n| ["-g".to_owned(), n.to_string()]).into_iter().flatten())
            .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart", "-f", "mp4"])
            .arg(file_url(output))
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        let mut child = spawn(cmd, program)?;
        let stdin = child.stdin.take().context("FFmpeg has no input pipe")?;
        let stdin = Some(BufWriter::with_capacity(FRAME_LEN, stdin));
        Ok(Self { child, stdin, output: output.to_owned(), _hold: hold })
    }

    pub(crate) fn write(&mut self, luma: &[u8]) -> Result<()> {
        let stdin = self.stdin.as_mut().context("video already finished")?;
        stdin.write_all(luma).with_context(|| stopped(&self.output))
    }

    pub(crate) fn finish(mut self) -> Result<()> {
        if let Some(mut stdin) = self.stdin.take() {
            stdin.flush().with_context(|| stopped(&self.output))?;
        }
        finish(&mut self.child, "writing the video").with_context(|| stopped(&self.output))
    }
}

impl Drop for VideoWriter {
    /// A video abandoned half way stops FFmpeg at once, so the unfinished
    /// file is closed and can be removed. After `finish` this does nothing.
    fn drop(&mut self) {
        if self.stdin.take().is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Decodes a video file into luma frames, scaled to the format's frame size.
pub(crate) struct VideoReader {
    child: Child,
    stdout: BufReader<ChildStdout>,
    /// What FFmpeg wrote to its error stream, shown only if it fails.
    complaints: Option<JoinHandle<String>>,
    input: PathBuf,
    start: Start,
    frames: u64,
    _hold: sandbox::Hold,
}

/// Most of the error stream worth keeping.
const COMPLAINT_LIMIT: u64 = 4096;

impl VideoReader {
    pub(crate) fn open(program: &OsStr, input: &Path) -> Result<Self> {
        Self::open_from(program, input, &[], Start::At(0.0))
    }

    /// Only the last `seconds` of the video, found without reading the rest.
    pub(crate) fn open_tail(program: &OsStr, input: &Path, seconds: f64) -> Result<Self> {
        let place = ["-sseof", &format!("-{seconds:.3}")];
        Self::open_from(program, input, &place, Start::BeforeEnd(seconds))
    }

    /// The video from `start` seconds on, found without reading what comes before
    /// (FFmpeg decodes from the key frame before it).
    pub(crate) fn open_at(program: &OsStr, input: &Path, start: f64) -> Result<Self> {
        let start = start.max(0.0);
        Self::open_from(program, input, &["-ss", &format!("{start:.3}")], Start::At(start))
    }

    fn open_from(
        program: &OsStr,
        input: &Path,
        before_input: &[&str],
        start: Start,
    ) -> Result<Self> {
        let (mut cmd, hold) = base(program, &Grant::Read(input))?;
        cmd.args(["-nostdin", "-protocol_whitelist", "file,pipe"])
            .args(before_input)
            .args(["-format_whitelist", FORMATS, "-codec_whitelist", CODECS])
            .arg("-i")
            .arg(file_url(input))
            .args(["-map", "0:v:0", "-an", "-sn", "-dn", "-fps_mode", "passthrough"])
            .args(["-vf", "scale=1920:1080:flags=bicubic"])
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn(cmd, program)?;
        let stdout = child.stdout.take().context("FFmpeg has no output pipe")?;
        let stderr = child.stderr.take().context("FFmpeg has no error pipe")?;
        // Drained on its own thread so a chatty FFmpeg can never block on it.
        let complaints = thread::spawn(move || {
            let mut kept = String::new();
            let mut stderr = stderr;
            let _ = (&mut stderr).take(COMPLAINT_LIMIT).read_to_string(&mut kept);
            let _ = io::copy(&mut stderr, &mut io::sink());
            kept
        });
        Ok(Self {
            child,
            stdout: BufReader::with_capacity(FRAME_LEN, stdout),
            complaints: Some(complaints),
            input: input.to_owned(),
            start,
            frames: 0,
            _hold: hold,
        })
    }

    /// Fill `luma` with the next frame. Returns `false` at the end of the video.
    pub(crate) fn read(&mut self, luma: &mut [u8]) -> Result<bool> {
        let mut filled = 0;
        while filled < luma.len() {
            match self.stdout.read(&mut luma[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e).context("reading frames from FFmpeg"),
            }
        }
        match filled {
            0 => Ok(false),
            n if n == luma.len() => {
                self.frames += 1;
                Ok(true)
            }
            _ => bail!("FFmpeg ended in the middle of a frame"),
        }
    }

    pub(crate) fn show_on(&self, meter: &Meter, luma: &[u8]) {
        if let Some(window) = meter.window() {
            window.saw(&self.input, self.start, self.frames.saturating_sub(1), luma);
        }
    }

    /// Wait for FFmpeg after the last frame and report its verdict.
    pub(crate) fn finish(mut self) -> Result<()> {
        let status = self.child.wait().context("waiting for FFmpeg")?;
        let said = self.complaints.take().and_then(|t| t.join().ok()).unwrap_or_default();
        if !status.success() {
            let cause = explain(&said).map(|c| format!(" Cause: {c}.")).unwrap_or_default();
            // FFmpeg's own report runs to many lines; the last says what stopped it
            let last = said.trim().lines().last().unwrap_or_default().trim();
            bail!("FFmpeg could not read the video ({status}): {last}{cause}");
        }
        Ok(())
    }
}

impl Drop for VideoReader {
    /// A reader abandoned half way stops FFmpeg instead of leaving it to
    /// fail on a closed pipe. After `finish` this does nothing.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod codec_tests {
    use super::*;

    #[test]
    fn every_decoder_ffmpeg_picks_for_a_listed_codec_is_allowed() {
        // Skipped where there is no FFmpeg; the end-to-end test in tests/cli.rs
        // decodes real files of each codec.
        let Ok(out) =
            std::process::Command::new("ffmpeg").args(["-hide_banner", "-decoders"]).output()
        else {
            return;
        };
        let listing = String::from_utf8_lossy(&out.stdout);
        let allowed: Vec<&str> = CODECS.split(',').collect();
        for (codec, software) in
            [("h264", "h264"), ("hevc", "hevc"), ("vp8", "vp8"), ("vp9", "vp9")]
        {
            assert!(allowed.contains(&software), "{codec}");
        }
        // Whatever software decoder FFmpeg has for AV1 must be on the list.
        for line in listing.lines().filter(|l| l.contains("(codec av1)")) {
            let name = line.split_whitespace().nth(1).unwrap();
            if name.starts_with("lib") {
                assert!(allowed.contains(&name), "{name} is not allowed");
            }
        }
    }

    #[test]
    fn a_whitelist_refusal_names_its_cause() {
        assert!(explain("Codec (libdav1d) not on whitelist").is_some());
        assert!(explain("Invalid data found").is_none());
    }
}
