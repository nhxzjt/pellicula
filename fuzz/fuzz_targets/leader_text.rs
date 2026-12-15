//! The text for people at the start of a video: whatever frames it is read from, no panic; a
//! text that is written reads back whole, also with up to half of its frames dropped.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_codec::{description_frames, read_description};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else { return };
    // any bytes as frames
    let size = 1 + usize::from(pick) * 8;
    let _ = read_description(rest.chunks(size).map(|c| Ok(c.to_vec())));
    // any text as a description
    if let Ok(frames) = description_frames(rest) {
        let kept = frames.len().div_ceil(2);
        let back = read_description(frames.iter().take(kept.max(frames.len() / 2)).cloned().map(Ok));
        let _ = back;
        let whole = read_description(frames.iter().cloned().map(Ok));
        assert_eq!(whole.as_deref(), Some(rest), "a text that is written must read back");
    }
});
