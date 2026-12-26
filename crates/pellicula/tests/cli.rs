//! The program end to end, through real `FFmpeg` encodes.
//!
//! These tests need `ffmpeg` on the path. Without it they are skipped, unless
//! `PELLICULA_REQUIRE_FFMPEG` is set, which CI does so that a missing tool
//! cannot hide a failure.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use pellicula_codec::{EncodeParams, FRAME_LEN, Layout, StreamDecoder, StreamEncoder};

fn have_ffmpeg() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    found
}

fn pellicula(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pellicula")).args(args).current_dir(dir).output().unwrap()
}

fn ok(args: &[&str], dir: &Path) -> String {
    let out = pellicula(args, dir);
    assert!(out.status.success(), "{args:?}: {}", stderr(&out));
    String::from_utf8(out.stdout).unwrap()
}

/// Run a command that must fail; return what it said.
fn fails(args: &[&str], dir: &Path) -> String {
    let out = pellicula(args, dir);
    assert!(!out.status.success(), "{args:?} was accepted");
    stderr(&out)
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn ffmpeg(args: &[&str], dir: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg {args:?}");
}

/// A fresh directory per test, removed when the guard is dropped.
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

fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_u32;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

const SMALL_GROUPS: [&str; 4] = ["--group-data", "20", "--group-parity", "6"];
const FAST: [&str; 8] = ["--cell", "8", "--hold", "1", "--group-data", "20", "--group-parity", "6"];

/// Create `name` as a key file in `dir` and return its public key.
fn keygen(dir: &Path, name: &str) -> String {
    ok(&["keygen", name], dir).trim().strip_prefix("public key: ").unwrap().to_owned()
}

/// Nothing called `name` or `name.partial` may be left behind.
fn assert_absent(dir: &Path, name: &str) {
    assert!(!dir.join(name).exists(), "{name} was created");
    assert!(!dir.join(format!("{name}.partial")).exists(), "{name}.partial was left behind");
}

/// Draw `bytes` as a video without going through the program, so that tests
/// can store streams the program itself would never write.
fn video_of(bytes: &[u8], dir: &Path, name: &str) {
    let params = EncodeParams {
        layout: Layout::from_profile(8).unwrap(),
        group_data: 20,
        group_parity: 6,
        stream_id: [7; 8],
    };
    let mut encoder = StreamEncoder::new(bytes, params).unwrap();
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "gray"])
        .args(["-video_size", "1920x1080", "-framerate", "30", "-i", "pipe:0"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv420p", name])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    while let Some(frame) = encoder.next_frame().unwrap() {
        stdin.write_all(&frame).unwrap();
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// An archive holding one file, written by hand.
fn archive_of(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = b"PLAR\x01\x02".to_vec();
    out.extend((name.len() as u16).to_be_bytes());
    out.extend(name.as_bytes());
    out.extend((data.len() as u64).to_be_bytes());
    out.extend(data);
    out.push(0);
    out
}

fn compress(plain: &[u8]) -> Vec<u8> {
    let mut encoder = lz4_flex::frame::FrameEncoder::new(Vec::new());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// Encrypt with the age library itself, not with the program.
fn seal(plain: &[u8], public: &str) -> Vec<u8> {
    let recipient: pellicula::keys::Recipient = public.parse().unwrap();
    let recipients: [&dyn age::Recipient; 1] = [&recipient];
    let encryptor = age::Encryptor::with_recipients(recipients.into_iter()).unwrap();
    let mut sealed = Vec::new();
    let mut writer = encryptor.wrap_output(&mut sealed).unwrap();
    writer.write_all(plain).unwrap();
    writer.finish().unwrap();
    sealed
}

#[test]
fn a_directory_survives_a_low_bitrate_transcode_and_a_720p_round_trip() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("transcode");
    let dir = &scratch.0;
    let data = noise(120_000);
    fs::create_dir_all(dir.join("album/2026")).unwrap();
    fs::write(dir.join("album/2026/photo.raw"), &data).unwrap();
    fs::write(dir.join("album/notes.txt"), "line\n".repeat(2000)).unwrap();
    let public = keygen(dir, "key.txt");

    let said = ok(
        &[&["encode", "album", "a.mp4", "-r", &public, "--preset", "safe"][..], &SMALL_GROUPS]
            .concat(),
        dir,
    );
    assert!(said.starts_with("2 files, 130000 bytes"), "{said}");

    let check = |video: &str, out: &str| {
        ok(&["decode", video, out, "-i", "key.txt"], dir);
        assert_eq!(fs::read(dir.join(out).join("album/2026/photo.raw")).unwrap(), data);
        assert_eq!(fs::read(dir.join(out).join("album/notes.txt")).unwrap().len(), 10_000);
    };
    check("a.mp4", "direct");

    // What a host does: a much lower bitrate...
    ffmpeg(
        &[
            "-i", "a.mp4", "-c:v", "libx264", "-b:v", "2000k", "-maxrate", "3000k", "-bufsize",
            "4000k", "low.mp4",
        ],
        dir,
    );
    let size = |name: &str| fs::metadata(dir.join(name)).unwrap().len();
    assert!(size("low.mp4") < size("a.mp4"));
    assert!(ok(&["verify", "low.mp4"], dir).ends_with("ok\n"));
    check("low.mp4", "low");

    // ...and a smaller picture in another container.
    ffmpeg(
        &["-i", "a.mp4", "-vf", "scale=-2:720", "-c:v", "libx264", "-b:v", "3000k", "small.mkv"],
        dir,
    );
    check("small.mkv", "small");
}

/// A host may hand back any of these. Each is read through the whole decode
/// with the sandbox on (the program confines FFmpeg wherever it can).
#[test]
fn a_video_re_encoded_as_h264_hevc_vp9_or_av1_decodes() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("codecs");
    let dir = &scratch.0;
    let data = noise(40_000);
    fs::write(dir.join("data.raw"), &data).unwrap();
    let public = keygen(dir, "key.txt");
    ok(
        &[&["encode", "data.raw", "a.mp4", "-r", &public, "--preset", "safe"][..], &SMALL_GROUPS]
            .concat(),
        dir,
    );
    let encoders = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).output().unwrap();
    let encoders = String::from_utf8_lossy(&encoders.stdout).into_owned();
    let require = std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_some();
    let cases: [(&str, &[&str], &str); 4] = [
        ("libx264", &["-crf", "12"], "h264.mp4"),
        ("libx265", &["-crf", "12", "-tag:v", "hvc1"], "hevc.mp4"),
        ("libvpx-vp9", &["-crf", "12", "-b:v", "0"], "vp9.webm"),
        // The FFmpeg that the Windows installer brings knows AV1 only through libaom.
        if encoders.contains("libsvtav1") {
            ("libsvtav1", &["-crf", "12", "-preset", "8"], "av1.mp4")
        } else {
            ("libaom-av1", &["-crf", "12", "-b:v", "0", "-cpu-used", "8"], "av1.mp4")
        },
    ];
    for (encoder, args, name) in cases {
        if !encoders.contains(encoder) {
            assert!(!require, "{encoder} is required but FFmpeg has none");
            continue;
        }
        ffmpeg(&[&["-i", "a.mp4", "-c:v", encoder][..], args, &[name]].concat(), dir);
        let out = format!("out-{name}");
        ok(&["decode", name, &out, "-i", "key.txt"], dir);
        assert_eq!(fs::read(dir.join(&out).join("data.raw")).unwrap(), data, "{name}");
    }
}

