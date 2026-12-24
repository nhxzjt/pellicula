//! The leader of a format 2 video: two cards and the description of the format at the start of
//! every volume, read back after the video is re-encoded, not in the way of any reader, left
//! out by `--no-leader`, and cut off without costing anything but itself.
//! Needs `ffmpeg`; skipped without it unless `PELLICULA_REQUIRE_FFMPEG` is set.

#![allow(
    clippy::print_stdout,
    clippy::panic,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::as_conversions
)]

mod common;

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use common::{Scratch, cut_out, ffmpeg, have_ffmpeg, noise, ok, pellicula, read_all};
use pellicula_codec::{FORMAT_CARD, read_description};

const FRAME: usize = 1920 * 1080;

fn album(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let files = vec![
        ("a.txt".to_owned(), "plain words\n".repeat(400).into_bytes()),
        ("b.bin".to_owned(), noise(40_000, 5)),
        ("sub/c.bin".to_owned(), noise(9_000, 6)),
    ];
    for (name, bytes) in &files {
        let path = name.split('/').fold(dir.join("album"), |p, part| p.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
    files
}

fn encode(dir: &Path, name: &str, extra: &[&str]) {
    let args = ["encode", "album", name, "-P", "pw.txt", "--format", "2", "-s", "safe"];
    ok(
        &[&args[..], &["--depth", "7", "--group-data", "10", "--group-parity", "6"], extra]
            .concat(),
        dir,
    );
}

/// The album with the leader, encoded once for the file: every test gets a copy.
fn with_leader(name: &str) -> (Scratch, Vec<(String, Vec<u8>)>) {
    let shared = common::shared("leader-a", |d| {
        album(d);
        encode(d, "a.mp4", &[]);
    });
    let s = Scratch::copy_of(name, &shared);
    let files = {
        let probe = Scratch::new(&format!("{name}-files"));
        let files = album(&probe.0);
        drop(probe);
        files
    };
    (s, files)
}

/// The first `seconds` of a video as pictures at 1920x1080, grey.
struct Pictures {
    child: std::process::Child,
    out: std::process::ChildStdout,
}

impl Pictures {
    fn open(dir: &Path, video: &str, seconds: u32) -> Self {
        let mut child = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-i", video, "-t", &seconds.to_string()])
            .args(["-vf", "scale=1920:1080", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
            .current_dir(dir)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        Self { child, out }
    }
}

impl Iterator for Pictures {
    type Item = std::io::Result<Vec<u8>>;
    fn next(&mut self) -> Option<Self::Item> {
        let mut luma = vec![0u8; FRAME];
        self.out.read_exact(&mut luma).ok().map(|()| Ok(luma))
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn description(dir: &Path, video: &str) -> Option<Vec<u8>> {
    read_description(Pictures::open(dir, video, 40))
}

fn decoded_equals(
    dir: &Path,
    videos: &[&str],
    out: &str,
    files: &[(String, Vec<u8>)],
    extra: &[&str],
) {
    let mut args = vec!["decode"];
    args.extend(videos);
    args.extend([out, "-P", "pw.txt"]);
    args.extend(extra);
    let run = pellicula(&args, dir);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let mut got: Vec<_> = read_all(&dir.join(out))
        .into_iter()
        .map(|(p, b)| (p.strip_prefix("album/").unwrap_or(&p).to_owned(), b))
        .collect();
    let mut want = files.to_vec();
    got.sort();
    want.sort();
    assert!(got == want, "{videos:?}: not the files that were stored");
}

#[test]
fn every_video_begins_with_the_description_and_still_reads() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files) = with_leader("f2-leader");
    assert_eq!(description(&s.0, "a.mp4").as_deref(), Some(FORMAT_CARD), "not in the video");
    decoded_equals(&s.0, &["a.mp4"], "out", &files, &[]);
    // a listing and one file, which jump by the table over the leader
    let listed = ok(&["list", "a.mp4", "-P", "pw.txt"], &s.0);
    assert!(listed.contains("sub/c.bin"), "{listed}");
    // the independent Python reader passes over the leader as well
    if let Some(python) = common::reference_python() {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/decode2.py");
        let run = Command::new(python)
            .arg("-I")
            .arg(script)
            .args(["a.mp4", "py", "--passphrase-file", "pw.txt"])
            .current_dir(&s.0)
            .output()
            .unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let got: Vec<_> = read_all(&s.0.join("py"))
            .into_iter()
            .map(|(p, b)| (p.strip_prefix("album/").unwrap_or(&p).to_owned(), b))
            .collect();
        let mut want = files.clone();
        want.sort();
        assert!(got == want, "the Python reader gives other files than were stored");
    }
    // --no-leader: nothing for a person, everything for a reader
    encode(&s.0, "bare.mp4", &["--no-leader"]);
    assert!(description(&s.0, "bare.mp4").is_none(), "the leader was not left out");
    decoded_equals(&s.0, &["bare.mp4"], "bare-out", &files, &[]);
    let with = fs::metadata(s.0.join("a.mp4")).unwrap().len();
    let without = fs::metadata(s.0.join("bare.mp4")).unwrap().len();
    println!("sizes: with leader {with}, without {without}");
    assert!(with > without);
}

/// Leader frames cut off: everything but the leader is read, every way there is. `all` tries
/// five cut ends; otherwise the middle of the first card and the end of the leader stand for them.
fn cut_the_leader(all: bool, name: &str) {
    if !have_ffmpeg() {
        return;
    }
    let (s, files) = with_leader(name);
    // 5 s + 10 s + 10 s of cards, then 38 frames shown 3 times at the 30 fps of the safe setting
    let leader_end = 25.0 + 38.0 * 3.0 / 30.0;
    // the cut ends: in the first card, in the second, in the third, in the description, at the end of the leader
    for (n, end) in [2.0, 7.5, 17.0, 26.0, leader_end - 0.02].into_iter().enumerate() {
        if !all && n != 1 && n != 4 {
            continue;
        }
        let video = format!("cut{n}.mp4");
        cut_out(&s.0, "0", &format!("{end:.3}"), &video);
        if n == 4 {
            assert!(description(&s.0, &video).is_none(), "{video}: the leader is still there");
        }
        decoded_equals(&s.0, &[&video], &format!("cut-out{n}"), &files, &[]);
        let listed = ok(&["list", &video, "-P", "pw.txt"], &s.0);
        assert!(listed.contains("sub/c.bin"), "{video}: {listed}");
        ok(&["verify", &video], &s.0);
        let one = format!("cut-one{n}");
        decoded_equals(&s.0, &[&video], &one, &files[2..], &["--only", "album/sub/c.bin"]);
    }
}

#[test]
fn cutting_the_leader_off_costs_nothing_but_the_leader() {
    cut_the_leader(false, "f2-leader-cut");
}

/// Five cut ends: slow, run before a release (`--include-ignored`).
#[test]
#[ignore = "slow: five re-encodes of the cut video; run before a release"]
fn cutting_into_every_part_of_the_leader_costs_nothing_but_the_leader() {
    cut_the_leader(true, "f2-leader-cut-all");
}

/// The description is read after a video site's re-encodes (what the chapter says it survives).
#[test]
fn the_description_survives_what_a_video_site_does() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files) = with_leader("f2-leader-site");
    for (name, height, rate) in
        [("p720-1500", 720, "1500k"), ("p720-900", 720, "900k"), ("p480-700", 480, "700k")]
    {
        let video = format!("{name}.mp4");
        let scale = format!("scale=-2:{height}");
        ffmpeg(
            &[
                "-i", "a.mp4", "-vf", &scale, "-c:v", "libx264", "-b:v", rate, "-pix_fmt",
                "yuv420p", &video,
            ],
            &s.0,
        );
        let read = description(&s.0, &video);
        println!(
            "{name}: description {}",
            if read.as_deref() == Some(FORMAT_CARD) { "read whole" } else { "NOT read" }
        );
        assert_eq!(read.as_deref(), Some(FORMAT_CARD), "{name}");
    }
    decoded_equals(&s.0, &["p720-1500.mp4"], "site-out", &files, &[]);
}

const DESCRIPTION_FRAMES: u64 = 250;

/// The number in "N video frames" of a program's output.
fn frames_said(text: &str) -> u64 {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find_map(|w| w[1].starts_with("video").then(|| w[0].parse::<u64>().ok()).flatten())
        .unwrap_or_else(|| panic!("no frame count in {text}"))
}

/// The leader must not cost a reader that jumps: `list` and `--only` read about as many video
/// frames of a video with the leader as of the same files without it (the description, read
/// through once, and no more), while the whole video has hundreds more.
#[test]
fn the_leader_costs_a_reader_that_jumps_no_more_than_its_description() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-leader-cost");
    album(&s.0);
    encode(&s.0, "with.mp4", &[]);
    encode(&s.0, "without.mp4", &["--no-leader"]);
    let mut seen = Vec::new();
    for video in ["with.mp4", "without.mp4"] {
        let whole =
            frames_said(&ok(&["decode", video, &format!("whole-{video}"), "-P", "pw.txt"], &s.0));
        let list = frames_said(&ok(&["list", video, "-P", "pw.txt"], &s.0));
        let only = frames_said(&ok(
            &[
                "decode",
                video,
                &format!("only-{video}"),
                "-P",
                "pw.txt",
                "--only",
                "album/sub/c.bin",
            ],
            &s.0,
        ));
        println!("{video}: whole {whole}, list {list}, --only {only}");
        seen.push((whole, list, only));
    }
    let ((whole_with, list_with, only_with), (whole_without, list_without, only_without)) =
        (seen[0], seen[1]);
    assert!(whole_with >= whole_without + 500, "the leader is not in the whole read");
    assert!(
        list_with <= list_without + DESCRIPTION_FRAMES,
        "list reads {list_with} against {list_without}"
    );
    assert!(
        only_with <= only_without + DESCRIPTION_FRAMES,
        "--only reads {only_with} against {only_without}"
    );
}

/// Every volume repeats the leader, so that any one of them can be understood alone, and a set
/// is read as before (the second volume is found without reading its cards).
#[test]
fn every_volume_has_its_own_leader() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-leader-volumes");
    let files = album(&s.0);
    encode(&s.0, "v.mp4", &["--volume-frames", "45"]);
    let mut volumes: Vec<String> = fs::read_dir(&s.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("v.0") && Path::new(n).extension().is_some_and(|e| e == "mp4"))
        .collect();
    volumes.sort();
    assert!(volumes.len() >= 2, "{volumes:?}");
    for video in &volumes {
        assert_eq!(description(&s.0, video).as_deref(), Some(FORMAT_CARD), "{video}");
    }
    let names: Vec<&str> = volumes.iter().map(String::as_str).collect();
    decoded_equals(&s.0, &names, "set-out", &files, &[]);
}
