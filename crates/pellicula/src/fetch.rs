//! Downloading a video from a host with `yt-dlp`.
//!
//! `yt-dlp` is a separate program, run with the user's configuration ignored
//! so that it does exactly what is asked here and nothing else.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail, ensure};

use crate::sandbox;

/// Arguments for one download: the video-only stream of the wanted height
/// with the highest bitrate, or the closest below it, not AV1 if anything
/// else is offered.
fn arguments(url: &str, output: &Path, height: u16) -> Result<Vec<OsString>> {
    ensure!(url.starts_with("https://"), "the address must start with https://");
    ensure!(
        !url.chars().any(|c| c.is_whitespace() || c.is_control()),
        "the address contains spaces or control characters"
    );
    // `%` starts a field in yt-dlp's output template; double it to keep it literal.
    let template = output.to_str().context("output path is not valid Unicode")?.replace('%', "%%");
    // Anything but AV1 first: in the survival matrix (docs/HOSTS.md) x264
    // and libvpx agreed with each other, while the two AV1 encoders tried
    // differed by a factor of two to four in the bitrate they needed. AV1 is
    // taken only when the host offers nothing else.
    let format = format!(
        "bv[height={height}][vcodec!^=av01]/bv[height<={height}][vcodec!^=av01]\
         /bv[height={height}]/bv[height<={height}]/bv*[height<=?{height}]"
    );
    let fixed = ["--no-config", "--no-playlist", "--no-exec", "--format-sort", "br", "--format"];
    let mut args: Vec<OsString> = fixed.iter().map(OsString::from).collect();
    args.extend([format.into(), "--output".into(), template.into(), "--".into(), url.into()]);
    Ok(args)
}

/// A folder made for one download, removed at the end whatever happened.
struct Workroom(PathBuf);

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
        std::fs::create_dir_all(room.join("tmp"))
            .context("cannot make a folder for the download")?;
        Ok(Self(std::path::absolute(&room).unwrap_or(room)))
    }
}

impl Drop for Workroom {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

/// Download the video at `url` to `output`. yt-dlp, and the Deno it starts,
/// run confined where the system allows: network yes, files only in a
/// folder made for this download.
pub(crate) fn fetch(program: &OsStr, url: &str, output: &Path, height: u16) -> Result<()> {
    let room = Workroom::beside(output)?;
    let name = output.file_name().context("the output has no file name")?;
    let inside = room.0.join(name);
    let read_dirs: Vec<PathBuf> = deno_folder().into_iter().collect();
    let mut cmd = sandbox::download_command(program, &room.0, &read_dirs)?;
    cmd.args(arguments(url, &inside, height)?).stdin(Stdio::null());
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
    let mut child = cmd.spawn().with_context(|| {
        format!(
            "cannot run {}; install yt-dlp or pass --yt-dlp <path>",
            Path::new(program).display()
        )
    })?;
    let mut said = String::new();
    if let Some(stderr) = child.stderr.take() {
        let _ = stderr.take(64 * 1024).read_to_string(&mut said);
    }
    let status = child.wait().context("waiting for yt-dlp")?;
    if !status.success() {
        let last = said.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or_default();
        bail!("yt-dlp failed ({status}) {last}");
    }
    ensure!(inside.is_file(), "yt-dlp reported success but wrote no file");
    std::fs::rename(&inside, output).context("cannot move the downloaded video into place")?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_always_the_last_argument_after_a_separator() {
        let args =
            arguments("https://example.com/watch?v=-oops", Path::new("50%.mp4"), 720).unwrap();
        let text: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(text[text.len() - 2..], ["--", "https://example.com/watch?v=-oops"]);
        assert!(text.contains(&concat!(
            "bv[height=720][vcodec!^=av01]/bv[height<=720][vcodec!^=av01]",
            "/bv[height=720]/bv[height<=720]/bv*[height<=?720]"
        )));
        assert!(text.contains(&"50%%.mp4"));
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
            assert!(arguments(bad, Path::new("o.mp4"), 1080).is_err(), "{bad:?} was accepted");
        }
    }
}
