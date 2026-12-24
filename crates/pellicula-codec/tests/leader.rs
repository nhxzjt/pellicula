//! The description of the format in the leader: what is drawn is what was meant, and it is read
//! back even when frames are lost.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use pellicula_codec::{FORMAT_CARD, MAX_CARD, description_frames, read_description};
use pellicula_format::crc::crc32c;
use pellicula_format::header2::Kind;

/// The revision of the text this program writes: its length and its CRC-32C. A change of the
/// text is a new revision (the number in its first line), and these two move with it.
const REVISION_LEN: usize = 13_117;
const REVISION_CRC: u32 = 0xff24_ca61;

#[test]
fn the_text_is_the_revision_this_program_knows() {
    assert!(FORMAT_CARD.len() <= MAX_CARD);
    assert!(std::str::from_utf8(FORMAT_CARD).is_ok(), "the description is UTF-8");
    assert!(FORMAT_CARD.starts_with(b"PELLICULA FORMAT 2: THE FORMAT CARD, REVISION 1\n"));
    assert!(FORMAT_CARD.ends_with(b"\nEND\n"));
    assert_eq!((FORMAT_CARD.len(), crc32c(FORMAT_CARD)), (REVISION_LEN, REVISION_CRC));
}

#[test]
fn the_description_is_drawn_and_read_back_whole() {
    let frames = description_frames(FORMAT_CARD).unwrap();
    let k = FORMAT_CARD.len().div_ceil(665);
    assert_eq!(frames.len(), 2 * k, "k data frames and as many parity frames");
    let back = read_description(frames.iter().cloned().map(Ok)).unwrap();
    assert_eq!(back, FORMAT_CARD);
    // shown three video frames each, as the leader does
    let held: Vec<_> = frames.iter().flat_map(|f| std::iter::repeat_n(f.clone(), 3)).collect();
    assert_eq!(read_description(held.into_iter().map(Ok)).unwrap(), FORMAT_CARD);
}

#[test]
fn half_of_the_frames_may_be_lost() {
    let frames = description_frames(FORMAT_CARD).unwrap();
    let k = frames.len() / 2;
    // every second frame gone: k frames left of 2k, data and parity mixed
    let kept = frames.iter().enumerate().filter(|(i, _)| i % 2 == 1).map(|(_, f)| f);
    assert_eq!(read_description(kept.cloned().map(Ok)).unwrap(), FORMAT_CARD);
    // one frame too many gone: nothing is claimed
    let few: Vec<_> = frames.iter().skip(k + 1).cloned().map(Ok).collect();
    assert!(read_description(few.into_iter()).is_none());
}

#[test]
fn the_frames_are_leader_frames_that_a_stream_reader_passes_over() {
    use pellicula_codec::{Layout, StreamInfo, VideoSource, probe_head};
    let frames = description_frames(&FORMAT_CARD[..3000]).unwrap();
    assert!(probe_head(frames.iter().cloned().map(Ok)).is_none(), "no body frame in a leader");
    let info = StreamInfo {
        layout: Layout::from_profile(16).unwrap(),
        stream_id: [7; 8],
        k: 10,
        m: 6,
        depth: 7,
        hold: 3,
        stream_len: 0,
        copy: Vec::new(),
    };
    let mut source = VideoSource::new(frames.iter().cloned().map(Ok), info);
    assert!(source.next_body().unwrap().is_none());
    assert_eq!(source.stats().foreign, u64::try_from(frames.len()).unwrap());
    let _ = Kind::Leader;
}

#[test]
fn text_that_cannot_be_drawn_is_refused() {
    assert!(description_frames(b"").is_err());
    assert!(description_frames(&vec![b'x'; MAX_CARD + 1]).is_err());
}
