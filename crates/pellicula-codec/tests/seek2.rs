//! Finding body frames by sequence number in videos that were cut, re-timed or lost frames:
//! the answer is always the one a read from the start gives.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::as_conversions
)]

use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use pellicula_codec::{
    Anchor, BodySource, Encoder2, Layout, Params2, SeekSource, StreamInfo, VideoAt, VideoSource,
};

const FPS: f64 = 30.0;
const HOLD: u8 = 3;

fn params() -> Params2 {
    Params2 {
        layout: Layout::from_profile(16).unwrap(),
        k: 8,
        m: 2,
        depth: 7,
        hold: HOLD,
        volume: 0,
        stream_id: [9; 8],
    }
}

fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// A video is a list of indices into a pool of distinct pictures (they are 2 MB each).
type Video = Vec<usize>;

/// The pictures of a stream of `frames` data frames, one per body frame, and the video that
/// shows each `HOLD` times.
fn video(frames: usize) -> (Rc<Vec<Vec<u8>>>, Video, StreamInfo) {
    let p = params();
    let len = frames * p.layout.payload_len() - 5;
    let bytes = noise(len, 1);
    let mut enc = Encoder2::new(&bytes[..], p).unwrap();
    let mut pool = Vec::new();
    let mut order = Vec::new();
    while let Some(luma) = enc.next_frame().unwrap() {
        pool.push(luma);
        order.extend([pool.len() - 1; HOLD as usize]);
    }
    let info = StreamInfo {
        layout: p.layout,
        stream_id: p.stream_id,
        k: p.k,
        m: p.m,
        depth: p.depth,
        hold: HOLD,
        stream_len: len as u64,
        copy: Vec::new(),
    };
    (Rc::new(pool), order, info)
}

/// A video in memory that can be opened at a time, like FFmpeg's `-ss`.
struct Mem {
    pool: Rc<Vec<Vec<u8>>>,
    video: Rc<Video>,
}

struct MemFrames {
    pool: Rc<Vec<Vec<u8>>>,
    video: Rc<Video>,
    at: usize,
}

impl Iterator for MemFrames {
    type Item = io::Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        let i = *self.video.get(self.at)?;
        self.at += 1;
        Some(Ok(self.pool[i].clone()))
    }
}

impl VideoAt for Mem {
    type Frames = MemFrames;

    fn open_at(&mut self, start: f64) -> io::Result<Self::Frames> {
        let at = (start * FPS).ceil().max(0.0) as usize;
        Ok(MemFrames { pool: self.pool.clone(), video: self.video.clone(), at })
    }
}

type Truth = HashMap<u64, Option<Vec<u8>>>;

/// What a read from the start gives: the payload of every body frame that came, by sequence,
/// and the video frame and sequence of the first and of the last body frame whose header reads.
fn reference(
    pool: &Rc<Vec<Vec<u8>>>,
    video: &Video,
    info: &StreamInfo,
) -> (Truth, (u64, u64), (u64, u64)) {
    let frames = video.iter().map(|&i| Ok::<_, io::Error>(pool[i].clone()));
    let mut src = VideoSource::new(frames, info.clone());
    let mut all = HashMap::new();
    while let Some((seq, body)) = src.next_body().unwrap() {
        all.insert(seq, body);
    }
    let mut seen: Vec<(u64, u64)> = Vec::new();
    for (at, &i) in video.iter().enumerate() {
        let one = std::iter::once(Ok::<_, io::Error>(pool[i].clone()));
        if let Some(head) = pellicula_codec::probe_head(one) {
            let seq = u64::from(head.header.sequence);
            if seen.last().map(|s| s.1) != Some(seq) {
                seen.push((at as u64, seq));
            }
        }
    }
    (all, *seen.first().unwrap(), *seen.last().unwrap())
}

fn seeker(pool: &Rc<Vec<Vec<u8>>>, video: Video, info: &StreamInfo) -> (SeekSource<Mem>, Truth) {
    seeker_off(pool, video, info, 0.0)
}

