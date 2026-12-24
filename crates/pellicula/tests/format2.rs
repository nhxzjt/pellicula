//! Format 2 through the whole program: encode, list, verify, decode, re-encode, cut.
//! Needs `ffmpeg`; skipped without it unless `PELLICULA_REQUIRE_FFMPEG` is set.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::{Scratch, cut_out, ffmpeg, have_ffmpeg, noise, ok, pellicula, read_all};
use std::sync::OnceLock;
use std::time::{Duration, UNIX_EPOCH};

fn make_album(dir: &Path) {
    let album = dir.join("album");
    fs::create_dir_all(album.join("deep/er")).unwrap();
    fs::write(album.join("a.bin"), noise(200_000, 1)).unwrap();
    fs::write(album.join("deep/text.txt"), "text, text, text\n".repeat(4000)).unwrap();
    fs::write(album.join("deep/er/empty"), b"").unwrap();
    fs::File::options()
        .write(true)
        .open(album.join("deep/text.txt"))
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_400_000_000))
        .unwrap();
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
}

fn same_tree(a: &Path, b: &Path) {
    for rel in ["a.bin", "deep/text.txt", "deep/er/empty"] {
        assert_eq!(fs::read(a.join(rel)).unwrap(), fs::read(b.join(rel)).unwrap(), "{rel}");
    }
}

// These tests are about the body of the video, and their cuts and counts are in seconds and
// frames from its start: they are written without the leader (the leader has its own tests).
const SETTINGS: [&str; 9] =
    ["--format", "2", "-s", "safe", "--group-data", "20", "--group-parity", "6", "--no-leader"];

fn encode(dir: &Path, extra: &[&str]) {
    let mut args = vec!["encode", "album", "a.mp4", "-P", "pw.txt"];
    args.extend(SETTINGS);
    args.extend(extra);
    ok(&args, dir);
}

#[test]
fn a_format_2_video_lists_verifies_and_decodes_with_times() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-roundtrip");
    make_album(&s.0);
    encode(&s.0, &["--depth", "7"]);
    let listed = ok(&["list", "a.mp4", "-P", "pw.txt"], &s.0);
    assert!(listed.contains("album/deep/text.txt") && listed.contains("3 files"), "{listed}");
    let verified = ok(&["verify", "a.mp4"], &s.0);
    assert!(verified.contains("ok") || verified.len() > 1, "{verified}");
    ok(&["decode", "a.mp4", "restored", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("restored/album"));
    let when = fs::metadata(s.0.join("restored/album/deep/text.txt")).unwrap().modified().unwrap();
    assert_eq!(when, UNIX_EPOCH + Duration::from_secs(1_400_000_000));
}

#[test]
fn no_times_stores_none_and_a_wrong_key_opens_nothing() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-notimes");
    make_album(&s.0);
    encode(&s.0, &["--no-times"]);
    ok(&["decode", "a.mp4", "restored", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("restored/album"));
    fs::write(s.0.join("wrong.txt"), "another passphrase\n").unwrap();
    let out = pellicula(&["decode", "a.mp4", "nothing", "-P", "wrong.txt"], &s.0);
    assert!(!out.status.success());
    assert!(!s.0.join("nothing").exists() && !s.0.join("nothing.partial").exists());
}