#[test]
fn a_video_split_into_volumes_lists_and_decodes_only_when_complete() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("volumes");
    let dir = &scratch.0;
    let data = noise(120_000);
    fs::create_dir_all(dir.join("album/2026")).unwrap();
    fs::write(dir.join("album/2026/photo.raw"), &data).unwrap();
    fs::write(
        dir.join("album/notes.txt"),
        "line
"
        .repeat(2000),
    )
    .unwrap();
    let public = keygen(dir, "key.txt");

    let said = ok(
        &[&["encode", "album", "v.mp4", "-r", &public, "--volume-frames", "20"][..], &FAST]
            .concat(),
        dir,
    );
    assert!(said.contains(" in 3 files"), "{said}");
    assert_absent(dir, "v.mp4");
    let all = ["v.001.mp4", "v.002.mp4", "v.003.mp4"];
    assert_absent(dir, "v.004.mp4");

    assert!(ok(&[&["verify"][..], &all].concat(), dir).ends_with(
        "ok
"
    ));
    let listed = ok(&[&["list"][..], &all, &["-i", "key.txt"]].concat(), dir);
    for line in ["-  album/", "120000  album/2026/photo.raw", "10000  album/notes.txt"] {
        assert!(listed.contains(line), "{listed}");
    }
    assert!(
        listed.ends_with(
            "2 files, 130000 bytes
"
        ),
        "{listed}"
    );

    ok(&[&["decode"][..], &all, &["out", "-i", "key.txt"]].concat(), dir);
    assert_eq!(fs::read(dir.join("out/album/2026/photo.raw")).unwrap(), data);

    // A missing or misplaced volume is an error, never a partial result.
    for broken in [&["v.001.mp4", "v.003.mp4"][..], &["v.002.mp4", "v.001.mp4", "v.003.mp4"]] {
        fails(&[&["decode"][..], broken, &["bad", "-i", "key.txt"]].concat(), dir);
        assert_absent(dir, "bad");
        fails(&[&["verify"][..], broken].concat(), dir);
    }
    // Existing volumes are kept unless replacing them is asked for.
    let again =
        [&["encode", "album", "v.mp4", "-r", &public, "--volume-frames", "20"][..], &FAST].concat();
    assert!(fails(&again, dir).contains("v.001.mp4 exists"));
    ok(&[&again[..], &["--force"]].concat(), dir);
}

