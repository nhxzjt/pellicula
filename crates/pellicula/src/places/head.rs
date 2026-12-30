use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use sha2::{Digest, Sha256};

pub const MAX_SHARES: usize = 32;
pub(super) const HEAD: usize = 4096;
pub(super) const BLOCK: u32 = 1 << 20;
pub(super) const HASH: usize = 32;
const PAGE: usize = 3072;
const MAGIC: &[u8; 8] = b"PLSHARE1";
const MAX_KEY: usize = 512;
const BLOCKS: std::ops::RangeInclusive<u32> = 1 << 12..=1 << 22;

pub(super) type Hash = [u8; HASH];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub id: [u8; 16],
    pub share: usize,
    pub need: usize,
    pub total: usize,
    pub block: u32,
    pub sealed: u64,
    pub made: u64,
    pub key_part: Vec<u8>,
}

pub(super) fn hash(parts: &[&[u8]]) -> Hash {
    let mut state = Sha256::new();
    for part in parts {
        state.update(part);
    }
    state.finalize().into()
}

pub(super) fn day(made: u64) -> String {
    let days = made / 86_400 + 719_468;
    let era = days / 146_097;
    let of_era = days % 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

impl Head {
    #[must_use]
    pub fn name(&self) -> String {
        self.id[..4].iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
    }

    #[must_use]
    pub fn day(&self) -> String {
        day(self.made)
    }

    #[must_use]
    pub fn key_in_shares(&self) -> bool {
        !self.key_part.is_empty()
    }

    pub(super) fn file_name(&self) -> String {
        format!("pellicula-{}-{}of{}.{}", self.name(), self.share + 1, self.total, super::EXTENSION)
    }

    pub(super) fn same_archive(&self, other: &Self) -> bool {
        self.id == other.id
            && self.need == other.need
            && self.total == other.total
            && self.block == other.block
            && self.sealed == other.sealed
            && self.key_part.len() == other.key_part.len()
    }

    pub(super) fn stripe_bytes(&self) -> u64 {
        u64::from(self.block) * big(self.need)
    }

    pub(super) fn stripes(&self) -> u64 {
        self.sealed.div_ceil(self.stripe_bytes())
    }

    pub(super) fn record(&self) -> u64 {
        u64::from(self.block) + big((self.total + 1) * HASH)
    }

    pub(super) fn block_len(&self, stripe: u64) -> usize {
        let left = self.sealed.saturating_sub(stripe * self.stripe_bytes());
        let len = left.div_ceil(big(self.need)).min(u64::from(self.block));
        usize::try_from(len).unwrap_or(0)
    }

    pub(super) fn offset(&self, stripe: u64) -> u64 {
        big(HEAD) + stripe * self.record()
    }

    #[must_use]
    pub fn file_len(&self) -> u64 {
        let last = self.stripes() - 1;
        self.offset(last) + big(self.block_len(last)) + big((self.total + 1) * HASH) + big(HEAD)
    }

    fn page(&self) -> Vec<u8> {
        let key = if self.key_in_shares() {
            "No password is needed: the key is cut into the shares as well, and that\r\n\
             many of them put it together. Fewer show nothing."
        } else {
            "The password or key file that was chosen when it was made is needed too."
        };
        let mut text = format!(
            "Pellicula share {} of {}, archive {}, made on {}.\r\n\r\n\
             This file is one part of a locked archive that was cut over {} places. Any {} of\r\n\
             the {} parts bring all the files back, whichever they are. This one alone\r\n\
             opens nothing, and shows nothing but this page.\r\n\r\n\
             {key}\r\n\r\n\
             To get the files back, put {} parts where this computer can read them, get\r\n\
             the free program Pellicula from https://github.com/nhxzjt/pellicula and type:\r\n\r\n    \
             pellicula gather FOLDER-OF-ONE-PART FOLDER-OF-ANOTHER ... NEW-FOLDER\r\n\r\n\
             How it is built, for a day without that program: 4096 bytes of page and header,\r\n\
             then records, then the page and header again. Header, from byte 3072, numbers big\r\n\
             endian: \"PLSHARE1\", 16 bytes name, share (from 0), parts needed K, parts made N, 0,\r\n\
             block size B (4 bytes), length L of the locked data (8), seconds since 1970 (8), \r\n\
             length of the key part (2), the key part; its SHA-256 in the last 32 bytes. Record\r\n\
             number s: one block; the SHA-256 of the blocks number s of all N shares; the SHA-256\r\n\
             of the name, s (8 bytes) and those N sums. The locked data is cut into stretches of\r\n\
             K x B bytes, each into K equal blocks (the last stretch into shorter ones, filled\r\n\
             up with zeros): these are shares 0 to K-1. Share i from K on is the sum over j of\r\n\
             ((K xor j) / (i xor j)) x block j, in the field of 256 elements with the\r\n\
             polynomial 0x11D. The locked data is a file in the age format, age-encryption.org.\r\n\
             A key part is a Shamir share at the point i + 1, same field, of the age key as text.\r\n",
            self.share + 1,
            self.total,
            self.name(),
            self.day(),
            self.total,
            self.need,
            self.total,
            self.need,
        )
        .into_bytes();
        text.resize(PAGE, b' ');
        text
    }

    pub(super) fn to_bytes(&self) -> Vec<u8> {
        let small = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
        let mut out = self.page();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&[small(self.share), small(self.need), small(self.total), 0]);
        out.extend_from_slice(&self.block.to_be_bytes());
        out.extend_from_slice(&self.sealed.to_be_bytes());
        out.extend_from_slice(&self.made.to_be_bytes());
        out.extend_from_slice(&u16::try_from(self.key_part.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(&self.key_part);
        out.resize(HEAD - HASH, 0);
        let sum = hash(&[&out[PAGE..]]);
        out.extend_from_slice(&sum);
        out
    }

    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.get(..HEAD)?;
        let (body, sum) = bytes.get(PAGE..)?.split_at_checked(HEAD - PAGE - HASH)?;
        if hash(&[body]) != *sum {
            return None;
        }
        let mut left = body.strip_prefix(MAGIC)?;
        let mut take = |n: usize| {
            let (part, rest) = left.split_at_checked(n)?;
            left = rest;
            Some(part)
        };
        let id = take(16)?.try_into().ok()?;
        let (share, need, total) = match *take(4)? {
            [share, need, total, 0] => (usize::from(share), usize::from(need), usize::from(total)),
            _ => return None,
        };
        let block = u32::from_be_bytes(take(4)?.try_into().ok()?);
        let sealed = u64::from_be_bytes(take(8)?.try_into().ok()?);
        let made = u64::from_be_bytes(take(8)?.try_into().ok()?);
        let key_len = usize::from(u16::from_be_bytes(take(2)?.try_into().ok()?));
        let sound = need >= 1
            && need < total
            && total <= MAX_SHARES
            && share < total
            && BLOCKS.contains(&block)
            && (1..=1 << 50).contains(&sealed)
            && made < 1 << 40
            && key_len <= MAX_KEY;
        if !sound {
            return None;
        }
        let key_part = take(key_len)?.to_vec();
        Some(Self { id, share, need, total, block, sealed, made, key_part })
    }
}

pub(super) fn big(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

pub(super) fn read(path: &Path) -> io::Result<Option<Head>> {
    let mut file = File::open(path)?;
    let len = file.seek(SeekFrom::End(0))?;
    let mut bytes = vec![0; HEAD];
    for at in [0, len.saturating_sub(big(HEAD))] {
        file.seek(SeekFrom::Start(at))?;
        let whole = file.read_exact(&mut bytes).is_ok();
        if let Some(head) = whole.then(|| Head::parse(&bytes)).flatten() {
            return Ok(Some(head));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head() -> Head {
        Head {
            id: *b"0123456789abcdef",
            share: 2,
            need: 3,
            total: 5,
            block: BLOCK,
            sealed: 10_000_000,
            made: 1_798_588_800,
            key_part: vec![9; 75],
        }
    }

    #[test]
    fn a_header_comes_back_and_no_changed_byte_is_believed() {
        let bytes = head().to_bytes();
        assert_eq!(bytes.len(), HEAD);
        assert_eq!(Head::parse(&bytes), Some(head()));
        for at in (PAGE..HEAD).step_by(7) {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            assert_eq!(Head::parse(&changed), None, "byte {at}");
        }
    }

    #[test]
    fn impossible_headers_are_refused_even_with_a_right_sum() {
        let wrong: [fn(&mut Head); 8] = [
            |h| h.need = 0,
            |h| h.need = 5,
            |h| h.share = 5,
            |h| h.total = 33,
            |h| h.block = 0,
            |h| h.block = 1 << 30,
            |h| h.sealed = 0,
            |h| h.sealed = u64::MAX,
        ];
        for change in wrong {
            let mut h = head();
            change(&mut h);
            assert_eq!(Head::parse(&h.to_bytes()), None, "{h:?}");
        }
    }

    #[test]
    fn the_page_fits_and_reads_as_plain_text() {
        for need in [1, 30] {
            for key_part in [Vec::new(), vec![1; 75]] {
                let h = Head { need, total: 32, share: 31, key_part, ..head() };
                let page = h.page();
                assert_eq!(page.len(), PAGE);
                assert_eq!(page.last(), Some(&b' '), "the page is cut off");
                assert!(page.iter().all(|&b| b.is_ascii_graphic() || b" \r\n".contains(&b)));
            }
        }
    }

    #[test]
    fn days_are_right() {
        for (seconds, expected) in [
            (0, "1970-01-01"),
            (951_782_400, "2000-02-29"),
            (1_798_588_800, "2026-12-30"),
            (4_107_542_400, "2100-03-01"),
        ] {
            assert_eq!(day(seconds), expected);
        }
    }

    #[test]
    fn lengths_add_up() {
        for sealed in [1, 2, 3, 4, 3 << 20, (3 << 20) + 1, 10_000_000] {
            let h = Head { sealed, ..head() };
            let held: u64 = (0..h.stripes()).map(|s| big(h.block_len(s)) * 3).sum();
            assert!((sealed..sealed + 3).contains(&held), "{sealed}: {held}");
        }
    }
}
