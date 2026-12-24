//! Format 2 in volumes (`--volume-frames`): the right order whatever the names, a volume that
//! is missing, given twice, from another encode, damaged; and what a person is told each time.
//! Needs `ffmpeg`; skipped without it unless `PELLICULA_REQUIRE_FFMPEG` is set.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

mod common;

use std::fs;
use std::path::Path;

use common::{
    Scratch, cut_out, ffmpeg, have_ffmpeg, noise, ok, pellicula, read_all, reference_python, shared,
};

const BIG: [&str; 4] = ["big1.bin", "big2.bin", "big3.bin", "big4.bin"];

fn files() -> Vec<(String, Vec<u8>)> {
    let mut made: Vec<(String, Vec<u8>)> = vec![
        ("empty".into(), Vec::new()),
        ("note.txt".into(), "small, small\n".repeat(150).into_bytes()),
        ("日本語/ファイル.txt".into(), "こんにちは、世界\n".repeat(300).into_bytes()),
        ("a/b/side.bin".into(), noise(7000, 6)),
    ];
    for (i, name) in BIG.iter().enumerate() {
        made.push(((*name).into(), noise(120_000, 10 + i as u32)));
    }
    made.push(("zz-last.txt".into(), "the last file\n".repeat(60).into_bytes()));
    made
}

fn write_album(dir: &Path, album: &str) -> Vec<(String, Vec<u8>)> {
    let files = files();
    for (name, bytes) in &files {
        let path = name.split('/').fold(dir.join(album), |p, part| p.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
    files
}

/// Encode `album` into volumes of 40 body frames (120 video frames at hold 3) named `name`.
fn encode(dir: &Path, album: &str, name: &str) -> Vec<String> {
    let args = ["encode", album, name, "-P", "pw.txt", "--format", "2", "-s", "safe"];
    let shape = ["--depth", "7", "--group-data", "4", "--group-parity", "2"];
    ok(&[&args[..], &shape[..], &["--volume-frames", "120", "--no-leader"]].concat(), dir);
    let stem = name.trim_end_matches(".mp4");
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| {
            n.starts_with(&format!("{stem}.0"))
                && Path::new(n).extension().is_some_and(|e| e == "mp4")
        })
        .collect();
    found.sort();
    found
}

struct Run {
    code: Option<i32>,
    err: String,
    out: String,
    written: Vec<(String, Vec<u8>)>,
}

fn decode(dir: &Path, videos: &[&str], target: &str, extra: &[&str]) -> Run {
    let mut args = vec!["decode"];
    args.extend(videos);
    args.extend([target, "-P", "pw.txt"]);
    args.extend(extra);
    let run = pellicula(&args, dir);
    let written = if dir.join(target).exists() {
        read_all(&dir.join(target))
            .into_iter()
            .map(|(p, b)| (p.split_once('/').map_or(p.clone(), |(_, r)| r.to_owned()), b))
            .collect()
    } else {
        Vec::new()
    };
    Run {
        code: run.status.code(),
        err: String::from_utf8_lossy(&run.stderr).into_owned(),
        out: String::from_utf8_lossy(&run.stdout).into_owned(),
        written,
    }
}

fn assert_all_back(run: &Run, files: &[(String, Vec<u8>)], label: &str) {
    assert_eq!(run.code, Some(0), "{label}: {}", run.err);
    let mut want = files.to_vec();
    want.sort();
    let mut got = run.written.clone();
    got.sort();
    assert!(got == want, "{label}: not the files that were stored");
}

/// What is written is exact; every other file is named; the last line and the exit status say
/// that the result is partial. Returns the names of the damaged files.
fn assert_partial(run: &Run, files: &[(String, Vec<u8>)], label: &str) -> Vec<String> {
    let (damaged, unnamed) = assert_partial_or_unnamed(run, files, label);
    assert!(unnamed.is_empty(), "{label}: neither written nor named: {unnamed:?}: {}", run.err);
    damaged
}

fn assert_partial_or_unnamed(
    run: &Run,
    files: &[(String, Vec<u8>)],
    label: &str,
) -> (Vec<String>, Vec<String>) {
    assert_eq!(run.code, Some(1), "{label}: {}", run.err);
    let last = run.err.trim_end().lines().last().unwrap_or("");
    assert!(last.contains("not everything came back"), "{label}: last line: {last}");
    for (path, bytes) in &run.written {
        let want = files.iter().find(|(p, _)| p == path);
        assert!(want.is_some_and(|w| &w.1 == bytes), "{label}: {path} is written but wrong");
    }
    let damaged: Vec<String> = run
        .err
        .lines()
        .filter_map(|l| l.strip_prefix("damaged, not written: album/"))
        .map(|l| l.split(" (").next().unwrap().to_owned())
        .collect();
    let mut unnamed = Vec::new();
    for (name, _) in files {
        let written = run.written.iter().any(|(p, _)| p == name);
        assert!(!(written && damaged.contains(name)), "{label}: {name} is both");
        if !written && !damaged.contains(name) {
            unnamed.push(name.clone());
        }
    }
    (damaged, unnamed)
}

fn stored_order(videos: &[&str], dir: &Path) -> Vec<String> {
    let listed = pellicula(&[&["list"][..], videos, &["-P", "pw.txt"][..]].concat(), dir);
    assert!(listed.status.success());
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|l| l.split_once("album/").map(|(_, name)| name.trim_end().to_owned()))
        .filter(|name| !name.is_empty() && !name.ends_with('/'))
        .collect()
}

