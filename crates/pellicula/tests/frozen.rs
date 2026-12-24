//! Videos made by versions 0.6.0 and 0.6.1 must open with every later version.
//!
//! The files in `tests/frozen` were written once by the released programs and are never regenerated: if a change makes one of them stop
//! decoding, the change is wrong, not the file. Needs `ffmpeg`; see `cli.rs`
//! for how a missing one is treated.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn have_ffmpeg() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    found
}

fn frozen(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/frozen").join(name)
}

fn pellicula(args: &[&std::ffi::OsStr], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pellicula")).args(args).current_dir(dir).output().unwrap()
}

/// The 1500 bytes the 0.6.0 run stored in `album/sub/data.bin`.
fn data() -> Vec<u8> {
    let mut x = 0x9E37_79B9_u32;
    (0..1500)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn opens(video: &str, how: &[&str], name: &str) {
    opens_saying(video, how, name, "hello from 0.6.0\n");
}

fn opens_saying(video: &str, how: &[&str], name: &str, hello: &str) {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new(name);
    let video = frozen(video);
    let mut args: Vec<std::ffi::OsString> = vec!["decode".into(), video.into(), "out".into()];
    for arg in how {
        args.push(if Path::new(arg).extension().is_some() {
            frozen(arg).into()
        } else {
            (*arg).into()
        });
    }
    let args: Vec<&std::ffi::OsStr> = args.iter().map(AsRef::as_ref).collect();
    let out = pellicula(&args, &scratch.0);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read(scratch.0.join("out/album/hello.txt")).unwrap(), hello.as_bytes());
    assert_eq!(fs::read(scratch.0.join("out/album/sub/data.bin")).unwrap(), data());
}

#[test]
fn a_video_locked_with_a_passphrase_file_by_0_6_0_opens() {
    opens("pass.mp4", &["-P", "passphrase.txt"], "frozen-pass");
}

#[test]
fn a_video_locked_with_a_file_that_began_with_a_byte_order_mark_opens_both_ways() {
    // 0.6.0 took the mark and the carriage return into the passphrase.
    opens("bom.mp4", &["-P", "passphrase-bom.txt"], "frozen-bom");
}

#[test]
fn a_video_locked_to_a_key_by_0_6_0_opens() {
    opens("key.mp4", &["-i", "key.txt"], "frozen-key");
}

#[test]
fn a_video_made_by_0_6_1_opens_with_a_passphrase_and_with_a_key() {
    opens_saying(
        "v061-pass.mp4",
        &["-P", "passphrase.txt"],
        "frozen-061-pass",
        "hello from 0.6.1\n",
    );
    opens_saying("v061-key.mp4", &["-i", "v061-key.txt"], "frozen-061-key", "hello from 0.6.1\n");
}

#[test]
fn a_0_6_1_video_re_encoded_to_av1_by_libaom_opens() {
    opens_saying("v061-av1.mp4", &["-P", "passphrase.txt"], "frozen-061-av1", "hello from 0.6.1\n");
}

const FORMAT_2: &str = "hello from format 2\n";

#[test]
fn a_format_2_video_of_every_cell_size_opens() {
    for cell in ["16", "8", "4"] {
        let video = format!("f2-{cell}.mp4");
        opens_saying(&video, &["-P", "passphrase.txt"], &format!("frozen-f2-{cell}"), FORMAT_2);
    }
}

#[test]
fn a_format_2_video_locked_to_a_key_of_either_kind_opens() {
    opens_saying("f2-key.mp4", &["-i", "key.txt"], "frozen-f2-key", FORMAT_2);
    opens_saying("f2-key-pq.mp4", &["-i", "f2-key-pq.txt"], "frozen-f2-key-pq", FORMAT_2);
}
