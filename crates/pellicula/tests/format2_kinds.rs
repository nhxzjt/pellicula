//! Format 2: twelve kinds of files, read every way there is (whole, `--only`, a video with no
//! end, a hole in the middle, the first seconds lost, the table lost, the Python reader), and
//! a program that is killed while it writes. Needs `ffmpeg`; skipped without it unless
//! `PELLICULA_REQUIRE_FFMPEG` is set. The Python reader runs when `PELLICULA_REFERENCE_PYTHON`
//! names a Python with the packages of `reference/requirements.txt`.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{
    Scratch, cut_out, ffmpeg, have_ffmpeg, noise, ok, pellicula, read_all, reference_python,
};

/// The twelve kinds: sizes around one frame (3 341 bytes at profile 8) and one age chunk
/// (65 536), compressible and not, names in other scripts, deep and long names, an empty file,
/// one byte, an empty directory.
fn kinds() -> Vec<(String, Vec<u8>)> {
    let text = |n: usize| "the quick brown fox, again and again\n".repeat(n).into_bytes();
    vec![
        ("empty".into(), Vec::new()),
        ("one".into(), vec![0x5a]),
        ("frame.bin".into(), noise(3341, 21)),
        ("chunk-1.bin".into(), noise(65_535, 22)),
        ("chunk.bin".into(), noise(65_536, 23)),
        ("chunk+1.bin".into(), noise(65_537, 24)),
        ("text.txt".into(), text(4000)),
        ("noise.bin".into(), noise(100_000, 25)),
        ("日本語/ファイル.txt".into(), text(900)),
        (format!("{}deep.txt", "d/".repeat(16)), text(300)),
        (format!("long-{}.bin", "n".repeat(120)), noise(9000, 26)),
        ("zz-last.txt".into(), text(120)),
    ]
}