#[test]
fn calibration_recommends_the_fastest_setting_that_survives() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("calibrate");
    let dir = &scratch.0;
    let made = ok(&["calibrate", "make", "probe.mp4", "--seconds", "2"], dir);
    assert!(made.starts_with("10 s probe at 30 frames per second"), "{made}");
    assert!(fails(&["calibrate", "make", "probe.mp4"], dir).contains("already exists"));

    // Untouched, everything survives and the fastest setting wins.
    let clean = ok(&["calibrate", "read", "probe.mp4"], dir);
    assert_eq!(clean.matches(" ok (worst group missing 0 of 32)").count(), 5, "{clean}");
    assert!(clean.contains("use: pellicula encode ... --preset fast --fps 30"), "{clean}");

    // Starved of bitrate, the dense settings die and a slower one is advised.
    ffmpeg(
        &[
            "-i",
            "probe.mp4",
            "-c:v",
            "libx264",
            "-b:v",
            "1500k",
            "-maxrate",
            "2000k",
            "-bufsize",
            "3000k",
            "starved.mp4",
        ],
        dir,
    );
    let starved = ok(&["calibrate", "read", "starved.mp4"], dir);
    let fast = starved.lines().find(|line| line.starts_with("--preset fast")).unwrap();
    assert!(fast.contains("FAILS") || fast.contains("too close"), "{starved}");
    assert!(!starved.contains("use: pellicula encode ... --preset fast"), "{starved}");

    // An ordinary video is not a probe.
    fs::write(
        dir.join("pw.txt"),
        "a passphrase
",
    )
    .unwrap();
    fs::write(dir.join("in.bin"), noise(5000)).unwrap();
    ok(&["encode", "in.bin", "data.mp4", "--passphrase-file", "pw.txt"], dir);
    assert!(fails(&["calibrate", "read", "data.mp4"], dir).contains("no probe found"));
}

