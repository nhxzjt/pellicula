//! End-to-end behaviour of the stream encoder and decoder on raw frames.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use pellicula_codec::{
    DecodeError, DecodeStats, EncodeParams, FRAME_LEN, Gap, Layout, StreamDecoder, StreamEncoder,
};

const DATA: usize = 4;
const PARITY: usize = 2;
const GROUP: usize = DATA + PARITY;

fn params(id: u8) -> EncodeParams {
    EncodeParams {
        layout: Layout::from_profile(16).unwrap(),
        group_data: DATA as u8,
        group_parity: PARITY as u8,
        stream_id: [id; 8],
    }
}

fn payload_len() -> usize {
    params(0).layout.payload_len()
}

fn bytes(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn encode(data: &[u8], id: u8) -> Vec<Vec<u8>> {
    let mut encoder = StreamEncoder::new(data, params(id)).unwrap();
    let mut frames = Vec::new();
    while let Some(frame) = encoder.next_frame().unwrap() {
        assert_eq!(frame.len(), FRAME_LEN);
        frames.push(frame);
    }
    frames
}

fn decode<'a>(
    frames: impl IntoIterator<Item = &'a Vec<u8>>,
) -> Result<(Vec<u8>, DecodeStats), DecodeError> {
    let mut decoder = StreamDecoder::new(Vec::new());
    for frame in frames {
        decoder.push_frame(frame)?;
    }
    decoder.finish()
}

#[test]
fn every_length_around_frame_and_group_boundaries_round_trips() {
    let p = payload_len();
    for len in [0, 1, p - 1, p, p + 1, DATA * p - 1, DATA * p, DATA * p + 1, 2 * DATA * p + 5] {
        let data = bytes(len, 7);
        let frames = encode(&data, 1);
        let groups = len.div_ceil(DATA * p).max(1);
        let last = len - (groups - 1) * DATA * p;
        let expected = (groups - 1) * GROUP + last.div_ceil(p).max(1) + PARITY;
        assert_eq!(frames.len(), expected, "frame count for {len} bytes");

        let (out, stats) = decode(&frames).unwrap();
        assert_eq!(out, data, "{len} bytes");
        assert_eq!(stats.bytes, len as u64);
        assert_eq!(stats.good_frames, expected as u64);
        assert_eq!((stats.bad_frames, stats.rebuilt_frames, stats.unreadable_headers), (0, 0, 0));
    }
}

#[test]
fn repeated_frames_count_once() {
    let data = bytes(3 * payload_len(), 3);
    let frames = encode(&data, 1);
    let held: Vec<&Vec<u8>> = frames.iter().flat_map(|f| [f, f, f]).collect();
    let (out, stats) = decode(held).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.video_frames, 3 * frames.len() as u64);
    assert_eq!(stats.good_frames, frames.len() as u64);
}

#[test]
fn any_two_frames_per_group_may_vanish() {
    let data = bytes(2 * DATA * payload_len() + 100, 11);
    let frames = encode(&data, 1);
    assert_eq!(frames.len(), 2 * GROUP + 1 + PARITY);
    // Group 0 loses two data frames, group 1 a data and a parity frame,
    // the short final group its only data frame and one parity frame.
    let dropped = [0, 3, GROUP + 1, GROUP + 5, 2 * GROUP, 2 * GROUP + 2];
    let kept = frames.iter().enumerate().filter(|(i, _)| !dropped.contains(i)).map(|(_, f)| f);
    let (out, stats) = decode(kept).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.rebuilt_frames, 4);
    assert_eq!(stats.worst_group_missing, 2);
}

#[test]
fn three_lost_frames_in_a_group_is_an_error_naming_the_group() {
    let frames = encode(&bytes(2 * DATA * payload_len() + 100, 5), 1);
    let dropped = [GROUP, GROUP + 1, GROUP + 4];
    let kept = frames.iter().enumerate().filter(|(i, _)| !dropped.contains(i)).map(|(_, f)| f);
    assert!(matches!(decode(kept), Err(DecodeError::GroupLost { group: 1, .. })));
}

#[test]
fn a_missing_whole_group_is_an_error() {
    let frames = encode(&bytes(2 * DATA * payload_len() + 100, 5), 1);
    let kept = frames.iter().enumerate().filter(|(i, _)| !(GROUP..2 * GROUP).contains(i));
    assert!(matches!(decode(kept.map(|(_, f)| f)), Err(DecodeError::GroupLost { group: 1, .. })));
}

