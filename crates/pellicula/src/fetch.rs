//! Downloading a video from a host with `yt-dlp`.
//!
//! `yt-dlp` is a separate program, run with the user's configuration ignored
//! so that it does exactly what is asked here and nothing else.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::meter::Meter;
use crate::stop::Unfinished;
use crate::{ffmpeg, sandbox};

const INSIDE: &str = "video.mp4";
const TOLD: &str = "pellicula ";
const PROGRESS: &str = "download:pellicula %(progress.downloaded_bytes)s \
     %(progress.total_bytes)s %(progress.total_bytes_estimate)s";
const LOOK_EVERY: Duration = Duration::from_millis(50);
const TRIES_TO_CLEAR: u32 = 40;

/// Arguments for one download: the video-only stream of the wanted height
/// with the highest bitrate, or the closest below it, not AV1 if anything
/// else is offered.
fn arguments(url: &str, height: u16) -> Result<Vec<OsString>> {
    ensure!(url.starts_with("https://"), "the address must start with https://");
    ensure!(
        !url.chars().any(|c| c.is_whitespace() || c.is_control()),
        "the address contains spaces or control characters"
    );
    // Anything but AV1 first: in the survival matrix (docs/HOSTS.md) x264
    // and libvpx agreed with each other, while the two AV1 encoders tried
    // differed by a factor of two to four in the bitrate they needed. AV1 is
    // taken only when the host offers nothing else.
    let wanted = [
        format!("bv[height={height}][vcodec!^=av01]"),
        format!("bv[height<={height}][vcodec!^=av01]"),
        format!("bv[height={height}]"),
        format!("bv[height<={height}]"),
        format!("bv*[height<=?{height}]"),
    ];
    let format = wanted.map(|w| format!("{w}[protocol!*=m3u8]/{w}")).join("/");
    let fixed = ["--no-config", "--no-playlist", "--no-exec", "--format-sort", "br", "--format"];
    let mut args: Vec<OsString> = fixed.iter().map(OsString::from).collect();
    args.extend([format.into(), "--output".into(), INSIDE.into(), "--".into(), url.into()]);
    Ok(args)
}

fn is_transport_stream(video: &Path) -> bool {
    const PACKET: usize = 188;
    const SYNC: u8 = 0x47;
    let mut start = [0u8; 3 * PACKET];
    let read = std::fs::File::open(video).and_then(|mut file| file.read_exact(&mut start));
    read.is_ok() && start.chunks(PACKET).all(|packet| packet[0] == SYNC)
}

fn seen_from_anywhere(program: &OsStr) -> Result<OsString> {
    let path = Path::new(program);
    if path.components().count() < 2 {
        return Ok(program.to_owned());
    }
    let whole = std::path::absolute(path).context("cannot tell where the downloader is")?;
    Ok(whole.into_os_string())
}

/// A folder made for one download, removed at the end whatever happened.
struct Workroom(PathBuf, Unfinished);

impl Workroom {
    /// Beside `output`, so the finished file can be moved with a rename.
    fn beside(output: &Path) -> Result<Self> {
        let parent =
            output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut random = [0u8; 6];
        getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
        let mut name = String::new();
        for byte in random {
            let _ = write!(name, "{byte:02x}");
        }
        let room = parent.join(format!(".pellicula-fetch-{name}"));
        let unfinished = Unfinished::begin();
        std::fs::create_dir_all(room.join("tmp"))
            .context("cannot make a folder for the download")?;
        Ok(Self(std::path::absolute(&room).unwrap_or(room), unfinished))
    }
}

impl Drop for Workroom {
    fn drop(&mut self) {
        for _ in 0..TRIES_TO_CLEAR {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                break;
            }
            thread::sleep(LOOK_EVERY);
        }
    }
}

/// The folder Deno is in, which yt-dlp's confined process must be able to read.
fn deno_folder() -> Option<PathBuf> {
    let found = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .flat_map(|dir| [dir.join("deno"), dir.join("deno.exe")])
            .find(|p| p.is_file())
    })?;
    std::fs::canonicalize(found).ok()?.parent().map(|p| {
        let text = p.to_string_lossy();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned())
    })
}

fn attend(child: &mut Child, meter: &Meter) -> Result<(ExitStatus, String)> {
    let (out, err) = (child.stdout.take(), child.stderr.take());
    thread::scope(|scope| {
        let said = scope.spawn(move || {
            let mut said = String::new();
            if let Some(err) = err {
                let _ = err.take(64 * 1024).read_to_string(&mut said);
            }
            said
        });
        scope.spawn(move || {
            for line in out.into_iter().flat_map(|out| BufReader::new(out).lines()) {
                let Ok(line) = line else { break };
                if let Some((done, total)) = progress(&line) {
                    meter.set_total(total);
                    meter.add(done.saturating_sub(meter.done()));
                }
            }
        });
        let status = loop {
            if let Some(status) = child.try_wait().context("waiting for yt-dlp")? {
                break status;
            }
            if let Err(stopped) = meter.check() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(stopped.into());
            }
            thread::sleep(LOOK_EVERY);
        };
        Ok((status, said.join().unwrap_or_default()))
    })
}

fn progress(line: &str) -> Option<(u64, u64)> {
    let mut parts = line.strip_prefix(TOLD)?.split_whitespace();
    let done = parts.next()?.parse().ok()?;
    let total = parts.find_map(|p| p.split('.').next()?.parse().ok())?;
    Some((done, total))
}