/// The confinement `FFmpeg` runs under, tried on harmless programs.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_confined_program_reaches_only_the_file_it_was_granted() {
    let scratch = Scratch::new("sandbox");
    let dir = &scratch.0;
    fs::write(
        dir.join("granted.txt"),
        "granted
",
    )
    .unwrap();
    fs::write(
        dir.join("secret.txt"),
        "secret
",
    )
    .unwrap();
    let run = |grant: &[&str], command: &[&str]| {
        pellicula(&[&["sandbox-exec", "--require"][..], grant, &["--"], command].concat(), dir)
    };

    // Reading: the granted file, and nothing else in the same directory.
    let read = run(&["--read", "granted.txt"], &["cat", "granted.txt"]);
    assert!(read.status.success(), "{}", stderr(&read));
    assert_eq!(
        String::from_utf8_lossy(&read.stdout),
        "granted
"
    );
    let denied = run(&["--read", "granted.txt"], &["cat", "secret.txt"]);
    assert!(!denied.status.success());
    assert!(!String::from_utf8_lossy(&denied.stdout).contains("secret"));

    // Writing: only the granted file; no new files, no changes elsewhere.
    let write = run(&["--write", "granted.txt"], &["sh", "-c", "echo changed > granted.txt"]);
    assert!(write.status.success(), "{}", stderr(&write));
    assert_eq!(
        fs::read_to_string(dir.join("granted.txt")).unwrap(),
        "changed
"
    );
    for script in ["echo x > secret.txt", "echo x > new.txt", "rm secret.txt"] {
        assert!(!run(&["--write", "granted.txt"], &["sh", "-c", script]).status.success());
    }
    assert_eq!(
        fs::read_to_string(dir.join("secret.txt")).unwrap(),
        "secret
"
    );
    assert_absent(dir, "new.txt");
}

/// Where no sandbox exists, asking for one is an error, not a silent pass.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
#[test]
fn requiring_a_sandbox_fails_where_there_is_none() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("sandbox");
    let dir = &scratch.0;
    fs::write(
        dir.join("pw.txt"),
        "a passphrase
",
    )
    .unwrap();
    fs::write(dir.join("in.bin"), noise(5000)).unwrap();
    let said = fails(
        &["encode", "in.bin", "a.mp4", "--passphrase-file", "pw.txt", "--sandbox", "require"],
        dir,
    );
    assert!(said.contains("no way to confine"), "{said}");
    assert_absent(dir, "a.mp4");
    ok(&["encode", "in.bin", "a.mp4", "--passphrase-file", "pw.txt", "--sandbox", "off"], dir);
}

#[test]
fn failures_leave_no_output_and_existing_files_are_kept() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("failures");
    let dir = &scratch.0;
    fs::write(dir.join("in.bin"), noise(60_000)).unwrap();
    let public = keygen(dir, "key.txt");
    let encode = [&["encode", "in.bin", "a.mp4", "-r", &public][..], &FAST].concat();
    ok(&encode, dir);

    // Refuses to overwrite a video without --force, and says so.
    assert!(fails(&encode, dir).contains("--force"));
    ok(&[&encode[..], &["--force"]].concat(), dir);

    // Never extracts into something that exists.
    fs::create_dir(dir.join("taken")).unwrap();
    assert!(fails(&["decode", "a.mp4", "taken", "-i", "key.txt"], dir).contains("already exists"));
    assert!(fs::read_dir(dir.join("taken")).unwrap().next().is_none());

    // The size limit is enforced.
    assert!(
        fails(&["decode", "a.mp4", "big", "-i", "key.txt", "--max-size", "0"], dir)
            .contains("size limit")
    );
    assert_absent(dir, "big");

    // A video cut short, here inside its only group.
    ffmpeg(&["-i", "a.mp4", "-frames:v", "10", "-c:v", "libx264", "-crf", "12", "cut.mp4"], dir);
    assert!(fails(&["decode", "cut.mp4", "cut", "-i", "key.txt"], dir).contains("is lost"));
    assert_absent(dir, "cut");
    assert!(fails(&["verify", "cut.mp4"], dir).contains("is lost"));

    // A video with no data in it.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=1280x720:d=1", "-c:v", "libx264", "plain.mp4"], dir);
    assert!(
        fails(&["decode", "plain.mp4", "plain", "-i", "key.txt"], dir)
            .contains("no pellicula data")
    );
    assert_absent(dir, "plain");

    // Something that is not a video at all, and an input that does not exist.
    fails(&["decode", "in.bin", "junk", "-i", "key.txt"], dir);
    assert_absent(dir, "junk");
    fails(&[&["encode", "missing", "m.mp4", "-r", &public][..], &FAST].concat(), dir);
    assert_absent(dir, "m.mp4");

    // Downloading only ever takes a plain https address.
    for bad in ["http://example.com/v", "--exec=calc", "file:///etc/passwd"] {
        assert!(fails(&["fetch", "--", bad, "got.mp4"], dir).contains("https://"));
        assert_absent(dir, "got.mp4");
    }

    // Invalid options are rejected before any work.
    for bad in [
        &["--cell", "5"][..],
        &["--group-data", "0"],
        &["--group-data", "250", "--group-parity", "10"],
    ] {
        fails(&[&["encode", "in.bin", "x.mp4", "-r", &public][..], bad].concat(), dir);
        assert_absent(dir, "x.mp4");
    }
}

