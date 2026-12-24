#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use common::{Scratch, cut_out, have_ffmpeg, noise};
use pellicula::film::Place;
use pellicula::forecast::{longest, weigh};
use pellicula::keys::{self, SecretString};
use pellicula::ops::{self, EncodeJob, Preset};
use pellicula::reason::{Reason, reason};
use pellicula::{Meter, sandbox};

fn ffmpeg() -> &'static OsStr {
    OsStr::new("ffmpeg")
}

fn word() -> SecretString {
    SecretString::from("correct horse".to_owned())
}

fn album(dir: &Path) -> PathBuf {
    let album = dir.join("album");
    fs::create_dir_all(album.join("sub")).unwrap();
    for (name, len, seed) in
        [("a.bin", 900_000, 1), ("b.bin", 900_000, 2), ("sub/c.bin", 90_000, 3)]
    {
        fs::write(album.join(name), noise(len, seed)).unwrap();
    }
    album
}

fn job(dir: &Path, format: u8) -> EncodeJob {
    let mut job = EncodeJob::new(album(dir), dir.join("a.mp4"), Preset::Balanced);
    job.format = format;
    job.leader = false;
    job
}

fn encode(job: &EncodeJob, meter: &Meter) -> ops::Encoded {
    ops::encode(ffmpeg(), job, keys::passphrase_encryptor(word()), meter).unwrap()
}

fn as_f64(n: u64) -> f64 {
    f64::from(u32::try_from(n).unwrap())
}

#[test]
fn without_a_window_nothing_is_kept_and_with_one_the_film_grows_as_long_as_the_video() {
    if !have_ffmpeg() {
        return;
    }
    sandbox::set_mode(sandbox::Mode::Off);
    for format in [1, 2] {
        let scratch = Scratch::new(&format!("window-encode-{format}"));
        let mut job = job(&scratch.0, format);
        job.leader = true;
        job.volume_frames = Some(300);
        let meter = Meter::with_window();
        let made = encode(&job, &meter);
        let film = meter.film();
        assert_eq!(film.reels.len(), made.videos.len());
        assert_eq!(film.reels[0].number, Some(1));
        assert_eq!(film.reels[0].path.as_ref(), Some(&made.videos[0]));
        let cells = meter.cells().unwrap();
        assert_eq!((cells.columns, cells.rows), (240, 135));
        assert!(
            (film.seconds() - as_f64(made.seconds)).abs() < 1.1,
            "{} {}",
            film.seconds(),
            made.seconds
        );

        let most = longest(&job, &weigh(&job.input)).unwrap();
        assert!(most.seconds >= made.seconds, "{most:?} {}", made.seconds);
        assert!(
            as_f64(most.seconds) < as_f64(made.seconds) * 1.15 + 3.0,
            "{most:?} {}",
            made.seconds
        );
        let size: u64 = made.videos.iter().map(|v| fs::metadata(v).unwrap().len()).sum();
        let about = as_f64(most.bytes.unwrap());
        assert!((about / as_f64(size) - 1.0).abs() < 0.25, "{about} {size}");

        let silent = Meter::new();
        let health = ops::verify(ffmpeg(), &made.videos, &silent).unwrap();
        assert!(silent.cells().is_none() && silent.film().reels.is_empty());
        assert!(health.bytes > 1_890_000);
    }
}

#[test]
fn a_cut_shows_on_the_film_where_it_is_and_nowhere_else() {
    if !have_ffmpeg() {
        return;
    }
    sandbox::set_mode(sandbox::Mode::Off);
    for format in [1, 2] {
        let scratch = Scratch::new(&format!("window-cut-{format}"));
        encode(&job(&scratch.0, format), &Meter::new());
        cut_out(&scratch.0, "10.0", "10.3", "cut.mp4");
        let cut = [scratch.0.join("cut.mp4")];
        let meter = Meter::with_window();
        assert_eq!(ops::look(ffmpeg(), &cut, &meter).unwrap(), Some(format));
        assert!(meter.film().seconds() > 20.0);
        let meter = Meter::with_window();
        let health = if format == 2 {
            let (health, report) = ops::verify_map(ffmpeg(), &cut, &[], &meter).unwrap();
            assert_eq!(report.beyond_repair, 0);
            health
        } else {
            ops::verify(ffmpeg(), &cut, &meter).unwrap()
        };
        let film = meter.film();
        let frames = as_f64(health.stats.video_frames);
        assert!(frames > 100.0 && frames <= film.seconds() * 30.0 + 1.0, "{frames}");
        let damage = &film.reels[0].damage;
        assert!(!damage.is_empty() && damage.len() < 3, "{damage:?}");
        for spot in damage {
            assert!((spot.from - 10.0).abs() < 1.0, "{spot:?}");
            assert!(spot.rebuilt > 0 && spot.lost == 0, "{spot:?}");
        }
        let read = &film.reels[0].read;
        assert!(
            read.iter().map(|s| s.to - s.from).sum::<f64>() > film.seconds() * 0.98,
            "{read:?}"
        );
        assert!(meter.per_mille().unwrap() > 950, "{:?}", meter.per_mille());
    }
}