#[test]
fn survives_a_re_encode_and_a_cut_at_the_start() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-damage");
    make_album(&s.0);
    encode(&s.0, &["--depth", "7"]);
    // a re-encode at a bitrate the safe setting keeps
    ffmpeg(
        &["-i", "a.mp4", "-c:v", "libx264", "-b:v", "3M", "-pix_fmt", "yuv420p", "re.mp4"],
        &s.0,
    );
    ok(&["decode", "re.mp4", "from-re", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("from-re/album"));
    // the first second (10 frames of the video at hold 3) cut away
    ffmpeg(
        &[
            "-ss", "1", "-i", "a.mp4", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12",
            "-pix_fmt", "yuv420p", "cut.mp4",
        ],
        &s.0,
    );
    ok(&["decode", "cut.mp4", "from-cut", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("from-cut/album"));
}

// ---------------------------------------------------------------- reading part of a video

/// The number in "N video frames" of a program's output.
fn frames_said(text: &str) -> u64 {
    let found = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find_map(|w| w[1].starts_with("video").then(|| w[0].parse::<u64>().ok()).flatten());
    assert!(found.is_some(), "no frame count in {text}");
    found.unwrap()
}

const BIG: [&str; 3] = ["big1.bin", "big2.bin", "big3.bin"];

/// Files of the sizes that matter: none, one byte, one frame of the stream (3 341 bytes at
/// the setting used), exactly one age chunk (65 536), three that run across the borders of
/// superblocks (60 data frames of 3 341 bytes each), names in other scripts and a deep folder.
fn make_set(dir: &Path) -> Vec<String> {
    let album = dir.join("album");
    let mut made: Vec<(String, Vec<u8>)> = vec![
        ("empty".into(), Vec::new()),
        ("one".into(), vec![0x5a]),
        ("frame.bin".into(), noise(3341, 3)),
        ("chunk.bin".into(), noise(65_536, 4)),
        ("note.txt".into(), "small, small\n".repeat(150).into_bytes()),
        ("日本語/ファイル.txt".into(), "こんにちは、世界\n".repeat(300).into_bytes()),
        ("日本語/Привет мир.bin".into(), noise(5000, 5)),
        ("a/b/c/d/e/f/g/deep.txt".into(), "deep down\n".repeat(500).into_bytes()),
        ("a/b/side.bin".into(), noise(7000, 6)),
    ];
    for (i, name) in BIG.iter().enumerate() {
        made.push(((*name).into(), noise(150_000, 10 + i as u32)));
    }
    made.push(("zz-last.txt".into(), "the last file\n".repeat(60).into_bytes()));
    let mut names = Vec::new();
    for (name, bytes) in made {
        let path = name.split('/').fold(album.clone(), |p, part| p.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        names.push(name);
    }
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
    names
}

/// The album of `make_set` encoded once for all the tests of this file that read parts of a
/// video (every one of them then cuts or re-encodes its own copy), and the names in it.
static SET: OnceLock<Vec<String>> = OnceLock::new();

fn encode_set(dir: &Path) -> Vec<String> {
    let shared = common::shared("f2-set", |d| {
        let names = make_set(d);
        let args = ["encode", "album", "a.mp4", "-P", "pw.txt", "--format", "2", "-s", "safe"];
        let shape = ["--depth", "7", "--group-data", "5", "--group-parity", "3", "--no-leader"];
        ok(&[&args[..], &shape[..]].concat(), d);
        let _ = SET.set(names);
    });
    common::copy_dir(&shared, dir);
    SET.get().cloned().unwrap()
}

/// `--only` gives, for every file of the set and for every folder, exactly what the full
/// decode gives, from fewer frames; `list` agrees with the full decode on the names.
fn only_is_the_same_as_everything(dir: &Path, video: &str, names: &[String], all: bool) {
    let whole_out = format!("whole-{video}");
    let said = ok(&["decode", video, &whole_out, "-P", "pw.txt"], dir);
    let whole = frames_said(&said);
    let everything = read_all(&dir.join(&whole_out));
    let stored: Vec<_> =
        read_all(&dir.join("album")).into_iter().map(|(p, b)| (format!("album/{p}"), b)).collect();
    assert!(everything == stored, "{video}: the full decode differs from what was stored");
    let listed = ok(&["list", video, "-P", "pw.txt"], dir);
    for name in names {
        assert!(listed.contains(name.as_str()), "{video}: {name} missing from {listed}");
    }
    assert!(
        frames_said(&listed) * 10 <= whole * 4,
        "{video}: list read {} of {whole}",
        frames_said(&listed)
    );
    for (i, name) in names.iter().enumerate() {
        if !all && i % 3 != 0 {
            continue; // every third file stands for the rest; `all` asks for each
        }
        let out = format!("one-{video}-{i}");
        let said =
            ok(&["decode", video, &out, "-P", "pw.txt", "--only", &format!("album/{name}")], dir);
        let got = read_all(&dir.join(&out));
        let want: Vec<_> =
            everything.iter().filter(|(p, _)| *p == format!("album/{name}")).cloned().collect();
        assert_eq!(want.len(), 1, "{name}");
        assert!(got == want, "{video}: --only {name} gives other bytes than the full decode");
        let read = frames_said(&said);
        assert!(read < whole, "{video}: {name} took {read} frames, the whole video {whole}");
    }
    // by folder
    for folder in ["日本語", "a/b", "a"] {
        if !all && folder == "a" {
            continue;
        }
        let out = format!("dir-{video}-{}", folder.len());
        ok(&["decode", video, &out, "-P", "pw.txt", "--only", &format!("album/{folder}")], dir);
        let prefix = format!("album/{folder}/");
        let want: Vec<_> =
            everything.iter().filter(|(p, _)| p.starts_with(&prefix)).cloned().collect();
        assert!(want.len() >= 2, "{folder}");
        assert!(read_all(&dir.join(&out)) == want, "{video}: folder {folder}");
    }
    // two names at once, and a name that is not there
    let two = format!("two-{video}");
    ok(&["decode", video, &two, "-P", "pw.txt", "--only", "album/one", "album/big3.bin"], dir);
    assert_eq!(read_all(&dir.join(&two)).len(), 2);
    let bad = pellicula(&["decode", video, "nothing", "-P", "pw.txt", "--only", "album/zzz"], dir);
    assert!(!bad.status.success() && !dir.join("nothing").exists());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("is not in the video"));
}

#[test]
fn only_and_list_are_the_same_as_a_full_decode_on_a_clean_video() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-only-clean");
    let names = encode_set(&s.0);
    only_is_the_same_as_everything(&s.0, "a.mp4", &names, true);
}