#[cfg(unix)]
#[test]
fn stopping_a_job_leaves_nothing_half_made() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("stop");
    fs::write(s.0.join("in.bin"), noise(8_000_000)).unwrap();
    fs::write(s.0.join("pw.txt"), "stop here\n").unwrap();
    let mut job = Command::new(env!("CARGO_BIN_EXE_pellicula"))
        .args(["encode", "in.bin", "v.mp4", "-P", "pw.txt"])
        .current_dir(&s.0)
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if s.0.join("v.mp4.partial").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(s.0.join("v.mp4.partial").exists(), "the job never began");
    let told = Command::new("kill").args(["-INT", &job.id().to_string()]).status().unwrap();
    assert!(told.success());
    assert_eq!(job.wait().unwrap().code(), Some(130));
    let mut left: Vec<_> = fs::read_dir(&s.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["in.bin", "pw.txt"]);
}

#[test]
fn only_the_right_key_or_passphrase_opens_a_video() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("keys");
    let dir = &scratch.0;
    let data = noise(40_000);
    fs::write(dir.join("in.bin"), &data).unwrap();
    let ours = keygen(dir, "ours.txt");
    let friend = keygen(dir, "friend.txt");
    keygen(dir, "stranger.txt");

    // A key file is never replaced, and is private where that can be set.
    assert!(fails(&["keygen", "ours.txt"], dir).contains("never overwritten"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.join("ours.txt")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // With no key given a passphrase is asked for; with no terminal to ask
    // on, that is an error rather than an unprotected video.
    assert!(fails(&["encode", "in.bin", "open.mp4"], dir).contains("--passphrase-file"));
    assert_absent(dir, "open.mp4");

    // One key on the command line, one from the file `keygen` wrote; default settings.
    assert_eq!(fs::read_to_string(dir.join("friend.txt.pub")).unwrap().trim(), friend);
    ok(&["encode", "in.bin", "two.mp4", "-r", &ours, "-R", "friend.txt.pub"], dir);
    fs::write(dir.join("junk.pub"), "not a key\n").unwrap();
    assert!(
        fails(&["encode", "in.bin", "j.mp4", "-R", "junk.pub"], dir).contains("not a public key")
    );
    assert_absent(dir, "j.mp4");
    for key in ["ours.txt", "friend.txt"] {
        let out = format!("by-{key}");
        ok(&["decode", "two.mp4", &out, "-i", key], dir);
        assert_eq!(fs::read(dir.join(&out).join("in.bin")).unwrap(), data);
    }
    let said = fails(&["decode", "two.mp4", "stolen", "-i", "stranger.txt"], dir);
    assert!(said.contains("cannot decrypt"), "{said}");
    assert_absent(dir, "stolen");
    // Checking needs no key at all.
    assert!(ok(&["verify", "two.mp4"], dir).contains("4 px cells, groups of 223 data + 32 parity"));

    // Passphrases, from a file.
    fs::write(dir.join("pass.txt"), "correct horse battery staple\n").unwrap();
    fs::write(dir.join("wrong.txt"), "incorrect horse\n").unwrap();
    ok(
        &[&["encode", "in.bin", "pass.mp4", "--passphrase-file", "pass.txt"][..], &FAST].concat(),
        dir,
    );
    ok(&["decode", "pass.mp4", "pass", "--passphrase-file", "pass.txt"], dir);
    assert_eq!(fs::read(dir.join("pass/in.bin")).unwrap(), data);
    fails(&["decode", "pass.mp4", "no", "--passphrase-file", "wrong.txt"], dir);
    assert_absent(dir, "no");
    // With no terminal attached, asking for a passphrase fails instead of hanging.
    assert!(
        fails(&["decode", "pass.mp4", "no", "--passphrase"], dir).contains("--passphrase-file")
    );
}

/// The stream a video carries, as bytes, read without the program.
fn stream_of(video: &str, dir: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i", video])
        .args(["-vf", "scale=1920:1080", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
        .current_dir(dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut decoder = StreamDecoder::new(Vec::new());
    let mut frame = vec![0u8; FRAME_LEN];
    while out.read_exact(&mut frame).is_ok() {
        decoder.push_frame(&frame).unwrap();
    }
    assert!(child.wait().unwrap().success());
    decoder.finish().unwrap().0
}

/// The official `age` and `age-keygen` programs, when `PELLICULA_TEST_AGE`
/// names the folder they are in (CI downloads a pinned release into one).
fn official_age() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("PELLICULA_TEST_AGE")?);
    let exe = |name: &str| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(
        exe("age").is_file() && exe("age-keygen").is_file(),
        "no age programs in {}",
        dir.display()
    );
    Some(dir)
}

fn age_program(age: &Path, name: &str) -> Command {
    Command::new(age.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
}

/// Keys, in both directions, between this program and the official `age`:
/// a hybrid key made by either opens what the other locked, and so does a
/// classic one.
#[test]
fn keys_and_streams_work_with_the_official_age_in_both_directions() {
    let Some(age) = official_age() else { return };
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("official-age");
    let dir = &scratch.0;
    let data = noise(60_000);
    fs::create_dir_all(dir.join("album")).unwrap();
    fs::write(dir.join("album/photo.raw"), &data).unwrap();

    // 1. A key made by the official program locks a video; this program opens it.
    let made = age_program(&age, "age-keygen")
        .args(["-o", "official.key"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", stderr(&made));
    let public = age_program(&age, "age-keygen")
        .args(["-y", "official.key"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(public.status.success());
    let public = String::from_utf8(public.stdout).unwrap();
    assert!(public.trim().starts_with("age1pq1"), "the official program should make hybrid keys");
    fs::write(dir.join("official.pub"), &public).unwrap();
    ok(&["encode", "album", "a.mp4", "-R", "official.pub", "--preset", "safe"], dir);
    ok(&["decode", "a.mp4", "restored-a", "-i", "official.key"], dir);
    assert_eq!(fs::read(dir.join("restored-a/album/photo.raw")).unwrap(), data);

    for classic in [false, true] {
        let name = if classic { "classic" } else { "ours" };
        let key = format!("{name}.key");
        let pubkey = format!("{name}.key.pub");
        let video = format!("{name}.mp4");
        let extra: &[&str] = if classic { &["--classic"] } else { &[] };
        ok(&[&["keygen", &key][..], extra].concat(), dir);

        // 2. The official program locks a stream to our public key; we open it.
        let sealed_by_age = {
            let plain = compress(&archive_of("secret.bin", &data));
            fs::write(dir.join("plain.lz4"), plain).unwrap();
            let out = age_program(&age, "age")
                .args(["-e", "-R", &pubkey, "-o", "plain.age", "plain.lz4"])
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "{name}: {}", stderr(&out));
            fs::read(dir.join("plain.age")).unwrap()
        };
        video_of(&sealed_by_age, dir, &format!("{name}-from-age.mp4"));
        ok(&["decode", &format!("{name}-from-age.mp4"), &format!("{name}-out-1"), "-i", &key], dir);
        assert_eq!(fs::read(dir.join(format!("{name}-out-1/secret.bin"))).unwrap(), data);

        // 3. We lock a video to our key; the official program opens its stream.
        ok(&["encode", "album", &video, "-R", &pubkey, "--preset", "safe"], dir);
        fs::write(dir.join(format!("{name}.age")), stream_of(&video, dir)).unwrap();
        let out = age_program(&age, "age")
            .args(["-d", "-i", &key, "-o", &format!("{name}.lz4"), &format!("{name}.age")])
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {}", stderr(&out));
        let lz4 = fs::read(dir.join(format!("{name}.lz4"))).unwrap();
        let mut archive = Vec::new();
        std::io::Read::read_to_end(&mut lz4_flex::frame::FrameDecoder::new(&lz4[..]), &mut archive)
            .unwrap_or(0);
        assert!(archive.starts_with(b"PLAR"), "{name}: the stream did not open as an archive");
        assert!(
            archive.windows(data.len()).any(|w| w == &data[..]),
            "{name}: file content missing"
        );
    }
}

#[test]
fn a_modified_or_shortened_stream_is_rejected_and_writes_nothing() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("tamper");
    let dir = &scratch.0;
    let data = noise(200_000);
    let public = keygen(dir, "key.txt");
    let sealed = seal(&compress(&archive_of("secret.bin", &data)), &public);
    let damaged = "damaged or was modified";

    // A stream made by the age and LZ4 libraries themselves opens: the
    // stored format is exactly what the documentation says.
    video_of(&sealed, dir, "good.mp4");
    ok(&["decode", "good.mp4", "good", "-i", "key.txt"], dir);
    assert_eq!(fs::read(dir.join("good/secret.bin")).unwrap(), data);

    // One flipped bit deep in the stream, in frames that are otherwise perfect.
    let mut flipped = sealed.clone();
    flipped[150_000] ^= 0x01;
    video_of(&flipped, dir, "flipped.mp4");
    let said = fails(&["decode", "flipped.mp4", "flipped", "-i", "key.txt"], dir);
    assert!(said.contains(damaged), "{said}");
    assert_absent(dir, "flipped");
    // The video itself is intact, which is all `verify` can know without a key.
    ok(&["verify", "flipped.mp4"], dir);

    // The end cut off exactly at a chunk boundary, so every remaining chunk is genuine.
    video_of(&sealed[..sealed.len() - sealed.len() % (65536 + 16) - 65552], dir, "cut.mp4");
    let said = fails(&["decode", "cut.mp4", "cut", "-i", "key.txt"], dir);
    assert!(said.contains(damaged), "{said}");
    assert_absent(dir, "cut");

    // Genuine encryption around a hostile archive: a path that climbs out.
    let hostile = seal(&compress(&archive_of("../escaped.bin", b"x")), &public);
    video_of(&hostile, dir, "hostile.mp4");
    let said = fails(&["decode", "hostile.mp4", "hostile", "-i", "key.txt"], dir);
    assert!(said.contains("unsafe name"), "{said}");
    assert_absent(dir, "hostile");
    assert!(!dir.join("escaped.bin").exists());

    // Genuine encryption, valid archive, then extra bytes.
    let mut padded = archive_of("a.bin", b"x");
    padded.extend(b"trailing");
    video_of(&seal(&compress(&padded), &public), dir, "padded.mp4");
    let said = fails(&["decode", "padded.mp4", "padded", "-i", "key.txt"], dir);
    assert!(said.contains(damaged), "{said}");
    assert_absent(dir, "padded");

    // Bytes that are not an age stream at all.
    video_of(&noise(50_000), dir, "noise.mp4");
    fails(&["decode", "noise.mp4", "noise", "-i", "key.txt"], dir);
    assert_absent(dir, "noise");
}

#[test]
fn help_is_shown_for_every_spelling_and_wrong_usage_exits_with_2() {
    let scratch = Scratch::new("help");
    let dir = scratch.0.as_path();
    for flag in ["-h", "-help", "--help"] {
        let text = ok(&[flag], dir);
        assert!(text.contains("Examples:"), "{flag}");
        assert!(text.starts_with(include_str!("../src/logo.txt")), "{text}");
        assert!(!text.contains('\x1b'), "colour codes in a pipe");
        for command in
            ["keygen", "encode", "decode", "fetch", "calibrate", "list", "verify", "doctor"]
        {
            let text = ok(&[command, flag], dir);
            assert!(text.contains("Usage:") && text.contains("Examples:"), "{command} {flag}");
        }
    }
    assert_eq!(pellicula(&["encode", "--no-such-option"], dir).status.code(), Some(2));
    assert_eq!(pellicula(&["--sandbox", "off"], dir).status.code(), Some(2));
    assert_eq!(pellicula(&["-i", "verify", "v.mp4"], dir).status.code(), Some(2));
    assert_eq!(pellicula(&["verify", "missing.mp4"], dir).status.code(), Some(1));
}

#[test]
fn the_desktop_app_is_only_started_from_beside_the_program() {
    let scratch = Scratch::new("interface");
    let dir = scratch.0.as_path();
    // A copy on its own, so that no window opens during the tests.
    let alone = dir.join(format!("pellicula{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_pellicula"), &alone).unwrap();
    let out = Command::new(&alone).arg("-i").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("the desktop app is not here"), "{}", stderr(&out));
}

#[test]
fn what_ffmpeg_says_about_an_unreadable_file_is_passed_on() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("unreadable");
    let dir = scratch.0.as_path();
    std::fs::write(dir.join("notes.mp4"), b"this is not a video").unwrap();
    let said = fails(&["verify", "notes.mp4"], dir);
    assert!(said.contains("FFmpeg could not read the video"), "{said}");
}

#[test]
fn the_doctor_tries_everything_and_names_what_is_missing() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("doctor");
    let dir = scratch.0.as_path();
    let line = |out: &Output, part: &str| {
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.lines().find(|l| l.split_whitespace().nth(1) == Some(part)).unwrap().to_owned()
    };
    let out = pellicula(&["doctor", "--yt-dlp", "no-such-yt-dlp"], dir);
    assert_eq!(out.status.code(), Some(1));
    for part in ["FFmpeg", "libx264", "ffprobe", "trial"] {
        assert!(line(&out, part).starts_with("ok"), "{}", line(&out, part));
    }
    assert!(line(&out, "yt-dlp").starts_with("BAD"));
    let out = pellicula(&["--ffmpeg", "no-such-ffmpeg", "doctor"], dir);
    assert!(line(&out, "trial").starts_with("BAD") && line(&out, "FFmpeg").starts_with("BAD"));
}

#[test]
fn short_options_do_the_same_as_long_ones() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("short");
    let dir = scratch.0.as_path();
    std::fs::write(dir.join("note.txt"), b"short options").unwrap();
    std::fs::write(dir.join("pass.txt"), "a long passphrase\n").unwrap();
    let encode = ["encode", "note.txt", "v.mp4", "-s", "balanced", "-P", "pass.txt"];
    ok(&encode, dir);
    assert!(fails(&encode, dir).contains("--force"));
    ok(&[&encode[..], &["-f"]].concat(), dir);
    assert!(ok(&["list", "v.mp4", "-P", "pass.txt"], dir).contains("note.txt"));
    ok(&["decode", "v.mp4", "out", "-P", "pass.txt", "-M", "1"], dir);
    assert_eq!(std::fs::read(dir.join("out/note.txt")).unwrap(), b"short options");
}

/// What a confined downloader gets on Linux: one folder to write in, and the
/// network only when asked for.
#[cfg(target_os = "linux")]
#[test]
fn a_confined_downloader_writes_in_its_folder_and_reaches_the_network_only_when_allowed() {
    let scratch = Scratch::new("downloader");
    let dir = &scratch.0;
    fs::create_dir_all(dir.join("room")).unwrap();
    fs::create_dir_all(dir.join("other")).unwrap();
    let helper = |extra: &[&str], script: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_pellicula"))
            .args(["sandbox-exec", "--require", "--write-dir"])
            .arg(dir.join("room"))
            .args(extra)
            .args(["--", "/bin/bash", "-c", script])
            .current_dir(dir)
            .output()
            .unwrap();
        out.status.success()
    };
    assert!(helper(&[], &format!("echo hi > '{}'", dir.join("room/a").display())));
    assert!(dir.join("room/a").is_file());
    assert!(!helper(&[], &format!("echo hi > '{}'", dir.join("other/b").display())));
    assert!(!dir.join("other/b").exists());
    // Without the network flag no connection can be made; with it, one can
    // (checked against an unconfined attempt, so offline machines pass).
    let reach = "exec 3<>/dev/tcp/1.1.1.1/443";
    let open = Command::new("/bin/bash").args(["-c", reach]).status().is_ok_and(|s| s.success());
    if open {
        // Landlock can only refuse connections from kernel 6.7 on.
        let release = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let mut numbers = release.split(['.', '-']).filter_map(|n| n.parse::<u32>().ok());
        let (major, minor) = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
        if (major, minor) >= (6, 7) {
            assert!(!helper(&[], reach));
        }
        assert!(helper(&["--net"], reach));
    }
}