fn assert_only_the_names_after_the_loss_are_gone(
    s: &Scratch,
    rest: &[&str],
    order: &[String],
    unnamed: &[String],
    run: &Run,
    label: &str,
) {
    assert!(run.err.contains("cannot be named"), "{label}: not said: {}", run.err);
    let first = order.iter().position(|n| unnamed.contains(n)).unwrap();
    assert!(order[first..].iter().all(|n| unnamed.contains(n)), "{label}: {unnamed:?}");
    let listed = pellicula(&[&["list"][..], rest, &["-P", "pw.txt"][..]].concat(), &s.0);
    let (shown, said) =
        (String::from_utf8_lossy(&listed.stdout), String::from_utf8_lossy(&listed.stderr));
    assert_eq!(listed.status.code(), Some(1), "{label}: {said}");
    assert!(said.contains("files after the last one listed cannot be named"), "{label}: {said}");
    for name in &order[..first] {
        assert!(shown.contains(name.as_str()), "{label}: list misses {name}: {shown}");
    }
}

type Files = Vec<(String, Vec<u8>)>;

/// The video names `stem.NNN.mp4` of a folder, in order.
fn volumes_of(dir: &Path, stem: &str) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| {
            n.starts_with(&format!("{stem}.0"))
                && Path::new(n).extension().is_some_and(|e| e == "mp4")
        })
        .collect();
    found.sort();
    found
}

/// The album encoded in volumes once for the file; each test gets a copy to cut up.
fn set(name: &str) -> (Scratch, Files, Vec<String>) {
    let shared = shared("volumes", |d| {
        write_album(d, "album");
        encode(d, "album", "a.mp4");
    });
    let s = Scratch::copy_of(name, &shared);
    let volumes = volumes_of(&s.0, "a");
    (s, files(), volumes)
}

