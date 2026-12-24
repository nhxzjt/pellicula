//! Helpers the integration tests share: run the program and ffmpeg, make scratch folders.
#![allow(
    dead_code,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::as_conversions
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, PoisonError};

pub(crate) fn have_ffmpeg() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    found
}

/// The Python that has what `reference/decode2.py` needs, from `PELLICULA_REFERENCE_PYTHON`.
/// A run that sets `PELLICULA_REQUIRE_REFERENCE` (the gate) must have it: a test that is skipped
/// there would look like one that passed.
pub(crate) fn reference_python() -> Option<std::ffi::OsString> {
    let python = std::env::var_os("PELLICULA_REFERENCE_PYTHON");
    assert!(
        python.is_some() || std::env::var_os("PELLICULA_REQUIRE_REFERENCE").is_none(),
        "PELLICULA_REFERENCE_PYTHON must name a Python with lz4, numpy and pyrage"
    );
    python
}

pub(crate) fn pellicula(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pellicula")).args(args).current_dir(dir).output().unwrap()
}

pub(crate) fn ok(args: &[&str], dir: &Path) -> String {
    let out = pellicula(args, dir);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {}: {said}", out.status);
    String::from_utf8(out.stdout).unwrap()
}

pub(crate) fn ffmpeg(args: &[&str], dir: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg {args:?}");
}

pub(crate) struct Scratch(pub(crate) PathBuf, std::time::Instant);

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir, std::time::Instant::now())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // seen with `--nocapture`: where the time of a test file goes
        eprintln!("scratch {}: {:.1} s", self.0.display(), self.1.elapsed().as_secs_f64());
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = 0x9E37_79B9_u32 ^ seed;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

pub(crate) fn read_all(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(here) = stack.pop() {
        for entry in fs::read_dir(&here).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            } else {
                let rel =
                    entry.path().strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                found.push((rel, fs::read(entry.path()).unwrap()));
            }
        }
    }
    found.sort();
    found
}

/// Remove `from` to `to` seconds of `a.mp4` into `name`.
pub(crate) fn cut_out(dir: &Path, from: &str, to: &str, name: &str) {
    ffmpeg(
        &[
            "-i",
            "a.mp4",
            "-vf",
            &format!("select='not(between(t,{from},{to}))',setpts=N/FRAME_RATE/TB"),
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "12",
            "-pix_fmt",
            "yuv420p",
            name,
        ],
        dir,
    );
}

pub(crate) fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

static SHARED: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// A folder that `build` fills once for all the tests of this file that ask for `name`: an
/// encode costs seconds, and most tests only read it, cut it or re-encode a copy.
pub(crate) fn shared(name: &str, build: impl FnOnce(&Path)) -> PathBuf {
    let mut made = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, dir)) = made.iter().find(|(n, _)| n == name) {
        return dir.clone();
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("shared-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    build(&dir);
    made.push((name.to_owned(), dir.clone()));
    dir
}

impl Scratch {
    /// A scratch folder for `test` that starts as a copy of the shared folder `from`.
    pub(crate) fn copy_of(test: &str, from: &Path) -> Self {
        let s = Self::new(test);
        copy_dir(from, &s.0);
        s
    }
}