fn make(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let album = dir.join("album");
    let files = kinds();
    for (name, bytes) in &files {
        let path = name.split('/').fold(album.clone(), |p, part| p.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fs::create_dir_all(album.join("emptydir")).unwrap();
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
    files
}

/// The album encoded once for the file; every test gets a copy to cut up.
fn encode(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let shared = common::shared("kinds", |d| {
        make(d);
        let args = ["encode", "album", "a.mp4", "-P", "pw.txt", "--format", "2", "-s", "safe"];
        let shape = ["--depth", "7", "--group-data", "5", "--group-parity", "3", "--no-leader"];
        ok(&[&args[..], &shape[..]].concat(), d);
    });
    common::copy_dir(&shared, dir);
    kinds()
}

fn duration(dir: &Path, video: &str) -> f64 {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", video])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

struct Got {
    code: Option<i32>,
    err: String,
    written: Vec<(String, Vec<u8>)>,
}

fn decode(dir: &Path, video: &str, out: &str, extra: &[&str]) -> Got {
    let mut args = vec!["decode", video, out, "-P", "pw.txt"];
    args.extend(extra);
    let run = pellicula(&args, dir);
    let written = if dir.join(out).exists() {
        read_all(&dir.join(out))
            .into_iter()
            .map(|(p, b)| (p.strip_prefix("album/").unwrap_or(&p).to_owned(), b))
            .collect()
    } else {
        Vec::new()
    };
    Got { code: run.status.code(), err: String::from_utf8_lossy(&run.stderr).into_owned(), written }
}

/// Whatever happened to the video: what is written is exactly what was stored, what is not
/// written is named (unless the message says that names are lost too), and the last line and
/// the exit status never look like a complete result when it is not one.
fn judge(label: &str, got: &Got, files: &[(String, Vec<u8>)], asked: &[&str]) -> Vec<String> {
    let lower = got.err.to_lowercase();
    assert!(!lower.contains("malformed") && !lower.contains("panicked"), "{label}: {}", got.err);
    let mut names = Vec::new();
    for (path, bytes) in &got.written {
        let want = files.iter().find(|(p, _)| p == path);
        assert!(want.is_some_and(|w| &w.1 == bytes), "{label}: {path} is not what was stored");
        assert!(!path.split('/').any(|p| p.starts_with('.')), "{label}: {path} is left over");
        names.push(path.clone());
    }
    names.sort();
    let wanted: Vec<&String> = files
        .iter()
        .map(|(p, _)| p)
        .filter(|p| asked.is_empty() || asked.iter().any(|a| a == p))
        .collect();
    let reported: Vec<String> = got
        .err
        .lines()
        .filter_map(|l| l.strip_prefix("damaged, not written: album/"))
        .map(|l| l.split(" (").next().unwrap().to_owned())
        .collect();
    assert!(reported.iter().all(|n| !names.contains(n)), "{label}: a damaged file was written");
    assert!(matches!(got.code, Some(0 | 1)), "{label}: exit status {:?}: {}", got.code, got.err);
    match got.code {
        Some(0) => assert!(
            wanted.iter().all(|w| names.contains(w)),
            "{label}: exit 0 but files are missing: {names:?}"
        ),
        Some(1) => {
            let last = got.err.trim_end().lines().last().unwrap_or("");
            assert!(
                last.contains("not everything") || got.err.contains("the video has no end"),
                "{label}: the last line does not say that the result is partial: {last}"
            );
            let unnamed = lower.contains("cannot be named") || lower.contains("no end");
            for w in &wanted {
                assert!(
                    names.contains(w) || reported.contains(w) || unnamed,
                    "{label}: {w} is neither written nor named: {}",
                    got.err
                );
            }
        }
        _ => {}
    }
    names
}

/// The files read whole, alone and after every kind of damage. `all` asks for every file alone
/// after each damage; otherwise every fourth file stands for the rest.
fn every_way(all: bool) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(if all { "f2-kinds-all" } else { "f2-kinds" });
    let files = encode(&s.0);
    let total = duration(&s.0, "a.mp4");
    // whole, and every file alone
    let full = decode(&s.0, "a.mp4", "full", &[]);
    assert_eq!(full.code, Some(0), "{}", full.err);
    judge("full", &full, &files, &[]);
    assert_eq!(full.written.len(), files.len());
    assert!(s.0.join("full/album/emptydir").is_dir(), "the empty directory is not given back");
    for (i, (name, bytes)) in files.iter().enumerate() {
        if !all && i % 4 != 0 {
            continue;
        }
        let got = decode(&s.0, "a.mp4", &format!("one-{i}"), &["--only", &format!("album/{name}")]);
        assert_eq!(got.code, Some(0), "{name}: {}", got.err);
        assert!(got.written == vec![(name.clone(), bytes.clone())], "{name}: --only differs");
    }
    // damage of every kind: the same promises each time
    let t = |x: f64| format!("{x:.2}");
    let end = |a: f64, b: f64| (t(total - a), t(total - b));
    let (hole_from, hole_to) = (t(total * 0.4), t(total * 0.4 + 4.0));
    let (late_from, late_to) = end(9.0, 3.5); // the end of the data: the table is in it
    let windows = [
        ("start", ("0".to_owned(), "4.5".to_owned())),
        ("middle", (hole_from, hole_to)),
        ("table", (late_from, late_to)),
    ];
    let mut damaged_somewhere = 0;
    for (label, (from, to)) in &windows {
        let video = format!("{label}.mp4");
        cut_out(&s.0, from, to, &video);
        let got = decode(&s.0, &video, &format!("out-{label}"), &[]);
        let names = judge(label, &got, &files, &[]);
        damaged_somewhere += usize::from(got.code == Some(1));
        // --only: what it gives is what the full decode gives, and never a damaged file
        for (n, (name, _)) in files.iter().enumerate() {
            if !all && n % 4 != 0 {
                continue;
            }
            let one = decode(
                &s.0,
                &video,
                &format!("only-{label}-{n}"),
                &["--only", &format!("album/{name}")],
            );
            let ask = [name.as_str()];
            let given = judge(&format!("{label} --only {name}"), &one, &files, &ask);
            assert_eq!(
                given.contains(name),
                names.contains(name),
                "{label}: {name}: --only and the full decode disagree"
            );
        }
    }
    assert!(damaged_somewhere >= 2, "the windows did not hurt anything: nothing was tested");
    // the end of the video gone
    for share in [0.35, 0.7] {
        let video = format!("short-{share}.mp4");
        ffmpeg(&["-i", "a.mp4", "-c", "copy", "-t", &t(total * share), &video], &s.0);
        let got = decode(&s.0, &video, &format!("out-{video}"), &[]);
        assert_eq!(got.code, Some(1), "{}", got.err);
        judge(&video, &got, &files, &[]);
    }
    // the Python reader, written from the document alone, on the clean video
    if let Some(python) = reference_python() {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/decode2.py");
        let run = Command::new(python)
            .arg("-I")
            .arg(script)
            .args(["a.mp4", "py", "--passphrase-file", "pw.txt"])
            .current_dir(&s.0)
            .output()
            .unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let python_read: Vec<(String, Vec<u8>)> = read_all(&s.0.join("py"))
            .into_iter()
            .map(|(p, b)| (p.strip_prefix("album/").unwrap_or(&p).to_owned(), b))
            .collect();
        let mut want = files.clone();
        want.sort();
        assert!(python_read == want, "the Python reader gives other files than were stored");
        assert!(s.0.join("py/album/emptydir").is_dir());
    }
}

#[test]
fn twelve_kinds_of_files_read_every_way() {
    every_way(false);
}

/// Every file alone after every damage: slow, run before a release (`--include-ignored`).
#[test]
#[ignore = "slow: about three times the cases of the quick one; run before a release"]
fn twelve_kinds_of_files_read_every_way_each_alone() {
    every_way(true);
}

/// Kill `decode` while it writes, at five moments spread over its run: nothing is under its
/// real name unless it is whole, and the next run finds nothing in its way and leaves nothing
/// behind. Done on a clean video and on one with a hole (which takes the way through the
/// table, with a scratch folder).
fn killed_at(shares: &[f64], name: &str) {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(name);
    let files = encode(&s.0);
    let total = duration(&s.0, "a.mp4");
    cut_out(&s.0, &format!("{:.2}", total * 0.4), &format!("{:.2}", total * 0.4 + 4.0), "hole.mp4");
    for video in ["a.mp4", "hole.mp4"] {
        let started = std::time::Instant::now();
        let reference = decode(&s.0, video, &format!("reference-{video}"), &[]);
        let took = started.elapsed();
        let done = judge(video, &reference, &files, &[]);
        for (i, share) in shares.iter().enumerate() {
            let out = format!("killed-{i}");
            let mut child = Command::new(env!("CARGO_BIN_EXE_pellicula"))
                .args(["decode", video, &out, "-P", "pw.txt"])
                .current_dir(&s.0)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_secs_f64(took.as_secs_f64() * share));
            let _ = child.kill();
            let _ = child.wait();
            std::thread::sleep(Duration::from_millis(300)); // ffmpeg ends with its pipe
            // under the real name only what is whole
            if s.0.join(&out).exists() {
                for (path, bytes) in read_all(&s.0.join(&out)) {
                    let rel = path.strip_prefix("album/").unwrap_or(&path);
                    let want = files.iter().find(|(p, _)| p == rel);
                    assert!(
                        want.is_some_and(|w| w.1 == bytes) && !rel.contains("/."),
                        "{video} killed at {share}: {path} is under its name but is not whole"
                    );
                }
            }
            // the next run: nothing is in its way, nothing is left behind
            let _ = fs::remove_dir_all(s.0.join(&out)); // a killed run may have got as far as the folder
            let retry = decode(&s.0, video, &out, &[]);
            let names = judge(&format!("{video} after kill {i}"), &retry, &files, &[]);
            assert_eq!(names, done, "{video}: the run after a kill gives another result");
            let left: Vec<String> = fs::read_dir(&s.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| Path::new(n).extension().is_some_and(|e| e == "part" || e == "partial"))
                .collect();
            assert!(left.is_empty(), "{video}: left behind after the next run: {left:?}");
            let _ = fs::remove_dir_all(s.0.join(&out));
        }
    }
}

#[test]
fn a_decode_that_is_killed_leaves_nothing_that_is_not_whole() {
    killed_at(&[0.3, 0.7], "f2-killed");
}

/// Five moments spread over the run: slow, run before a release (`--include-ignored`).
#[test]
#[ignore = "slow: five kills on two videos; run before a release"]
fn a_decode_that_is_killed_at_five_moments_leaves_nothing_that_is_not_whole() {
    killed_at(&[0.1, 0.3, 0.5, 0.7, 0.9], "f2-killed-five");
}

/// Blank `from` to `to` seconds of `a.mp4` (black frames, the time stays) into `name`.
fn blank(dir: &Path, spans: &[(f64, f64)], name: &str) {
    let enable: Vec<String> =
        spans.iter().map(|(a, b)| format!("between(t,{a:.2},{b:.2})")).collect();
    ffmpeg(
        &[
            "-i",
            "a.mp4",
            "-vf",
            &format!("drawbox=x=0:y=0:w=iw:h=ih:color=black:t=fill:enable='{}'", enable.join("+")),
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

/// The last body frames of a video are blank but the header copy after them is whole, and the
/// start is lost beyond repair, so the files come from the table at the end (found by seeking).
/// A frame that cannot be seen at the end does not change which frames lie before it: the
/// frames that are there must be found, and the files that come back are the same as when only
/// the start is lost. (A seeker that took the last readable body frame of a short stretch at the
/// end for the last frame of the stream gave up on every frame after the first.)
#[test]
fn a_blank_end_before_the_header_copy_does_not_stop_the_seeking_reader() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-blank-tail");
    let files = encode(&s.0);
    let total = duration(&s.0, "a.mp4");
    // 45 body frames at the start (4.5 s at hold 3 and 30 fps) lose more than m in some groups;
    // the header copy is 9 frames (0.9 s); 1.1 s before it, 11 body frames, are blank: the last
    // stretch the reader looks at holds no body frame (and the table, repaired, is still there)
    let start = (0.0, 4.5);
    let tail = (total - 2.0, total - 0.91);
    blank(&s.0, &[start], "start.mp4");
    blank(&s.0, &[start, tail], "both.mp4");
    let only_start = decode(&s.0, "start.mp4", "out-start", &[]);
    let names_start = judge("start", &only_start, &files, &[]);
    let both = decode(&s.0, "both.mp4", "out-both", &[]);
    let names_both = judge("both", &both, &files, &[]);
    assert!(!names_start.is_empty(), "the start alone gave nothing: nothing was tested");
    assert_eq!(names_start, names_both, "a blank end changed what comes back: {}", both.err);
}

fn is_a_launcher(program: &Path) -> bool {
    cfg!(windows) && fs::metadata(program).unwrap().len() < 1024 * 1024
}

/// A copy of FFmpeg under a name whose `ffprobe` does not exist: the length and frame rate of a
/// video cannot be asked, so the program cannot jump about in it.
fn ffmpeg_without_ffprobe(dir: &Path) -> std::path::PathBuf {
    let exe = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .flat_map(|d| {
            let unpacked = fs::read_dir(d.join("../lib/ffmpeg/tools")).into_iter().flatten();
            let behind_a_launcher = unpacked.flatten().map(|e| e.path().join("bin/ffmpeg.exe"));
            [d.join("ffmpeg.exe"), d.join("ffmpeg")]
                .into_iter()
                .chain(behind_a_launcher)
                .collect::<Vec<_>>()
        })
        .find(|p| p.is_file() && !is_a_launcher(p))
        .unwrap();
    let copy = dir.join(if cfg!(windows) { "ffmpeg-nojump.exe" } else { "ffmpeg-nojump" });
    fs::copy(exe, &copy).unwrap();
    copy
}

/// Reading only part of the video cannot be done (no timing): a read from the start of a video
/// that is lost at its start cannot give the files either, but the table at the end can be read
/// once the whole video has been read once and kept. The files that come back are those that
/// come back when jumping works, with `decode` and with `--only`, and the message says what was
/// done.
#[test]
fn when_jumping_does_not_work_the_whole_video_is_read_once_and_the_table_still_gives_files() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-read-once");
    let files = encode(&s.0);
    blank(&s.0, &[(0.0, 4.5)], "start.mp4");
    let jumping = decode(&s.0, "start.mp4", "out-jump", &[]);
    let names = judge("jumping", &jumping, &files, &[]);
    assert!(!names.is_empty(), "nothing came back with jumping: nothing was tested");
    let slow = ffmpeg_without_ffprobe(&s.0);
    let slow = slow.to_str().unwrap();
    let got = decode(&s.0, "start.mp4", "out-slow", &["--ffmpeg", slow]);
    let slow_names = judge("read once", &got, &files, &[]);
    assert_eq!(names, slow_names, "{}", got.err);
    assert!(got.err.contains("reading all of it once"), "no word of the slow way: {}", got.err);
    let one = decode(
        &s.0,
        "start.mp4",
        "out-slow-one",
        &["--ffmpeg", slow, "--only", "album/zz-last.txt"],
    );
    let one_names = judge("read once --only", &one, &files, &["zz-last.txt"]);
    assert_eq!(one_names, vec!["zz-last.txt".to_owned()], "{}", one.err);
}