#[test]
fn volumes_in_any_order_under_any_name_give_everything_back() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-order");
    assert!(vols.len() >= 4, "{vols:?}");
    assert!(!s.0.join("a.mp4").exists(), "a whole video is made beside the volumes");
    let v: Vec<&str> = vols.iter().map(String::as_str).collect();
    assert_all_back(&decode(&s.0, &v, "in-order", &[]), &files, "in order");
    // wrong order
    let mut reversed = v.clone();
    reversed.reverse();
    let run = decode(&s.0, &reversed, "reversed", &[]);
    assert_all_back(&run, &files, "reversed");
    assert!(run.err.contains("not given in order"), "{}", run.err);
    // renamed: the numbers inside decide, not the names
    for (i, name) in v.iter().enumerate() {
        fs::rename(s.0.join(name), s.0.join(format!("z{}.mp4", v.len() - i))).unwrap();
    }
    let renamed: Vec<String> = (1..=v.len()).map(|i| format!("z{i}.mp4")).collect();
    let r: Vec<&str> = renamed.iter().map(String::as_str).collect();
    assert_all_back(&decode(&s.0, &r, "renamed", &[]), &files, "renamed");
    // the Python reader takes the volumes as well, in any order
    if let Some(python) = reference_python() {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/decode2.py");
        let backwards: Vec<&str> = r.iter().rev().copied().collect();
        let run = std::process::Command::new(python)
            .arg("-I")
            .arg(script)
            .args(&backwards)
            .args(["py", "--passphrase-file", "pw.txt"])
            .current_dir(&s.0)
            .output()
            .unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let mut got: Vec<(String, Vec<u8>)> = read_all(&s.0.join("py"))
            .into_iter()
            .map(|(p, b)| (p.strip_prefix("album/").unwrap_or(&p).to_owned(), b))
            .collect();
        let mut want = files.clone();
        got.sort();
        want.sort();
        assert!(got == want, "the Python reader gives other files than were stored");
    }
    // list, verify and one file out, from volumes
    let listed = ok(&[&["list"][..], &r[..], &["-P", "pw.txt"][..]].concat(), &s.0);
    for (name, _) in &files {
        assert!(listed.contains(name.as_str()), "list misses {name}");
    }
    ok(&[&["verify"][..], &r[..]].concat(), &s.0);
    let one = decode(&s.0, &r, "one", &["--only", "album/big3.bin"]);
    assert_eq!(one.code, Some(0), "{}", one.err);
    assert!(one.written == vec![("big3.bin".to_owned(), files[6].1.clone())], "{}", one.err);
}

/// Every volume in turn is the one that is missing when `all` is set; otherwise the first and
/// one in the middle stand for the rest, and every third file is asked for alone.
fn one_volume_missing(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set(if all { "f2-vol-missing-all" } else { "f2-vol-missing" });
    let every: Vec<&str> = vols.iter().map(String::as_str).collect();
    let order = stored_order(&every, &s.0);
    assert_eq!(order.len(), files.len(), "{order:?}");
    for gone in 0..vols.len() - 1 {
        if !all && gone != 0 && gone != vols.len() / 2 {
            continue;
        }
        let rest: Vec<&str> =
            vols.iter().enumerate().filter(|&(i, _)| i != gone).map(|(_, n)| n.as_str()).collect();
        let label = format!("volume {} missing", gone + 1);
        let run = decode(&s.0, &rest, &format!("out-{gone}"), &[]);
        let (damaged, unnamed) = assert_partial_or_unnamed(&run, &files, &label);
        assert!(!damaged.is_empty(), "{label}: a volume of data was missing and no file is hit");
        assert!(!run.written.is_empty(), "{label}: nothing at all came back");
        if !unnamed.is_empty() {
            assert_eq!(gone + 2, vols.len(), "{label}: the table is not near this volume");
            assert_only_the_names_after_the_loss_are_gone(
                &s, &rest, &order, &unnamed, &run, &label,
            );
            continue;
        }
        let said = format!("note: volume {} is missing", gone + 1);
        assert!(run.err.contains(&said), "{label}: no sentence for it: {}", run.err);
        let where_ = format!("in volume {}, which is missing", gone + 1);
        for line in run.err.lines().filter(|l| l.starts_with("damaged, not written")) {
            assert!(line.contains(&where_), "{label}: {line}");
        }
        // the list still names every file, and says the volume is missing
        let listed = pellicula(&[&["list"][..], &rest[..], &["-P", "pw.txt"][..]].concat(), &s.0);
        let shown = String::from_utf8_lossy(&listed.stdout).into_owned();
        for (name, _) in &files {
            assert!(shown.contains(name.as_str()), "{label}: list misses {name}: {shown}");
        }
        // --only agrees with the full decode, file by file
        for (n, (name, _)) in files.iter().enumerate() {
            if !all && n % 3 != 0 {
                continue;
            }
            let one = decode(
                &s.0,
                &rest,
                &format!("one-{gone}-{n}"),
                &["--only", &format!("album/{name}")],
            );
            let whole = run.written.iter().any(|(p, _)| p == name);
            assert_eq!(one.code, Some(i32::from(!whole)), "{label}: {name}: {}", one.err);
        }
    }
}