fn only_is_the_same_with_a_piece_cut_out_of_the_middle_with(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(if all { "f2-only-hole-all" } else { "f2-only-hole" });
    let names = encode_set(&s.0);
    // 1.5 s = 45 video frames = 15 frames of the stream out of the middle: inside D * m = 18
    ffmpeg(
        &[
            "-i",
            "a.mp4",
            "-vf",
            "select='not(between(t,18,19.5))',setpts=N/FRAME_RATE/TB",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "12",
            "-pix_fmt",
            "yuv420p",
            "hole.mp4",
        ],
        &s.0,
    );
    only_is_the_same_as_everything(&s.0, "hole.mp4", &names, all);
}

#[test]
fn only_is_the_same_with_a_piece_cut_out_of_the_middle() {
    only_is_the_same_with_a_piece_cut_out_of_the_middle_with(false);
}

/// Every file and folder alone on the same damaged video: slow, run before a release.
#[test]
#[ignore = "slow: every file alone on a damaged video; run before a release"]
fn only_is_the_same_with_a_piece_cut_out_of_the_middle_for_every_file() {
    only_is_the_same_with_a_piece_cut_out_of_the_middle_with(true);
}

fn only_is_the_same_after_a_change_of_frame_rate_with(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(if all { "f2-only-fps-all" } else { "f2-only-fps" });
    let names = encode_set(&s.0);
    // 30 to 25 frames a second: every frame of the stream was shown 3 times, now 2 or 3
    ffmpeg(
        &[
            "-i", "a.mp4", "-vf", "fps=25", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12",
            "-pix_fmt", "yuv420p", "slow.mp4",
        ],
        &s.0,
    );
    only_is_the_same_as_everything(&s.0, "slow.mp4", &names, all);
}

#[test]
fn only_is_the_same_after_a_change_of_frame_rate() {
    only_is_the_same_after_a_change_of_frame_rate_with(false);
}