/// As `seeker`, but the time of the first body frame is `off` video frames wrong.
fn seeker_off(
    pool: &Rc<Vec<Vec<u8>>>,
    video: Video,
    info: &StreamInfo,
    off: f64,
) -> (SeekSource<Mem>, Truth) {
    let (truth, first, last) = reference(pool, &video, info);
    let total = video.len() as f64;
    let src = Mem { pool: pool.clone(), video: Rc::new(video) };
    let a = Anchor { time: (first.0 as f64 + off) / FPS, seq: first.1 };
    let b = Anchor { time: last.0 as f64 / FPS, seq: last.1 };
    (SeekSource::new(src, info.clone(), a, b, FPS, total / FPS), truth)
}

fn check(name: &str, pool: &Rc<Vec<Vec<u8>>>, video: Video, info: &StreamInfo) -> (u64, u64) {
    check_off(name, pool, video, info, 0.0)
}

fn check_off(
    name: &str,
    pool: &Rc<Vec<Vec<u8>>>,
    video: Video,
    info: &StreamInfo,
    off: f64,
) -> (u64, u64) {
    let total = video.len() as u64;
    let (mut seek, truth) = seeker_off(pool, video, info, off);
    // every sequence number of the stream, in an order that jumps about
    let t = info.plan().unwrap().total_frames();
    let mut order: Vec<u64> = (0..t).collect();
    let mut x = 0x1234_5678_u32;
    for i in (1..order.len()).rev() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        order.swap(i, x as usize % (i + 1));
    }
    for seq in order {
        let want = truth.get(&seq).cloned().flatten();
        let got = seek.payload(seq).unwrap();
        assert!(
            got == want,
            "{name}: frame {seq} is {:?}, a read from the start gives {:?}",
            got.map(|g| g.len()),
            want.map(|w| w.len())
        );
    }
    (seek.stats().video_frames, total)
}

#[test]
fn every_frame_is_found_as_a_read_from_the_start_finds_it() {
    let (pool, video, info) = video(120);
    let n = video.len();
    let mut cases: Vec<(&str, Video)> = vec![("clean", video.clone())];
    // a piece out of the middle: 40 video frames
    let mut hole = video.clone();
    hole.drain(n / 2..n / 2 + 40);
    cases.push(("hole", hole));
    // 30 to 25 frames a second: every sixth video frame is gone
    cases.push((
        "fps 25",
        video.iter().enumerate().filter(|(i, _)| i % 6 != 5).map(|(_, &f)| f).collect(),
    ));
    // 30 to 15: every second frame
    cases.push(("fps 15", video.iter().step_by(2).copied().collect()));
    cases.push(("no start", video[37..].to_vec()));
    cases.push(("no end", video[..n - 70].to_vec()));
    let mut two = video.clone();
    two.drain(n * 3 / 4..n * 3 / 4 + 25);
    two.drain(20..61);
    cases.push(("two holes", two));
    // a stretch of black frames: their headers are unreadable
    let mut dark = pool.as_ref().clone();
    dark.push(vec![16; dark[0].len()]);
    let black = dark.len() - 1;
    let mut with_dark = video.clone();
    with_dark[n / 3..n / 3 + 45].iter_mut().for_each(|f| *f = black);
    // a variable frame rate: first half untouched, second half at half rate; and the first third shown twice as long
    let mut vfr = video[..n / 2].to_vec();
    vfr.extend(video[n / 2..].iter().step_by(2));
    cases.push(("slow end", vfr));
    let mut stretched: Vec<usize> = video[..n / 3].iter().flat_map(|&f| [f, f]).collect();
    stretched.extend(&video[n / 3..]);
    cases.push(("slow start", stretched));
    for (name, case) in cases {
        let (read, total) = check(name, &pool, case, &info);
        assert!(read < total * 12, "{name}: read {read} video frames of {total}");
    }
    let dark_pool = Rc::new(dark);
    let (read, total) = check("dark", &dark_pool, with_dark, &info);
    assert!(read < total * 12, "dark: read {read} video frames of {total}");
}