#[test]
fn a_video_cut_short_is_an_error() {
    let frames = encode(&bytes(2 * DATA * payload_len() + 100, 5), 1);
    assert!(matches!(decode(&frames[..2 * GROUP]), Err(DecodeError::Truncated)));
    assert!(matches!(decode(&frames[..GROUP + 2]), Err(DecodeError::Truncated)));
}

#[test]
fn pictures_without_data_are_reported() {
    assert!(matches!(decode([]), Err(DecodeError::NoStream)));
    let blank = vec![16u8; FRAME_LEN];
    assert!(matches!(decode([&blank, &blank]), Err(DecodeError::NoStream)));
    let mut decoder = StreamDecoder::new(Vec::new());
    assert!(matches!(decoder.push_frame(&[0; 100]), Err(DecodeError::WrongFrameSize)));
}

#[test]
fn frames_of_another_stream_are_ignored() {
    let data = bytes(DATA * payload_len() + 9, 21);
    let ours = encode(&data, 1);
    let theirs = encode(&bytes(DATA * payload_len() + 9, 22), 2);
    let mixed: Vec<&Vec<u8>> = ours.iter().zip(&theirs).flat_map(|(a, b)| [a, b]).collect();
    let (out, stats) = decode(mixed).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.foreign_frames, theirs.len() as u64);
}

#[test]
fn frames_after_the_end_are_ignored() {
    let data = bytes(100, 1);
    let mut frames = encode(&data, 1);
    frames.extend(encode(&bytes(100, 2), 1)); // same id, a second stream appended
    assert_eq!(decode(&frames).unwrap().0, data);
}

#[test]
fn heavy_pixel_noise_is_tolerated() {
    let data = bytes(2 * payload_len(), 9);
    let mut noise = bytes(FRAME_LEN, 99);
    let frames: Vec<Vec<u8>> = encode(&data, 1)
        .into_iter()
        .map(|frame| {
            noise.rotate_left(7919);
            // Up to +-64 on every pixel, against a 208-level swing.
            frame
                .iter()
                .zip(&noise)
                .map(|(&p, &n)| p.saturating_add(n / 2).saturating_sub(64))
                .collect()
        })
        .collect();
    let (out, stats) = decode(&frames).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.bad_frames, 0);
}

#[test]
fn a_destroyed_frame_body_is_rebuilt_from_parity() {
    let data = bytes(DATA * payload_len(), 13);
    let mut frames = encode(&data, 1);
    // Keep the header bands, grey out everything between them.
    let band = 24 * 1920;
    frames[1][band..FRAME_LEN - band].fill(128);
    let (out, stats) = decode(&frames).unwrap();
    assert_eq!(out, data);
    assert_eq!((stats.bad_frames, stats.rebuilt_frames), (1, 1));
}

/// A simple deterministic generator for the fault tests.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn a_burst_of_lost_frames_up_to_the_parity_in_every_group_is_survived() {
    let data = bytes(5 * DATA * payload_len() + 7, 21);
    let frames = encode(&data, 2);
    // Every group loses PARITY frames in a row, at a different place each time.
    let mut dropped = Vec::new();
    for (group, start) in (0..frames.len()).step_by(GROUP).enumerate() {
        let size = GROUP.min(frames.len() - start);
        let first = start + group % size.saturating_sub(PARITY - 1).max(1);
        dropped.extend(first..(first + PARITY).min(start + size));
    }
    let kept = frames.iter().enumerate().filter(|(i, _)| !dropped.contains(i)).map(|(_, f)| f);
    let (out, stats) = decode(kept).unwrap();
    assert_eq!(out, data);
    assert!(stats.rebuilt_frames > 0);
}

#[test]
fn frames_in_any_order_and_repeated_any_number_of_times_decode_the_same() {
    let data = bytes(4 * DATA * payload_len() + 33, 22);
    let frames = encode(&data, 3);
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..4 {
        // Shuffle inside windows of three, so that a frame comes at most two
        // places late, then repeat some frames up to three times. A frame
        // that comes after the next group has begun is dropped, which the
        // parity of its own group covers.
        let mut order: Vec<usize> = (0..frames.len()).collect();
        for window in order.chunks_mut(3) {
            for i in (1..window.len()).rev() {
                window.swap(i, rng.below(i + 1));
            }
        }
        let mut played = Vec::new();
        for &i in &order {
            for _ in 0..=rng.below(3) {
                played.push(&frames[i]);
            }
        }
        let (out, _) = decode(played).unwrap();
        assert_eq!(out, data);
    }
}

