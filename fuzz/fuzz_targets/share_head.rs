#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula::places::Head;
use sha2::{Digest, Sha256};

const HEAD: usize = 4096;
const PAGE: usize = 3072;
const SUM: usize = 32;

fuzz_target!(|data: &[u8]| {
    let _ = Head::parse(data);
    let mut bytes = vec![b' '; PAGE];
    bytes.extend_from_slice(b"PLSHARE1");
    bytes.extend(data.iter().take(HEAD - PAGE - SUM - 8));
    bytes.resize(HEAD - SUM, 0);
    let sum = Sha256::digest(&bytes[PAGE..]);
    bytes.extend_from_slice(&sum);
    if let Some(head) = Head::parse(&bytes) {
        assert!(head.need >= 1 && head.need < head.total && head.share < head.total);
        assert!(head.file_len() > 2 * 4096);
        assert_eq!(head.name().len(), 8);
        assert!(!head.day().is_empty());
    }
});