#[test]
fn frames_next_to_each_other_cost_one_jump() {
    let (pool, video, info) = video(120);
    let total = video.len() as u64;
    let (mut seek, truth) = seeker(&pool, video, &info);
    for seq in 100..106 {
        assert_eq!(seek.payload(seq).unwrap(), truth[&seq]);
    }
    let after = seek.stats();
    assert_eq!(after.jumps, 1, "{after:?}");
    assert!(after.video_frames < total / 4, "{after:?} of {total}");
    for seq in 100..106 {
        assert_eq!(seek.payload(seq).unwrap(), truth[&seq]);
    }
    assert_eq!(seek.stats(), after, "asking again must not read again");
}

/// `find_head` works out the number of the first body frame from a time (rounded, and for a
/// re-encode at another frame rate or a variable frame rate it can be a frame or three out). A
/// first anchor that is wrong by that much must change nothing: every frame is still found, and
/// the cost stays within the same bound.
#[test]
fn a_first_frame_that_is_a_few_frames_out_harms_nothing() {
    let (pool, video, info) = video(120);
    let n = video.len();
    let mut hole = video.clone();
    hole.drain(n / 2..n / 2 + 40);
    let cases: Vec<(&str, Video)> = vec![
        ("clean", video.clone()),
        ("hole", hole),
        ("fps 25", video.iter().enumerate().filter(|(i, _)| i % 6 != 5).map(|(_, &f)| f).collect()),
    ];
    for off in [-3.0, -1.0, 1.0, 3.0] {
        for (name, case) in &cases {
            let label = format!("{name}, first frame {off:+} out");
            let (read, total) = check_off(&label, &pool, case.clone(), &info, off);
            assert!(read < total * 12, "{label}: read {read} video frames of {total}");
        }
    }
}

/// Frames lost at random, one by one and in runs, 5 to 30 %: what is found is what a read from
/// the start finds, whatever is lost (found by the random loss proof: a video with 28 % lost in
/// runs had a frame called lost that a read from the start gives).
#[test]
fn frames_lost_at_random_are_found_as_a_read_from_the_start_finds_them() {
    let (pool, video, info) = video(120);
    let mut dark = pool.as_ref().clone();
    dark.push(vec![16; dark[0].len()]);
    let black = dark.len() - 1;
    let dark_pool = Rc::new(dark);
    let bodies = video.len() / HOLD as usize;
    let mut x = 0x2468_ace1_u32;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    for case in 0..24 {
        let mut lost = vec![false; bodies];
        let want = bodies * (5 + next() as usize % 26) / 100;
        while lost.iter().filter(|&&l| l).count() < want {
            let run = if case % 2 == 0 { 1 } else { 2 + next() as usize % 6 };
            let at = next() as usize % bodies;
            for flag in lost.iter_mut().skip(at).take(run) {
                *flag = true;
            }
        }
        let mut worn = video.clone();
        for (b, _) in lost.iter().enumerate().filter(|(_, l)| **l) {
            worn[b * HOLD as usize..(b + 1) * HOLD as usize].iter_mut().for_each(|f| *f = black);
        }
        let name = format!("random loss {case}: {want} of {bodies} frames");
        let (read, total) = check(&name, &dark_pool, worn, &info);
        assert!(read < total * 12, "{name}: read {read} video frames of {total}");
    }
}

#[test]
fn a_long_hole_is_looked_for_once() {
    let (pool, video, info) = video(500);
    let hold = HOLD as usize;
    let mut cut = video.clone();
    cut.drain(80 * hold..460 * hold);
    let (mut seek, truth) = seeker(&pool, cut, &info);
    for seq in (80..460).rev() {
        assert!(!truth.contains_key(&seq));
        assert!(seek.payload(seq).unwrap().is_none(), "frame {seq} was cut out");
    }
    let jumps = seek.stats().jumps;
    assert!(jumps <= 12, "{jumps} jumps for one hole");
    for seq in [0, 79, 460, 480] {
        assert_eq!(seek.payload(seq).unwrap(), truth[&seq], "frame {seq}");
    }
}