/// Every file and folder alone on the same damaged video: slow, run before a release.
#[test]
#[ignore = "slow: every file alone on a damaged video; run before a release"]
fn only_is_the_same_after_a_change_of_frame_rate_for_every_file() {
    only_is_the_same_after_a_change_of_frame_rate_with(true);
}

fn only_is_the_same_when_the_first_second_is_cut_with(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(if all { "f2-only-start-all" } else { "f2-only-start" });
    let names = encode_set(&s.0);
    ffmpeg(
        &[
            "-ss", "1", "-i", "a.mp4", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12",
            "-pix_fmt", "yuv420p", "cut.mp4",
        ],
        &s.0,
    );
    only_is_the_same_as_everything(&s.0, "cut.mp4", &names, all);
}

#[test]
fn only_is_the_same_when_the_first_second_is_cut() {
    only_is_the_same_when_the_first_second_is_cut_with(false);
}

/// Every file and folder alone on the same damaged video: slow, run before a release.
#[test]
#[ignore = "slow: every file alone on a damaged video; run before a release"]
fn only_is_the_same_when_the_first_second_is_cut_for_every_file() {
    only_is_the_same_when_the_first_second_is_cut_with(true);
}

/// A video that cannot be read ends in one clear sentence, soon, with no panic.
#[test]
fn a_video_that_cannot_be_read_ends_in_a_sentence_not_a_hang_or_a_panic() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-unreadable");
    make_album(&s.0);
    encode(&s.0, &["--depth", "7"]);
    fs::write(s.0.join("noise.mp4"), noise(300_000, 77)).unwrap();
    fs::write(s.0.join("empty.mp4"), b"").unwrap();
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=1920x1080:r=30:d=3",
            "-pix_fmt",
            "yuv420p",
            "black.mp4",
        ],
        &s.0,
    );
    let bytes = fs::read(s.0.join("a.mp4")).unwrap();
    fs::write(s.0.join("half.mp4"), &bytes[..bytes.len() / 2]).unwrap();
    fs::write(s.0.join("head.mp4"), &bytes[..4096]).unwrap();
    let started = std::time::Instant::now();
    for video in ["noise.mp4", "empty.mp4", "black.mp4", "half.mp4", "head.mp4", "missing.mp4"] {
        for args in [
            vec!["list", video, "-P", "pw.txt"],
            vec!["verify", video],
            vec!["decode", video, "out", "-P", "pw.txt"],
            vec!["decode", video, "out", "-P", "pw.txt", "--only", "album/a.bin"],
        ] {
            let out = pellicula(&args, &s.0);
            let said = String::from_utf8_lossy(&out.stderr).into_owned();
            assert_eq!(out.status.code(), Some(1), "{args:?}: {said}");
            assert!(
                !said.contains("panicked") && said.trim().lines().count() <= 4,
                "{args:?}: {said}"
            );
            assert!(said.contains("error: "), "{args:?}: {said}");
            // a video with its end gone gives the whole files it has (and says so), nothing else
            let salvage = video == "half.mp4" && args.len() == 5;
            assert!(salvage || !s.0.join("out").exists(), "{args:?} left a folder");
            if salvage {
                fs::remove_dir_all(s.0.join("out")).ok();
            }
        }
    }
    assert!(started.elapsed() < Duration::from_secs(300), "took {:?}", started.elapsed());
}

/// The whole files named in the message of a decode of a video with no end.
fn whole_files_said(said: &str) -> Vec<String> {
    let after = said.split("Whole files: ").nth(1).unwrap_or("none");
    let list = after.split(". ").next().unwrap_or("none");
    match list.split_once(" (") {
        Some((_, names)) => names.trim_end_matches(')').split(", ").map(str::to_owned).collect(),
        None => Vec::new(),
    }
}