#[test]
fn a_missing_volume_costs_only_the_files_in_it_and_the_list_names_all() {
    one_volume_missing(false);
}

/// Every volume in turn, every file alone: slow, run before a release (`--include-ignored`).
#[test]
#[ignore = "slow: every volume of the set in turn; run before a release"]
fn each_volume_missing_in_turn_costs_only_the_files_in_it() {
    one_volume_missing(true);
}

#[test]
fn the_last_volume_missing_is_a_video_without_an_end() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-last");
    let rest: Vec<&str> = vols[..vols.len() - 1].iter().map(String::as_str).collect();
    let run = decode(&s.0, &rest, "out", &[]);
    assert_eq!(run.code, Some(1), "{}", run.err);
    assert!(
        run.err.contains("the video has no end") && run.err.contains("of volume"),
        "{}",
        run.err
    );
    let after = format!("The set goes on after volume {}", vols.len() - 1);
    assert!(
        run.err.contains(&after) && run.err.contains("the next video is not here"),
        "it must say what to look for: {}",
        run.err
    );
    assert!(!run.written.is_empty(), "no whole file came back from the volumes that are there");
    for (path, bytes) in &run.written {
        assert!(files.iter().any(|(p, b)| p == path && b == bytes), "{path} is not whole");
    }
}

#[test]
fn a_volume_given_twice_is_read_once_and_said() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-twice");
    fs::copy(s.0.join(&vols[1]), s.0.join("copy-of-2.mp4")).unwrap();
    let mut v: Vec<&str> = vols.iter().map(String::as_str).collect();
    v.insert(2, "copy-of-2.mp4");
    let run = decode(&s.0, &v, "out", &[]);
    assert_all_back(&run, &files, "doubled");
    assert!(run.err.contains("volume 2 was given twice"), "{}", run.err);
}

#[test]
fn volumes_of_two_sets_are_refused_and_nothing_is_written() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-mixed");
    // the same files again: another encode, another set, the same names inside
    let other_set = shared("volumes-other", |d| {
        write_album(d, "album");
        encode(d, "album", "b.mp4");
    });
    for name in volumes_of(&other_set, "b") {
        fs::copy(other_set.join(&name), s.0.join(&name)).unwrap();
    }
    let other = volumes_of(&s.0, "b");
    assert_eq!(other.len(), vols.len());
    let mut mixed: Vec<&str> = vols.iter().map(String::as_str).collect();
    mixed[1] = &other[1];
    for (label, videos) in [
        ("one volume from the older encode", mixed),
        ("both sets", vols.iter().chain(&other).map(String::as_str).collect()),
    ] {
        let run = decode(&s.0, &videos, "out", &[]);
        assert_ne!(run.code, Some(0), "{label}");
        assert!(run.err.contains("not volumes of one set"), "{label}: {}", run.err);
        assert!(run.err.contains("a.00") && run.err.contains("b.00"), "{label}: {}", run.err);
        assert!(run.written.is_empty() && !s.0.join("out").exists(), "{label}: written");
        let list = pellicula(&[&["list"][..], &videos[..], &["-P", "pw.txt"][..]].concat(), &s.0);
        assert!(!list.status.success(), "{label}: list accepts it");
    }
    // each set alone is fine
    let a: Vec<&str> = vols.iter().map(String::as_str).collect();
    let b: Vec<&str> = other.iter().map(String::as_str).collect();
    assert_all_back(&decode(&s.0, &a, "only-a", &[]), &files, "a");
    assert_all_back(&decode(&s.0, &b, "only-b", &[]), &files, "b");
}

