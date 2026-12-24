#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;

use common::{Scratch, ffmpeg, have_ffmpeg, noise, ok, pellicula, read_all};

fn stored(dir: &Path, format: &str) -> Vec<(String, Vec<u8>)> {
    let album = dir.join("album");
    fs::create_dir_all(album.join("sub")).unwrap();
    fs::write(album.join("a.bin"), noise(60_000, 71)).unwrap();
    fs::write(album.join("sub").join("b.bin"), noise(40_000, 72)).unwrap();
    fs::write(album.join("z.txt"), "the last one\n".repeat(200)).unwrap();
    ok(&["keygen", "key.txt", "--classic"], dir);
    let encode = ["encode", "album", "made.mp4", "-R", "key.txt.pub", "--format", format];
    ok(&[&encode[..], &["-s", "balanced"]].concat(), dir);
    read_all(&album)
}

fn reads_back(dir: &Path, video: &str, format: &str, files: &[(String, Vec<u8>)]) {
    let label = format!("format {format}, {video}");
    ok(&["verify", video], dir);
    let listed = ok(&["list", video, "-i", "key.txt"], dir);
    let out = format!("out-{video}");
    ok(&["decode", video, &out, "-i", "key.txt"], dir);
    assert!(read_all(&dir.join(&out).join("album")) == files, "{label}: not what was stored");
    for (name, _) in files {
        assert!(listed.contains(name.as_str()), "{label}: {name} is not listed: {listed}");
    }
    if format == "2" {
        let one = format!("one-{video}");
        ok(&["decode", video, &one, "-i", "key.txt", "--only", "album/sub/b.bin"], dir);
        let back = read_all(&dir.join(&one).join("album"));
        assert!(back.len() == 1 && back[0].1 == noise(40_000, 72), "{label}: --only differs");
    }
}

fn every_container_a_host_sends(format: &str) {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new(&format!("containers-{format}"));
    let dir = &scratch.0;
    let files = stored(dir, format);
    ffmpeg(&["-i", "made.mp4", "-c", "copy", "-f", "mpegts", "stream.mp4"], dir);
    ffmpeg(&["-i", "made.mp4", "-c", "copy", "same.mkv"], dir);
    let host = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-f", "mpegts"];
    ffmpeg(&[&["-i", "made.mp4"][..], &host, &["again.mp4"]].concat(), dir);
    for video in ["stream.mp4", "same.mkv", "again.mp4"] {
        reads_back(dir, video, format, &files);
    }
}

#[test]
fn a_format_1_video_is_read_from_every_container_a_host_sends() {
    every_container_a_host_sends("1");
}

#[test]
fn a_format_2_video_is_read_from_every_container_a_host_sends() {
    every_container_a_host_sends("2");
}

#[test]
fn another_container_is_refused_and_the_sentence_says_which_ones_are_read() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("containers-other");
    let dir = &scratch.0;
    let picture = ["-f", "lavfi", "-i", "testsrc=s=1920x1080:d=1", "-c:v", "mpeg4", "other.avi"];
    ffmpeg(&picture, dir);
    let run = pellicula(&["verify", "other.avi"], dir);
    let said = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{said}");
    assert!(said.contains("MP4, MOV, MKV, WebM or TS"), "{said}");
    assert!(!said.contains("codec"), "{said}");
}