/// A video whose end is gone gives every file that is whole, under its own name and exactly as
/// it was, and no other; the message names them, the file the data stops in, and where.
fn salvage_is_exact(dir: &Path, video: &str, names: &[String], label: &str) -> Vec<String> {
    let out = pellicula(&["decode", video, &format!("saved-{label}"), "-P", "pw.txt"], dir);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{label}: a video with no end is not a clean success: {said}"
    );
    assert!(
        said.contains("the video has no end") && said.contains("up to 0:00:"),
        "{label}: {said}"
    );
    let saved = read_all(&dir.join(format!("saved-{label}")));
    let originals = read_all(&dir.join("album"));
    let mut on_disk = Vec::new();
    for (path, bytes) in &saved {
        let rel = path.strip_prefix("album/").unwrap();
        assert!(!rel.split('/').any(|p| p.starts_with('.')), "{label}: {path} is left over");
        let same = originals.iter().find(|(p, _)| p == rel).map(|(_, b)| b == bytes);
        assert_eq!(same, Some(true), "{label}: {path} is not what was stored");
        on_disk.push(rel.to_owned());
    }
    on_disk.sort();
    let mut said_whole: Vec<String> =
        whole_files_said(&said).iter().map(|n| n.trim_start_matches("album/").to_owned()).collect();
    said_whole.sort();
    assert_eq!(
        on_disk, said_whole,
        "{label}: the files written and the files the message names differ"
    );
    if let Some(cut) = said.split("Cut short and not written: ").nth(1) {
        let name = cut.split(" (").next().unwrap().trim_start_matches("album/").to_owned();
        assert!(names.contains(&name), "{label}: {name} is not a file of the set");
        assert!(!on_disk.contains(&name), "{label}: {name} was cut and is written");
    }
    // list agrees
    let listed = pellicula(&["list", video, "-P", "pw.txt"], dir);
    assert_eq!(listed.status.code(), Some(1));
    let shown = String::from_utf8_lossy(&listed.stdout).into_owned();
    for name in &on_disk {
        assert!(shown.contains(&format!("album/{name}")), "{label}: list misses {name}");
    }
    assert_eq!(pellicula(&["verify", video], dir).status.code(), Some(1));
    on_disk
}

fn end_cut_off(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(if all { "f2-salvage-all" } else { "f2-salvage" });
    let names = encode_set(&s.0);
    let started = std::time::Instant::now();
    let mut before: Vec<String> = Vec::new();
    for t in ["2", "6", "10", "14", "18"] {
        if !all && t != "6" && t != "18" {
            continue; // two cuts (the second is used below) stand for the five; `all` takes each
        }
        ffmpeg(&["-i", "a.mp4", "-c", "copy", "-t", t, &format!("short-{t}.mp4")], &s.0);
        let now = salvage_is_exact(&s.0, &format!("short-{t}.mp4"), &names, t);
        assert!(before.iter().all(|f| now.contains(f)), "cut at {t} s lost {before:?} -> {now:?}");
        before = now;
    }
    assert!(before.len() >= 3 && before.len() < names.len(), "{before:?}");
    // the same after a change of frame rate (hold 3 keeps every frame)
    ffmpeg(
        &[
            "-i",
            "short-18.mp4",
            "-vf",
            "fps=25",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "12",
            "-pix_fmt",
            "yuv420p",
            "slow-18.mp4",
        ],
        &s.0,
    );
    let slow = salvage_is_exact(&s.0, "slow-18.mp4", &names, "slow");
    assert_eq!(slow, before, "a change of frame rate changed what a cut video gives");
    assert!(started.elapsed() < Duration::from_secs(600));
}

#[test]
fn a_video_with_its_end_cut_off_gives_every_whole_file_and_says_what_is_missing() {
    end_cut_off(false);
}

/// Five places for the cut: slow, run before a release (`--include-ignored`).
#[test]
#[ignore = "slow: five cuts in turn; run before a release"]
fn a_video_cut_off_at_each_of_five_places_gives_every_whole_file() {
    end_cut_off(true);
}

