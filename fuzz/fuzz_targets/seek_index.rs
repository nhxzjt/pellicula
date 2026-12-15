//! The seeking reader over a video of arbitrary pictures and arbitrary anchors: whatever the
//! video holds, asking for body frames answers (a frame or nothing) without a panic or an
//! endless read.
#![no_main]

use std::io;

use libfuzzer_sys::fuzz_target;
use pellicula_codec::StreamInfo;
use pellicula_codec::{Anchor, BodySource, Layout, SeekSource, VideoAt};

struct Pictures<'a>(&'a [u8]);

impl VideoAt for Pictures<'_> {
    type Frames = std::vec::IntoIter<io::Result<Vec<u8>>>;
    fn open_at(&mut self, start: f64) -> io::Result<Self::Frames> {
        if !start.is_finite() || start < 0.0 {
            return Err(io::Error::other("bad start"));
        }
        let size = 1920 * 1080;
        let n = (self.0.len() / 64).min(6);
        let frames: Vec<_> = (0..n)
            .map(|i| Ok(self.0.iter().copied().cycle().skip(i * 17).take(size).collect::<Vec<u8>>()))
            .collect();
        Ok(frames.into_iter())
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_first_chunk::<24>() else { return };
    let f = |i: usize| f64::from_le_bytes(head[i * 8..i * 8 + 8].try_into().unwrap());
    let layout = Layout::from_profile(4).unwrap();
    let info = StreamInfo {
        layout,
        stream_id: [0; 8],
        k: head[0] % 32 + 1,
        m: head[1] % 8,
        depth: [1, 7, 11, 13][usize::from(head[2] % 4)],
        hold: head[3] % 4 + 1,
        stream_len: u64::from(head[4]) * 4096,
        copy: Vec::new(),
    };
    let (t1, t2) = (f(0).abs().min(1e6), f(1).abs().min(1e6));
    let first = Anchor { time: t1, seq: u64::from(head[5]) };
    let last = Anchor { time: t2, seq: u64::from(head[6]) + u64::from(head[7]) };
    let mut source = SeekSource::new(Pictures(rest), info, first, last, f(2).abs().min(1e3), t2.max(t1) + 1.0);
    for b in rest.iter().take(8) {
        let _ = source.payload(u64::from(*b));
    }
});
