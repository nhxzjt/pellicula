//! The library jobs as the desktop app uses them: progress, cancellation
//! and cleanup. Needs `ffmpeg` and `ffprobe`, like the command-line tests.

#![allow(clippy::unwrap_used)]

use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use pellicula::keys::{self, SecretString};
use pellicula::ops::{self, EncodeJob, Preset};
use pellicula::{Meter, is_cancelled, sandbox};

const FFMPEG: &str = "ffmpeg";

fn setup(name: &str) -> Option<PathBuf> {
    let found = Command::new(FFMPEG).arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    if !found {
        return None;
    }
    // Confinement starts this program again, which a test harness cannot
    // stand in for; the command-line tests cover it.
    sandbox::set_mode(sandbox::Mode::Off);
    let dir = std::env::temp_dir().join(format!("pellicula-jobs-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

fn secret() -> SecretString {
    SecretString::from("correct horse".to_owned())
}

fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

#[test]
fn progress_runs_to_the_end_and_counts_what_each_job_reads() {
    let Some(dir) = setup("progress") else { return };
    let input = dir.join("data.bin");
    fs::write(&input, noise(300_000)).unwrap();
    let video = dir.join("data.mp4");
    let job = EncodeJob::new(input, video.clone(), Preset::Fast);

    let meter = Meter::new();
    let made = ops::encode(OsStr::new(FFMPEG), &job, keys::passphrase_encryptor(secret()), &meter)
        .unwrap();
    assert_eq!(meter.per_mille(), Some(1000));
    assert_eq!(made.videos, std::slice::from_ref(&video));
    assert_eq!((made.files, made.bytes), (1, 300_000));

    // Reading counts video frames against what ffprobe says the video holds.
    let meter = Meter::new();
    let health = ops::verify(OsStr::new(FFMPEG), std::slice::from_ref(&video), &meter).unwrap();
    assert_eq!(meter.done(), health.stats.video_frames);
    assert_eq!(meter.per_mille(), Some(1000), "ffprobe gave no frame count");
    assert!(!health.is_worn());

    let meter = Meter::new();
    let mut seen = Vec::new();
    let listed = ops::list(
        OsStr::new(FFMPEG),
        std::slice::from_ref(&video),
        &keys::passphrase_identities(secret()),
        &meter,
        |path, size| seen.push((path.to_owned(), size)),
    )
    .unwrap();
    assert_eq!(seen, [("data.bin".to_owned(), Some(300_000))]);
    assert_eq!(listed.bytes, 300_000);

    let out = dir.join("out");
    let found = ops::decode(
        OsStr::new(FFMPEG),
        &[video],
        &out,
        &keys::passphrase_identities(secret()),
        u64::MAX,
        &Meter::new(),
    )
    .unwrap();
    assert_eq!(found.files, 1);
    assert_eq!(fs::read(out.join("data.bin")).unwrap(), noise(300_000));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cancelling_stops_a_job_and_leaves_nothing_behind() {
    let Some(dir) = setup("cancel") else { return };
    let input = dir.join("big.bin");
    fs::write(&input, noise(6_000_000)).unwrap();
    let video = dir.join("big.mp4");
    let mut job = EncodeJob::new(input, video.clone(), Preset::Fast);
    job.volume_frames = Some(30);

    // Cancelled before it starts: fails at once with nothing written.
    let meter = Meter::new();
    meter.cancel();
    let error = ops::encode(OsStr::new(FFMPEG), &job, keys::passphrase_encryptor(secret()), &meter)
        .unwrap_err();
    assert!(is_cancelled(&error), "{error:#}");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "something was left behind");

    // Cancelled from another thread part way through.
    let meter = Arc::new(Meter::new());
    let watcher = {
        let meter = Arc::clone(&meter);
        thread::spawn(move || {
            while meter.done() == 0 {
                thread::sleep(Duration::from_millis(5));
            }
            meter.cancel();
        })
    };
    let error = ops::encode(OsStr::new(FFMPEG), &job, keys::passphrase_encryptor(secret()), &meter)
        .unwrap_err();
    watcher.join().unwrap();
    assert!(is_cancelled(&error), "{error:#}");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "something was left behind");

    // A finished video, then a decode cancelled half way: no folder appears.
    job.volume_frames = None;
    fs::write(&job.input, noise(200_000)).unwrap();
    ops::encode(OsStr::new(FFMPEG), &job, keys::passphrase_encryptor(secret()), &Meter::new())
        .unwrap();
    let out = dir.join("out");
    let meter = Meter::new();
    meter.cancel();
    let error = ops::decode(
        OsStr::new(FFMPEG),
        std::slice::from_ref(&video),
        &out,
        &keys::passphrase_identities(secret()),
        u64::MAX,
        &meter,
    )
    .unwrap_err();
    assert!(is_cancelled(&error), "{error:#}");
    assert!(!out.exists());
    assert!(!dir.join("out.partial").exists());

    let meter = Meter::new();
    meter.cancel();
    let error = ops::verify(OsStr::new(FFMPEG), &[video], &meter).unwrap_err();
    assert!(is_cancelled(&error), "{error:#}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bad_settings_and_missing_inputs_are_refused_before_any_work() {
    let Some(dir) = setup("refused") else { return };
    let input = dir.join("x");
    fs::write(&input, b"x").unwrap();
    let encrypt = || keys::passphrase_encryptor(secret());
    let meter = Meter::new();

    let mut job = EncodeJob::new(dir.join("missing"), dir.join("v.mp4"), Preset::Safe);
    let error = ops::encode(OsStr::new(FFMPEG), &job, encrypt(), &meter).unwrap_err();
    assert!(error.to_string().contains("does not exist"), "{error:#}");

    job.input = input;
    job.cell = 5;
    let error = ops::encode(OsStr::new(FFMPEG), &job, encrypt(), &meter).unwrap_err();
    assert!(error.to_string().contains("cell size"), "{error:#}");

    job.cell = 8;
    job.group_data = 250;
    let error = ops::encode(OsStr::new(FFMPEG), &job, encrypt(), &meter).unwrap_err();
    assert!(error.to_string().contains("255 frames"), "{error:#}");

    job.group_data = 0;
    let error = ops::encode(OsStr::new(FFMPEG), &job, encrypt(), &meter).unwrap_err();
    assert!(error.to_string().contains("at least one"), "{error:#}");

    job.group_data = 10;
    job.hold = 0;
    let error = ops::encode(OsStr::new(FFMPEG), &job, encrypt(), &meter).unwrap_err();
    assert!(error.to_string().contains("positive"), "{error:#}");

    let error =
        ops::fetch(OsStr::new(FFMPEG), OsStr::new("yt-dlp"), "https://example.com", &dir, 1080)
            .unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error:#}");
    fs::remove_dir_all(&dir).unwrap();
}