#[test]
fn the_map_names_where_frames_are_lost_and_which_files_they_hit() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-map");
    let names = encode_set(&s.0);
    let clean = ok(&["verify", "a.mp4", "--map"], &s.0);
    assert!(
        clean.contains("lost frames 0 of")
            && clean.contains("everything that is gone can be rebuilt"),
        "{clean}"
    );
    // 1.5 s out of the middle: 15 frames of the stream, inside D * m = 18, so all rebuilt
    cut_out(&s.0, "18", "19.5", "small-hole.mp4");
    let small = pellicula(&["verify", "small-hole.mp4", "--map", "-P", "pw.txt"], &s.0);
    let shown = String::from_utf8_lossy(&small.stdout).into_owned();
    assert!(
        shown.contains("rebuilt from the other frames") && !shown.contains("cannot be rebuilt"),
        "{shown}"
    );
    // 4.5 s out: 45 frames of the stream, more than the groups can give back
    cut_out(&s.0, "18", "22.5", "big-hole.mp4");
    let out = pellicula(&["verify", "big-hole.mp4", "--map"], &s.0);
    assert_eq!(out.status.code(), Some(1));
    let shown = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(shown.contains("data frames cannot be rebuilt"), "{shown}");
    let line = shown.lines().find(|l| l.contains(" frames  ") && l.contains("0:00:")).unwrap();
    let seconds: u32 = line.trim().split("0:00:").nth(1).unwrap()[..2].parse().unwrap();
    assert!((16..=20).contains(&seconds), "the hole is at 18 s, the map says {line}");
    assert!(!shown.contains("files hit"), "no key, no file names: {shown}");
    // with the key: the files whose bytes lie there
    let keyed = pellicula(&["verify", "big-hole.mp4", "--map", "-P", "pw.txt"], &s.0);
    let shown = String::from_utf8_lossy(&keyed.stdout).into_owned();
    let mut hit: Vec<String> = shown
        .split("files hit")
        .nth(1)
        .unwrap_or("")
        .lines()
        .filter(|l| l.trim().starts_with("album/"))
        .map(|l| l.trim().trim_start_matches("album/").to_owned())
        .collect();
    hit.sort();
    assert!(!hit.is_empty() && hit.len() < names.len(), "{shown}");
    // the full decode refuses and leaves nothing; `--only` gives, for every file, either
    // exactly the file or nothing: and what it refuses is what the map said
    let all = pellicula(&["decode", "big-hole.mp4", "all", "-P", "pw.txt"], &s.0);
    assert_eq!(all.status.code(), Some(1));
    let read = |said: &str| -> u64 {
        said.split("recovered from ")
            .nth(1)
            .and_then(|r| r.split(' ').next())
            .unwrap()
            .parse()
            .unwrap()
    };
    let once = read(&ok(&["decode", "a.mp4", "sound", "-P", "pw.txt"], &s.0));
    let again = read(&String::from_utf8_lossy(&all.stdout));
    assert!(
        again < once * 4,
        "{again} video frames read of a damaged video, {once} of a sound one"
    );
    // the whole files are given back; the damaged ones are not written
    let given: Vec<String> = read_all(&s.0.join("all"))
        .into_iter()
        .map(|(p, _)| p.trim_start_matches("album/").to_owned())
        .collect();
    assert!(given.len() + hit.len() == names.len() && hit.iter().all(|h| !given.contains(h)));
    let originals = read_all(&s.0.join("album"));
    let mut refused = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let out = format!("loss-{i}");
        let got = pellicula(
            &["decode", "big-hole.mp4", &out, "-P", "pw.txt", "--only", &format!("album/{name}")],
            &s.0,
        );
        if got.status.success() {
            let files = read_all(&s.0.join(&out));
            let want: Vec<_> = originals.iter().filter(|(p, _)| p == name).collect();
            assert!(files.len() == 1 && files[0].1 == want[0].1, "{name} came back different");
        } else {
            assert!(!s.0.join(&out).exists(), "{name} refused but something was left");
            refused.push(name.clone());
        }
    }
    refused.sort();
    assert_eq!(refused, hit, "the files `--only` refuses and the files the map names differ");
}

