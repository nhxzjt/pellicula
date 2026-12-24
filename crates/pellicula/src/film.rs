#![allow(missing_docs)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use pellicula_codec::{Anchor, FRAME_LEN};

use crate::probe;

const WIDTH: usize = 1920;
const EDGE: usize = 4;
const COLUMNS: usize = WIDTH / EDGE;
const ROWS: usize = 1080 / EDGE;
const BRIGHT: u8 = 128;
const PICTURE_EVERY_MS: u64 = 67;
const SAME_STRETCH: f64 = 0.5;
const USUAL_RATE: f64 = 30.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cells {
    pub columns: usize,
    pub rows: usize,
    pub lit: Vec<bool>,
    pub number: u64,
}

impl Cells {
    fn of(luma: &[u8], number: u64) -> Option<Self> {
        if luma.len() != FRAME_LEN {
            return None;
        }
        let lit = luma
            .chunks_exact(WIDTH)
            .skip(EDGE / 2)
            .step_by(EDGE)
            .flat_map(|row| row.iter().skip(EDGE / 2).step_by(EDGE).map(|&v| v >= BRIGHT))
            .collect();
        let finest = Self { columns: COLUMNS, rows: ROWS, lit, number };
        Some(if finest.is_drawn_in(4) {
            finest.every(4)
        } else if finest.is_drawn_in(2) {
            finest.every(2)
        } else {
            finest
        })
    }

    #[must_use]
    pub fn at(&self, column: usize, row: usize) -> bool {
        column < self.columns && self.lit.get(row * self.columns + column).copied().unwrap_or(false)
    }

    #[must_use]
    pub fn changes(&self) -> usize {
        self.lit
            .chunks_exact(self.columns.max(1))
            .map(|row| row.windows(2).filter(|pair| pair[0] != pair[1]).count())
            .sum()
    }

    fn is_drawn_in(&self, step: usize) -> bool {
        const STRAY: usize = 50;
        let (mut inside, mut all) = (0usize, 0usize);
        for row in self.lit.chunks_exact(self.columns) {
            for (at, pair) in (1..).zip(row.windows(2)) {
                if pair[0] != pair[1] {
                    all += 1;
                    inside += usize::from(at % step != 0);
                }
            }
        }
        all > 0 && inside * STRAY < all
    }