#[test]
fn a_loss_beyond_repair_is_named_on_the_film_and_in_the_report() {
    if !have_ffmpeg() {
        return;
    }
    sandbox::set_mode(sandbox::Mode::Off);
    let scratch = Scratch::new("window-lost");
    encode(&job(&scratch.0, 2), &Meter::new());
    cut_out(&scratch.0, "2.0", "10.5", "cut.mp4");
    let cut = [scratch.0.join("cut.mp4")];
    let identities = keys::passphrase_identities(word());
    let meter = Meter::with_window();
    let (_, report) = ops::verify_map(ffmpeg(), &cut, &identities, &meter).unwrap();
    assert!(report.beyond_repair > 0);
    assert!(report.files.contains(&"album/a.bin".to_owned()), "{:?}", report.files);
    assert!(!report.files.contains(&"album/sub/c.bin".to_owned()), "{:?}", report.files);
    let lost: u64 = meter.film().reels[0].damage.iter().map(|d| d.lost).sum();
    assert_eq!(lost, report.beyond_repair);
    let wrong = keys::passphrase_identities(SecretString::from("wrong".to_owned()));
    let (_, unnamed) = ops::verify_map(ffmpeg(), &cut, &wrong, &Meter::with_window()).unwrap();
    assert_eq!(unnamed.names_unread, Some(Reason::WrongKey));

    let meter = Meter::with_window();
    let output = scratch.0.join("out");
    let found = ops::decode(ffmpeg(), &cut, &output, &identities, u64::MAX, &meter).unwrap();
    assert_eq!(found.damaged.len(), report.files.len());
    assert!(meter.film().reels[0].damage.iter().any(|d| d.lost > 0));
}

#[test]
fn files_are_found_on_the_film_and_a_missing_volume_leaves_a_gap() {
    if !have_ffmpeg() {
        return;
    }
    sandbox::set_mode(sandbox::Mode::Off);
    for format in [1, 2] {
        let scratch = Scratch::new(&format!("window-files-{format}"));
        let mut job = job(&scratch.0, format);
        job.volume_frames = (format == 2).then_some(300);
        let made = encode(&job, &Meter::new());
        let identities = keys::passphrase_identities(word());
        let meter = Meter::with_window();
        ops::list(ffmpeg(), &made.videos, &identities, &meter, |_, _| {}).unwrap();
        let film = meter.film();
        let names: Vec<&str> = film.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["album/a.bin", "album/b.bin", "album/sub/c.bin"]);
        let place =
            |p: Place| film.reels[..p.reel].iter().map(|r| r.seconds).sum::<f64>() + p.seconds;
        let (a, b) = (&film.files[0], &film.files[1]);
        assert!(place(a.from) < 2.0, "{a:?}");
        assert!(place(b.from) > 6.0 && place(b.from) < 16.0, "{format} {b:?}");
        assert!(place(b.to) > 14.0, "{b:?}");
        if format == 2 {
            let some = [made.videos[0].clone(), made.videos[2].clone()];
            let meter = Meter::with_window();
            ops::look(ffmpeg(), &some, &meter).unwrap();
            let film = meter.film();
            assert_eq!(film.reels.len(), 3);
            assert!(film.reels[1].is_missing());
            assert_eq!(film.reels[2].number, Some(3));
        }
    }
}

#[test]
fn a_wrong_password_and_a_video_of_something_else_are_told_apart() {
    if !have_ffmpeg() {
        return;
    }
    sandbox::set_mode(sandbox::Mode::Off);
    let scratch = Scratch::new("window-reasons");
    encode(&job(&scratch.0, 1), &Meter::new());
    let video = [scratch.0.join("a.mp4")];
    let wrong = keys::passphrase_identities(SecretString::from("wrong".to_owned()));
    let meter = Meter::with_window();
    let error = ops::list(ffmpeg(), &video, &wrong, &meter, |_, _| {}).unwrap_err();
    assert_eq!(reason(&error), Reason::WrongKey);
    common::ffmpeg(&["-f", "lavfi", "-i", "testsrc=d=1:s=320x180", "other.mp4"], &scratch.0);
    let other = [scratch.0.join("other.mp4")];
    assert_eq!(ops::look(ffmpeg(), &other, &meter).unwrap(), None);
    let error = ops::verify(ffmpeg(), &other, &meter).unwrap_err();
    assert_eq!(reason(&error), Reason::NotOurs);
}