/// The most video frames between two key frames of `video`, from ffprobe.
fn longest_between_key_frames(dir: &Path, video: &str) -> (usize, usize) {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=flags"])
        .args(["-of", "csv=p=0", video])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let flags: Vec<&str> = text.lines().collect();
    let keys: Vec<usize> =
        flags.iter().enumerate().filter(|(_, f)| f.starts_with('K')).map(|(i, _)| i).collect();
    let longest = keys.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(flags.len());
    (longest.max(flags.len() - keys.last().unwrap()), flags.len())
}

#[test]
fn a_format_2_video_has_a_key_frame_often_enough_to_read_parts_of_it() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-keyframes");
    fs::create_dir_all(s.0.join("album")).unwrap();
    fs::write(s.0.join("album/noise.bin"), noise(1_800_000, 21)).unwrap();
    fs::write(s.0.join("pw.txt"), "format two passphrase\n").unwrap();
    for (setting, limit) in [("fast", 60), ("balanced", 60), ("safe", 120)] {
        let video = format!("{setting}.mp4");
        let mut args =
            vec!["encode", "album", &video, "-P", "pw.txt", "--format", "2", "-s", setting];
        if setting == "safe" {
            args.truncate(args.len() - 2);
            args.extend(["-s", "safe", "--group-data", "10", "--group-parity", "4"]);
        }
        ok(&args, &s.0);
        let (longest, frames) = longest_between_key_frames(&s.0, &video);
        assert!(frames > limit * 2, "{setting}: only {frames} frames, the test would show nothing");
        assert!(
            longest <= limit,
            "{setting}: {longest} frames without a key frame, at most {limit}"
        );
        assert!(ok(&["verify", &video], &s.0).contains("complete"), "{setting}");
    }
}

/// Cut a window out of the video, decode: every file the map does not name comes back byte for
/// byte, the ones it names are listed as damaged and not written, the last line and the exit
/// code say it is not everything.
fn hole_beyond_repair(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(if all { "f2-partial-all" } else { "f2-partial" });
    let names = encode_set(&s.0);
    let originals = read_all(&s.0.join("album"));
    let mut saw_damage = 0;
    for (n, (from, to)) in
        [("0", "4.5"), ("8", "12.5"), ("18", "22.5"), ("30", "34.5")].iter().enumerate()
    {
        if !all && n != 1 && n != 2 {
            continue; // two of the four places stand for them; `all` takes each
        }
        let video = format!("hole-{n}.mp4");
        cut_out(&s.0, from, to, &video);
        let map = pellicula(&["verify", &video, "--map", "-P", "pw.txt"], &s.0);
        let shown = String::from_utf8_lossy(&map.stdout).into_owned();
        let mut hit: Vec<String> = shown
            .split("files hit")
            .nth(1)
            .unwrap_or("")
            .lines()
            .filter(|l| l.trim().starts_with("album/"))
            .map(|l| l.trim().trim_start_matches("album/").to_owned())
            .collect();
        hit.sort();
        let out = format!("out-{n}");
        let got = pellicula(&["decode", &video, &out, "-P", "pw.txt"], &s.0);
        let err = String::from_utf8_lossy(&got.stderr).into_owned();
        let table_ok = !shown.contains("table cannot be read");
        if map.status.code() == Some(0) {
            assert_eq!(got.status.code(), Some(0), "{video}: {err}");
            continue;
        }
        assert_eq!(got.status.code(), Some(1), "{video}: {err}");
        assert!(
            err.trim_end().lines().last().unwrap().contains("not everything"),
            "{video}: the last line must say it: {err}"
        );
        let mut written: Vec<String> = if s.0.join(&out).exists() {
            read_all(&s.0.join(&out))
                .into_iter()
                .map(|(p, bytes)| {
                    let p = p.trim_start_matches("album/").to_owned();
                    let want = originals.iter().find(|(o, _)| *o == p).unwrap();
                    assert!(want.1 == bytes, "{video}: {p} is written but is not what was stored");
                    p
                })
                .collect()
        } else {
            Vec::new()
        };
        written.sort();
        if table_ok {
            assert!(!hit.is_empty(), "{video}: map names no file but decode lost some: {shown}");
            let mut damaged: Vec<String> = err
                .lines()
                .filter_map(|l| l.strip_prefix("damaged, not written: album/"))
                .map(|l| l.split(" (").next().unwrap().to_owned())
                .collect();
            damaged.sort();
            assert_eq!(damaged, hit, "{video}: damaged files and the map's files differ");
            let mut all: Vec<String> = written.iter().chain(&damaged).cloned().collect();
            all.sort();
            assert_eq!(
                all,
                {
                    let mut n = names.clone();
                    n.sort();
                    n
                },
                "{video}: a file is neither written nor named"
            );
            assert!(err.contains("lost at 0:"), "{video}: no time of the loss: {err}");
            saw_damage += 1;
        }
        assert!(written.iter().all(|w| !hit.contains(w)), "{video}: a damaged file was written");
        assert!(
            fs::read_dir(&s.0).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".part")),
            "{video}: scratch left behind"
        );
    }
    assert!(saw_damage >= 2, "only {saw_damage} windows hit files; the test shows nothing");
}