    fn every(&self, step: usize) -> Self {
        let (columns, rows) = (self.columns / step, self.rows / step);
        let lit = (0..rows)
            .flat_map(|r| (0..columns).map(move |c| (c, r)))
            .map(|(c, r)| self.at(c * step + step / 2, r * step + step / 2))
            .collect();
        Self { columns, rows, lit, number: self.number }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Damage {
    pub from: f64,
    pub to: f64,
    pub rebuilt: u64,
    pub lost: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reel {
    pub number: Option<u32>,
    pub path: Option<PathBuf>,
    pub seconds: f64,
    pub read: Vec<Stretch>,
    pub damage: Vec<Damage>,
}

impl Reel {
    #[must_use]
    pub fn is_missing(&self) -> bool {
        self.path.is_none()
    }

    fn pass(&mut self, from: f64, to: f64) {
        if let Some(last) = self.read.last_mut() {
            if from >= last.from - SAME_STRETCH && from <= last.to + SAME_STRETCH {
                last.to = last.to.max(to);
                return;
            }
        }
        self.read.push(Stretch { from, to });
    }

    fn hurt(&mut self, new: Damage) {
        if let Some(last) = self.damage.last_mut() {
            if new.from >= last.from && new.from <= last.to + SAME_STRETCH {
                last.to = last.to.max(new.to);
                last.rebuilt += new.rebuilt;
                last.lost += new.lost;
                return;
            }
        }
        self.damage.push(new);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub reel: usize,
    pub seconds: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lying {
    pub path: String,
    pub from: Place,
    pub to: Place,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film {
    pub reels: Vec<Reel>,
    pub files: Vec<Lying>,
}

impl Film {
    #[must_use]
    pub fn seconds(&self) -> f64 {
        self.reels.iter().map(|r| r.seconds).sum()
    }

    pub fn files_between(&self, from: Place, to: Place) -> impl Iterator<Item = &Lying> {
        let order = |a: Place, b: Place| (a.reel, a.seconds) <= (b.reel, b.seconds);
        self.files.iter().filter(move |f| order(f.from, to) && order(from, f.to))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Start {
    At(f64),
    BeforeEnd(f64),
}

#[derive(Debug, Default)]
struct Record {
    newest: Option<Arc<Cells>>,
    film: Film,
    rates: Vec<f64>,
    here: Place,
    anchors: BTreeMap<PathBuf, (Anchor, Anchor)>,
}

impl Record {
    fn reel_of(&self, path: &Path) -> Option<usize> {
        self.film.reels.iter().position(|r| r.path.as_deref() == Some(path))
    }

    fn rate(&self, reel: usize) -> f64 {
        self.rates.get(reel).copied().unwrap_or(USUAL_RATE)
    }
}

#[derive(Debug)]
pub(crate) struct Window {
    opened: Instant,
    due: AtomicU64,
    written: AtomicU64,
    record: Mutex<Record>,
}

impl Window {
    pub(crate) fn open() -> Self {
        Self {
            opened: Instant::now(),
            due: AtomicU64::new(0),
            written: AtomicU64::new(0),
            record: Mutex::default(),
        }
    }

    fn with<T>(&self, act: impl FnOnce(&mut Record) -> T) -> T {
        act(&mut self.record.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn newest(&self) -> Option<Arc<Cells>> {
        self.with(|r| r.newest.clone())
    }

    pub(crate) fn film(&self) -> Film {
        self.with(|r| r.film.clone())
    }

    fn picture(&self, luma: &[u8], number: u64) {
        let now = u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX);
        if now < self.due.load(Ordering::Relaxed) {
            return;
        }
        self.due.store(now + PICTURE_EVERY_MS, Ordering::Relaxed);
        let cells = Cells::of(luma, number).map(Arc::new);
        self.with(|r| r.newest = cells);
    }

    pub(crate) fn wrote(&self, luma: &[u8], fps: u8) {
        self.picture(luma, self.written.fetch_add(1, Ordering::Relaxed) + 1);
        self.with(|r| {
            if let Some(reel) = r.film.reels.last_mut() {
                let from = reel.seconds;
                reel.seconds += 1.0 / f64::from(fps.max(1));
                reel.pass(from, reel.seconds);
            }
        });
    }

    pub(crate) fn begin(&self, number: Option<u32>, path: &Path) {
        self.with(|r| {
            r.film.reels.push(Reel { number, path: Some(path.to_owned()), ..Reel::default() });
        });
    }

    pub(crate) fn saw(&self, path: &Path, start: Start, frame: u64, luma: &[u8]) {
        let number = self.with(|r| {
            let reel = r.reel_of(path)?;
            let rate = r.rate(reel);
            let length = r.film.reels[reel].seconds;
            let begins = match start {
                Start::At(at) => at,
                Start::BeforeEnd(before) => (length - before).max(0.0),
            };
            let from = (begins + seconds(frame, rate)).min(length);
            let to = (from + 1.0 / rate).min(length);
            r.film.reels[reel].pass(from, to);
            r.here = Place { reel, seconds: from };
            let is_placed = length > 0.0 || matches!(start, Start::At(_));
            is_placed.then(|| whole(begins * rate) + frame + 1)
        });
        if let Some(number) = number {
            self.picture(luma, number);
        }
    }

    pub(crate) fn stand(&self, path: &Path, frame: u64) {
        self.with(|r| {
            if let Some(reel) = r.reel_of(path) {
                let at = seconds(frame, r.rate(reel)).min(r.film.reels[reel].seconds);
                r.here = Place { reel, seconds: at };
            }
        });
    }

    pub(crate) fn lay_out(&self, ffmpeg: &OsStr, volumes: &[(Option<u32>, Option<PathBuf>)]) {
        let known = self.with(|r| {
            r.film.reels.iter().cloned().zip(r.rates.iter().copied()).collect::<Vec<_>>()
        });
        let (mut reels, mut rates) = (Vec::new(), Vec::new());
        for (number, path) in volumes {
            let Some(path) = path else {
                reels.push(Reel { number: *number, ..Reel::default() });
                rates.push(USUAL_RATE);
                continue;
            };
            if let Some((reel, rate)) =
                known.iter().find(|(reel, _)| reel.path.as_ref() == Some(path))
            {
                reels.push(Reel { number: *number, ..reel.clone() });
                rates.push(*rate);
                continue;
            }
            let (length, rate) = probe::timing(ffmpeg, path).unwrap_or((0.0, USUAL_RATE));
            reels.push(Reel {
                number: *number,
                path: Some(path.clone()),
                seconds: length.max(0.0),
                ..Reel::default()
            });
            rates.push(if rate > 0.0 { rate } else { USUAL_RATE });
        }
        self.with(|r| {
            r.film.reels = reels;
            r.rates = rates;
            r.here = Place::default();
        });
    }

    pub(crate) fn frames(&self) -> Option<u64> {
        self.with(|r| {
            let there = || r.film.reels.iter().zip(&r.rates).filter(|(reel, _)| !reel.is_missing());
            let is_known = there().count() > 0 && there().all(|(reel, _)| reel.seconds > 0.0);
            is_known.then(|| there().map(|(reel, rate)| whole(reel.seconds * rate)).sum())
        })
    }

    pub(crate) fn hurt_here(&self) {
        self.with(|r| {
            let (here, rate) = (r.here, r.rate(r.here.reel));
            if let Some(reel) = r.film.reels.get_mut(here.reel) {
                let to = here.seconds + 1.0 / rate;
                reel.hurt(Damage { from: here.seconds, to, rebuilt: 1, lost: 0 });
            }
        });
    }

    pub(crate) fn hurt_at(&self, path: &Path, frame: u64, missing: u64, is_lost: bool) {
        self.with(|r| {
            let Some(index) = r.reel_of(path) else { return };
            let rate = r.rate(index);
            let reel = &mut r.film.reels[index];
            let from = seconds(frame, rate).min(reel.seconds);
            let to = (from + seconds(missing, rate)).min(reel.seconds);
            let (rebuilt, lost) = if is_lost { (0, missing) } else { (missing, 0) };
            reel.hurt(Damage { from, to, rebuilt, lost });
        });
    }

    pub(crate) fn settle(&self, found: &[(Option<u32>, Damage)]) {
        self.with(|r| {
            for reel in &mut r.film.reels {
                reel.damage.clear();
            }
            for (number, damage) in found {
                let is_it = |reel: &&mut Reel| number.is_none() || reel.number == *number;
                if let Some(reel) = r.film.reels.iter_mut().find(is_it) {
                    reel.damage.push(*damage);
                }
            }
        });
    }

    pub(crate) fn lies_here(&self, path: &str, is_file: bool) {
        self.with(|r| {
            let here = r.here;
            if let Some(last) = r.film.files.last_mut() {
                last.to = here;
            }
            if is_file {
                r.film.files.push(Lying { path: path.to_owned(), from: here, to: here });
            }
        });
    }

    pub(crate) fn anchor(&self, path: &Path, first: Anchor, last: Anchor) {
        self.with(|r| r.anchors.insert(path.to_owned(), (first, last)));
    }

    pub(crate) fn lay_files(&self, files: impl Iterator<Item = (String, u64, u64)>) {
        self.with(|r| {
            let place = |seq: u64| place_of(&r.film.reels, &r.anchors, seq);
            r.film.files = files
                .map(|(path, first, last)| Lying { path, from: place(first), to: place(last) })
                .collect();
        });
    }
}

fn place_of(reels: &[Reel], anchors: &BTreeMap<PathBuf, (Anchor, Anchor)>, seq: u64) -> Place {
    let mut after = Place::default();
    for (index, reel) in reels.iter().enumerate() {
        let Some((first, last)) = reel.path.as_ref().and_then(|p| anchors.get(p)) else {
            after = Place { reel: index, seconds: 0.0 };
            continue;
        };
        if seq < first.seq {
            return after;
        }
        if seq <= last.seq {
            let share = part(seq - first.seq, last.seq - first.seq);
            let seconds = first.time + share * (last.time - first.time).max(0.0);
            return Place { reel: index, seconds: seconds.min(reel.seconds) };
        }
        after = Place { reel: index, seconds: last.time.min(reel.seconds) };
    }
    after
}

#[allow(clippy::cast_precision_loss, clippy::as_conversions)]
fn seconds(frames: u64, rate: f64) -> f64 {
    frames as f64 / rate
}

#[allow(clippy::cast_precision_loss, clippy::as_conversions)]
fn part(of: u64, all: u64) -> f64 {
    if all == 0 { 0.0 } else { of as f64 / all as f64 }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::as_conversions)]
fn whole(value: f64) -> u64 {
    value.max(0.0).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(cell: usize, lit: impl Fn(usize, usize) -> bool) -> Vec<u8> {
        (0..FRAME_LEN)
            .map(|i| if lit(i % WIDTH / cell, i / WIDTH / cell) { 0xe8 } else { 0x18 })
            .collect()
    }

    fn scattered(column: usize, row: usize) -> bool {
        (column * 7919 + row * 104_729 + column * row * 31) % 13 < 6
    }

    #[test]
    fn a_picture_is_handed_out_in_the_cells_it_was_drawn_in() {
        for (cell, columns) in [(4, 480), (8, 240), (16, 120)] {
            let cells = Cells::of(&drawn(cell, scattered), 3).unwrap();
            assert_eq!((cells.columns, cells.number), (columns, 3));
            for (c, r) in [(0, 0), (5, 9), (columns - 1, 60)] {
                assert_eq!(cells.at(c, r), scattered(c, r), "{cell}: {c} {r}");
            }
        }
        assert!(Cells::of(&[0; 5], 1).is_none());
    }

    #[test]
    fn a_window_keeps_the_newest_picture_and_not_more_than_fifteen_a_second() {
        let window = Window::open();
        let luma = drawn(16, scattered);
        for number in 1..6 {
            window.picture(&luma, number);
        }
        assert_eq!(window.newest().unwrap().number, 1);
    }

    #[test]
    fn a_picture_that_is_read_carries_its_place_in_the_video_however_often_it_is_read() {
        let (luma, path) = (drawn(16, scattered), Path::new("a.mp4"));
        for (length, start, frame, expected) in [
            (10.0, Start::At(0.0), 0, Some(1)),
            (10.0, Start::At(5.0), 3, Some(154)),
            (10.0, Start::BeforeEnd(2.0), 0, Some(241)),
            (0.0, Start::At(0.0), 7, Some(8)),
            (0.0, Start::BeforeEnd(2.0), 0, None),
        ] {
            let window = Window::open();
            window.with(|r| {
                let path = Some(path.to_owned());
                r.film.reels.push(Reel { path, seconds: length, ..Reel::default() });
                r.rates.push(30.0);
            });
            for _ in 0..3 {
                window.saw(path, start, frame, &luma);
                window.due.store(0, Ordering::Relaxed);
            }
            assert_eq!(window.newest().map(|cells| cells.number), expected, "{start:?}");
        }
    }

    #[test]
    fn a_film_being_written_grows_with_every_frame() {
        let window = Window::open();
        let luma = drawn(16, scattered);
        window.begin(Some(1), Path::new("a.001.mp4"));
        (0..30).for_each(|_| window.wrote(&luma, 30));
        window.begin(Some(2), Path::new("a.002.mp4"));
        (0..15).for_each(|_| window.wrote(&luma, 30));
        let film = window.film();
        assert!((film.seconds() - 1.5).abs() < 1e-6);
        assert_eq!(film.reels[0].read.len(), 1);
        assert_eq!(film.reels[1].number, Some(2));
    }

    #[test]
    fn places_that_were_jumped_to_stay_apart_and_damage_nearby_is_one() {
        let mut reel = Reel { seconds: 100.0, ..Reel::default() };
        reel.pass(0.0, 1.0);
        reel.pass(1.0, 1.1);
        reel.pass(90.0, 90.1);
        assert_eq!(reel.read.len(), 2);
        let one = |from: f64| Damage { from, to: from + 0.1, rebuilt: 1, lost: 0 };
        reel.hurt(one(3.0));
        reel.hurt(one(3.2));
        reel.hurt(one(9.0));
        assert_eq!(reel.damage.len(), 2);
        assert_eq!(reel.damage[0].rebuilt, 2);
    }

    #[test]
    fn a_frame_number_leads_to_a_volume_and_a_time() {
        let reel = |name: Option<&str>| Reel {
            path: name.map(PathBuf::from),
            seconds: 10.0,
            ..Reel::default()
        };
        let reels = [reel(Some("a")), reel(None), reel(Some("c"))];
        let at = |time: f64, seq: u64| Anchor { time, seq };
        let anchors = BTreeMap::from([
            (PathBuf::from("a"), (at(0.0, 0), at(10.0, 100))),
            (PathBuf::from("c"), (at(0.0, 200), at(10.0, 300))),
        ]);
        let place = |seq| place_of(&reels, &anchors, seq);
        assert_eq!(place(50), Place { reel: 0, seconds: 5.0 });
        assert_eq!(place(150), Place { reel: 1, seconds: 0.0 });
        assert_eq!(place(250), Place { reel: 2, seconds: 5.0 });
        assert_eq!(place(999), Place { reel: 2, seconds: 10.0 });
        let film = Film {
            reels: reels.to_vec(),
            files: vec![Lying { path: "x".into(), from: place(40), to: place(150) }],
        };
        let near = |reel, seconds| Place { reel, seconds };
        assert_eq!(film.files_between(near(0, 6.0), near(0, 7.0)).count(), 1);
        assert_eq!(film.files_between(near(0, 0.0), near(0, 1.0)).count(), 0);
        assert_eq!(film.files_between(near(2, 0.0), near(2, 9.0)).count(), 0);
    }
}