#[test]
fn a_frame_rate_change_that_repeats_or_drops_frames_changes_nothing() {
    let data = bytes(6 * DATA * payload_len() + 5, 23);
    let frames = encode(&data, 4);
    // 30 -> 25 fps drops one frame in six; 25 -> 30 repeats one in five;
    // 60 -> 30 keeps every second one of a stream shown twice (hold 2).
    let drop_every_sixth: Vec<_> =
        frames.iter().enumerate().filter(|(i, _)| i % 6 != 5).map(|(_, f)| f).collect();
    // Dropping every sixth data-or-parity frame loses at most one per group.
    let (out, _) = decode(drop_every_sixth).unwrap();
    assert_eq!(out, data);
    let repeat_every_fifth: Vec<_> =
        frames.iter().enumerate().flat_map(|(i, f)| vec![f; 1 + usize::from(i % 5 == 4)]).collect();
    assert_eq!(decode(repeat_every_fifth).unwrap().0, data);
    let held_twice: Vec<_> = frames.iter().flat_map(|f| [f, f]).collect();
    let halved: Vec<_> = held_twice.iter().step_by(2).copied().collect();
    assert_eq!(decode(halved).unwrap().0, data);
}

#[test]
fn damaged_frames_never_panic_or_hang_and_never_return_wrong_bytes() {
    let data = bytes(3 * DATA * payload_len() + 9, 24);
    let frames = encode(&data, 5);
    let mut rng = Rng(0xDEAD_BEEF_0BAD_F00D);
    let started = std::time::Instant::now();
    for round in 0..40 {
        let mut damaged: Vec<Vec<u8>> = frames.clone();
        for frame in &mut damaged {
            match rng.below(5) {
                // Noise over a stretch of pixels.
                0 => {
                    let at = rng.below(FRAME_LEN - 5000);
                    for p in &mut frame[at..at + 5000] {
                        *p = rng.next() as u8;
                    }
                }
                // A whole frame of grey, or of one random value.
                1 => frame.fill(rng.next() as u8),
                // A few flipped pixels.
                2 => {
                    for _ in 0..50 {
                        let at = rng.below(FRAME_LEN);
                        frame[at] = !frame[at];
                    }
                }
                _ => {}
            }
        }
        if round % 4 == 3 {
            damaged.truncate(rng.below(damaged.len()));
        }
        let mut decoder = StreamDecoder::new(Vec::new());
        let mut failed = false;
        for frame in &damaged {
            failed |= decoder.push_frame(frame).is_err();
        }
        if !failed {
            if let Ok((out, _)) = decoder.finish() {
                assert_eq!(out, data, "round {round}: wrong bytes accepted");
            }
        }
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(120), "{:?}", started.elapsed());
}

#[test]
fn gaps_say_where_in_the_video_frames_are_missing_and_whether_they_came_back() {
    let data = bytes(3 * DATA * payload_len(), 11);
    let mut frames = encode(&data, 1);
    frames.remove(GROUP + 2);
    frames[1] = vec![0; FRAME_LEN];
    let mut decoder = StreamDecoder::new(Vec::new());
    let mut gaps = Vec::new();
    for frame in &frames {
        decoder.push_frame(frame).unwrap();
        gaps.extend(decoder.take_gaps());
    }
    decoder.close().unwrap();
    gaps.extend(decoder.take_gaps());
    let at = u64::try_from(GROUP + 2).unwrap();
    assert_eq!(
        gaps,
        [Gap { at: 1, missing: 1, is_lost: false }, Gap { at, missing: 1, is_lost: false }]
    );
    assert_eq!(decoder.finish().unwrap().0, data);

    let mut frames = encode(&data, 1);
    frames.drain(1..4);
    let mut decoder = StreamDecoder::new(Vec::new());
    let ended =
        frames.iter().try_for_each(|f| decoder.push_frame(f)).and_then(|()| decoder.close());
    assert!(matches!(ended, Err(DecodeError::GroupLost { group: 0, .. })));
    assert_eq!(decoder.take_gaps(), [Gap { at: 1, missing: 3, is_lost: true }]);
}