#[test]
fn a_damaged_volume_costs_what_its_frames_cost() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-damaged");
    // a re-encode of one volume at a quality the safe setting keeps: nothing is lost
    ffmpeg(
        &["-i", &vols[1], "-c:v", "libx264", "-b:v", "3M", "-pix_fmt", "yuv420p", "re.mp4"],
        &s.0,
    );
    let mut v: Vec<&str> = vols.iter().map(String::as_str).collect();
    v[1] = "re.mp4";
    assert_all_back(&decode(&s.0, &v, "re-out", &[]), &files, "re-encoded volume");
    // a piece cut out of the middle of one volume, past what the protection rebuilds
    fs::copy(s.0.join(&vols[1]), s.0.join("a.mp4")).unwrap();
    cut_out(&s.0, "2", "8", "hole.mp4");
    v[1] = "hole.mp4";
    let run = decode(&s.0, &v, "hole-out", &[]);
    let damaged = assert_partial(&run, &files, "a hole in volume 2");
    assert_ne!(damaged.len(), 0);
    assert!(run.err.contains("of volume 2"), "{}", run.err);
}

#[test]
fn a_video_that_is_not_a_volume_is_set_aside_and_a_lone_volume_says_what_it_is() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-stray");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=30",
            "-t",
            "2",
            "-pix_fmt",
            "yuv420p",
            "stray.mp4",
        ],
        &s.0,
    );
    let mut v: Vec<&str> = vols.iter().map(String::as_str).collect();
    v.push("stray.mp4");
    let run = decode(&s.0, &v, "out", &[]);
    assert_all_back(&run, &files, "with a stray video");
    assert!(run.err.contains("stray.mp4 holds no readable frame"), "{}", run.err);
    // volume 2 alone: no start and no end
    let lone = decode(&s.0, &[vols[1].as_str()], "lone", &[]);
    assert_ne!(lone.code, Some(0), "{}", lone.err);
    assert!(lone.written.is_empty() && !s.0.join("lone").exists());
    assert!(!lone.err.contains("panicked"), "{}", lone.err);
    let _ = lone.out;
}

/// Two copies of one volume that are each damaged, at different places: the frames one has lost
/// the other still holds, and everything comes back (and with only one of them it does not).
#[test]
fn two_damaged_copies_of_a_volume_make_one_good() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-two-bad");
    fs::copy(s.0.join(&vols[1]), s.0.join("a.mp4")).unwrap();
    cut_out(&s.0, "0.5", "3", "bad-early.mp4");
    cut_out(&s.0, "7", "9.5", "bad-late.mp4");
    let mut v: Vec<&str> = vols.iter().map(String::as_str).collect();
    v[1] = "bad-early.mp4";
    let alone = decode(&s.0, &v, "alone-out", &[]);
    assert_partial(&alone, &files, "one bad copy");
    v.insert(2, "bad-late.mp4");
    let both = decode(&s.0, &v, "both-out", &[]);
    assert_all_back(&both, &files, "two bad copies");
    assert!(both.err.contains("volume 2 was given twice"), "{}", both.err);
    // and in the other order
    let mut w = vec![vols[0].as_str(), "bad-late.mp4", "bad-early.mp4"];
    w.extend(vols[2..].iter().map(String::as_str));
    assert_all_back(&decode(&s.0, &w, "swap-out", &[]), &files, "two bad copies, swapped");
}

/// A video site re-encodes every volume at its own bit rate and at 25 frames per second instead
/// of 30; the set is read as a set, from the files as downloaded.
#[test]
fn a_whole_set_re_encoded_by_a_video_site_is_read_as_a_set() {
    if !have_ffmpeg() {
        return;
    }
    let (s, files, vols) = set("f2-vol-site");
    let mut site: Vec<String> = Vec::new();
    for (i, v) in vols.iter().enumerate() {
        let name = format!("site.{:03}.mp4", i + 1);
        ffmpeg(
            &["-i", v, "-r", "25", "-c:v", "libx264", "-b:v", "3M", "-pix_fmt", "yuv420p", &name],
            &s.0,
        );
        site.push(name);
    }
    let v: Vec<&str> = site.iter().map(String::as_str).collect();
    assert_all_back(&decode(&s.0, &v, "site-out", &[]), &files, "set at 25 fps");
    // and a listing of the set, which jumps by the table
    let mut args = vec!["list"];
    args.extend(&v);
    args.extend(["-P", "pw.txt"]);
    let listed = pellicula(&args, &s.0);
    let shown = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listed.status.success() && shown.contains("zz-last.txt"), "{shown}");
}