#[test]
fn a_hole_beyond_repair_gives_back_every_whole_file_and_names_the_rest() {
    hole_beyond_repair(false);
}

/// Four places for the hole: slow, run before a release (`--include-ignored`).
#[test]
#[ignore = "slow: four holes in turn; run before a release"]
fn a_hole_beyond_repair_in_each_of_four_places_gives_back_every_whole_file() {
    hole_beyond_repair(true);
}

/// A video whose container gives no length (no index to jump by) is readable: `--only` says
/// that it reads all of it once and gives exactly the file asked for.
#[test]
fn only_reads_the_whole_video_once_when_jumping_is_not_possible() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-only-fallback");
    make_album(&s.0);
    encode(&s.0, &["--depth", "7"]);
    // Matroska written to a pipe has no cues and no duration
    let piped = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i", "a.mp4", "-c", "copy"])
        .args(["-f", "matroska", "pipe:1"])
        .current_dir(&s.0)
        .output()
        .unwrap();
    assert!(piped.status.success());
    fs::write(s.0.join("pipe.mkv"), &piped.stdout).unwrap();
    // what an earlier run of this very read left when it was killed
    let stale = s.0.join(".one.999999999.0.part");
    fs::create_dir_all(stale.join("full")).unwrap();
    fs::write(stale.join(".pellicula-scratch"), "pellicula scratch folder of process 999999999\n")
        .unwrap();
    let got = pellicula(
        &["decode", "pipe.mkv", "one", "-P", "pw.txt", "--only", "album/deep/text.txt"],
        &s.0,
    );
    let err = String::from_utf8_lossy(&got.stderr).into_owned();
    assert!(got.status.success(), "{err}");
    assert!(err.contains("reading all of it once"), "it must say so: {err}");
    assert_eq!(
        fs::read(s.0.join("one/album/deep/text.txt")).unwrap(),
        fs::read(s.0.join("album/deep/text.txt")).unwrap()
    );
    assert!(!s.0.join("one/album/a.bin").exists(), "only what was asked for is written");
    assert!(!stale.exists(), "the leftover of a killed run was not cleared");
    assert!(
        fs::read_dir(&s.0).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")),
        "scratch left behind"
    );
    // a name that is not in the video is still refused, and so is a wrong key
    let bad = pellicula(&["decode", "pipe.mkv", "two", "-P", "pw.txt", "--only", "nope"], &s.0);
    assert!(!bad.status.success() && !s.0.join("two").exists());
    fs::write(s.0.join("wrong.txt"), "not the passphrase\n").unwrap();
    let key = pellicula(&["decode", "a.mp4", "three", "-P", "wrong.txt", "--only", "album"], &s.0);
    assert!(!key.status.success() && !s.0.join("three").exists());
}
