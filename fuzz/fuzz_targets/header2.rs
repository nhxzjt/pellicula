//! Any 64 bytes with any reliability hints, read as a header of format 2: no panic, and whatever
//! is accepted must encode back to a header that decodes to the same value. The envelope
//! reader (the form the header takes in a frame) must not panic either.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_format::header::ENCODED_LEN;
use pellicula_format::header2::Header2;

fuzz_target!(|data: &[u8]| {
    let Some((bytes, hints)) = data.split_first_chunk::<ENCODED_LEN>() else { return };
    let hints: Vec<usize> = hints.iter().map(|&h| usize::from(h)).collect();
    let _ = Header2::envelope(bytes);
    if let Ok(header) = Header2::decode(bytes, &hints) {
        let again = header.encode().expect("an accepted header must be encodable");
        assert_eq!(Header2::decode(&again, &[]), Ok(header));
    }
});