/// Download the video at `url` to `output`. yt-dlp, and the Deno it starts,
/// run confined where the system allows: network yes, files only in a
/// folder made for this download.
pub(crate) fn fetch(
    ffmpeg: &OsStr,
    program: &OsStr,
    url: &str,
    output: &Path,
    height: u16,
    meter: &Meter,
) -> Result<()> {
    ensure!(output.file_name().is_some(), "the output has no file name");
    let mut arguments = arguments(url, height)?;
    if meter.window().is_some() {
        let told = ["--newline", "--progress", "--progress-template", PROGRESS];
        arguments.splice(0..0, told.iter().map(OsString::from));
    }
    let room = Workroom::beside(output)?;
    let inside = room.0.join(INSIDE);
    let program = seen_from_anywhere(program)?;
    let read_dirs: Vec<PathBuf> = deno_folder().into_iter().collect();
    let mut cmd = sandbox::download_command(&program, &room.0, &read_dirs)?;
    cmd.args(arguments).current_dir(&room.0).stdin(Stdio::null());
    // Everything it writes, and the places it would look for settings, are
    // inside the folder: nothing of the user's is read or left behind.
    let tmp = room.0.join("tmp");
    cmd.env("TMPDIR", &tmp)
        .env("TEMP", &tmp)
        .env("TMP", &tmp)
        .env("HOME", &room.0)
        .env("XDG_CACHE_HOME", room.0.join("cache"))
        .env("USERPROFILE", &room.0)
        .env("DENO_DIR", room.0.join("deno"));
    // Without a console nobody sees yt-dlp's messages; keep them for errors.
    let hidden = sandbox::windows_hidden();
    if hidden {
        sandbox::quiet(&mut cmd).stdout(Stdio::null()).stderr(Stdio::piped());
    }
    if meter.window().is_some() {
        cmd.stdout(Stdio::piped());
    }
    let mut child = cmd.spawn().with_context(|| {
        format!(
            "cannot run {}; install yt-dlp or pass --yt-dlp <path>",
            Path::new(&program).display()
        )
    })?;
    let (status, said) = attend(&mut child, meter)?;
    if !status.success() {
        let last = said.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or_default();
        bail!("yt-dlp failed ({status}) {last}");
    }
    ensure!(inside.is_file(), "yt-dlp reported success but wrote no file");
    let packed = room.0.join("packed.mp4");
    let is_packed = is_transport_stream(&inside)
        && ffmpeg::transport_stream_to_mp4(ffmpeg, &inside, &packed).is_ok();
    let whole = if is_packed { packed } else { inside };
    std::fs::rename(whole, output).context("cannot move the downloaded video into place")?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_progress_of_the_downloader_is_read_with_or_without_an_exact_size() {
        assert_eq!(progress("pellicula 1024 4096 NA"), Some((1024, 4096)));
        assert_eq!(progress("pellicula 1024 NA 4096.7"), Some((1024, 4096)));
        assert_eq!(progress("pellicula 1024 NA NA"), None);
        assert_eq!(progress("[download] 100%"), None);
    }

    #[test]
    fn the_address_is_always_the_last_argument_after_a_separator() {
        let args = arguments("https://example.com/watch?v=-oops", 720).unwrap();
        let text: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(text[text.len() - 2..], ["--", "https://example.com/watch?v=-oops"]);
        let asked = text[text.iter().position(|a| *a == "--format").unwrap() + 1];
        let first = "bv[height=720][vcodec!^=av01]";
        assert!(asked.starts_with(&format!("{first}[protocol!*=m3u8]/{first}/bv[height<=720]")));
        assert!(asked.ends_with("/bv*[height<=?720]"));
        let named = text.iter().position(|a| *a == "--output").unwrap() + 1;
        assert_eq!(text[named], "video.mp4");
        assert_eq!(text[0], "--no-config");
    }

    #[test]
    fn only_plain_https_addresses_are_accepted() {
        for bad in [
            "http://example.com/v",
            "file:///etc/passwd",
            "--exec=calc",
            "ytsearch:cats",
            "https://example.com/a b",
            "https://example.com/a\nb",
            "",
        ] {
            assert!(arguments(bad, 1080).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn a_downloaded_stream_becomes_an_mp4_that_ffmpeg_reads() {
        let frozen = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/frozen/f2-16.mp4");
        let dir = std::env::temp_dir().join(format!("pellicula-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (stream, whole) = (dir.join("stream.mp4"), dir.join("whole.mp4"));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i", frozen, "-c", "copy", "-f", "mpegts"])
            .arg(&stream)
            .status();
        if made.is_ok_and(|status| status.success()) {
            sandbox::set_mode(sandbox::Mode::Off);
            assert!(is_transport_stream(&stream) && !is_transport_stream(Path::new(frozen)));
            ffmpeg::transport_stream_to_mp4(OsStr::new("ffmpeg"), &stream, &whole).unwrap();
            assert_eq!(&std::fs::read(&whole).unwrap()[4..8], b"ftyp");
            assert!(crate::probe::timing(OsStr::new("ffmpeg"), &whole).is_some());
            assert!(crate::probe::timing(OsStr::new("ffmpeg"), &stream).is_none());
        } else {
            assert!(std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(), "ffmpeg is required");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_downloader_given_by_a_path_is_found_from_every_folder() {
        assert_eq!(seen_from_anywhere(OsStr::new("yt-dlp")).unwrap(), "yt-dlp");
        let found = seen_from_anywhere(OsStr::new("tools/yt-dlp")).unwrap();
        assert!(Path::new(&found).is_absolute() && Path::new(&found).ends_with("tools/yt-dlp"));
    }
}
