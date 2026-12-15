//! Any bytes as the container of format 2: the head, the trailer and the table are read or
//! refused, nothing is allocated by what they claim, and each entry the table gives is checked.
#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use pellicula_archive::container2::Index;

fuzz_target!(|data: &[u8]| {
    let total = data.len() as u64;
    for with_head in [true, false] {
        let mut r = Cursor::new(data);
        let index = if with_head {
            Index::open(&mut r, total, None)
        } else {
            Index::open_without_head(&mut r, total)
        };
        if let Ok(index) = index {
            let mut seen = 0u64;
            let _ = index.entries(&mut r, |_| {
                seen += 1;
                Ok(())
            });
        }
    }
});
