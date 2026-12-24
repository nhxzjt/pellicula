//! The format 2 container: write, read, and refuse what it must.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::as_conversions
)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use pellicula_archive::ArchiveError;
use pellicula_archive::container2::{
    self, Index, Meta, extra_bytes, padded_len, trailer_in_last_chunk,
};

const ID: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("pellicula-c2-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn noise(n: usize) -> Vec<u8> {
    let mut x = 0x1234_5678u32;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

fn tree(root: &Path) {
    let dir = root.join("album");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("text.txt"), b"hello hello hello hello\n".repeat(500)).unwrap();
    fs::write(dir.join("noise.bin"), noise(100_000)).unwrap();
    fs::write(dir.join("empty"), b"").unwrap();
    fs::write(dir.join("sub").join("b.txt"), b"second").unwrap();
    let old = fs::File::options().write(true).open(dir.join("text.txt")).unwrap();
    old.set_modified(UNIX_EPOCH + Duration::from_secs(1_500_000_000)).unwrap();
}

fn make(root: &Path, times: bool) -> Vec<u8> {
    let plan = container2::plan(&root.join("album"), times).unwrap();
    let mut out = Vec::new();
    container2::write(&plan, ID, &mut out).unwrap();
    out
}

#[test]
fn round_trips_with_times_and_checks_every_part() {
    let t = Tmp::new("round");
    tree(&t.0);
    let bytes = make(&t.0, true);
    assert!(trailer_in_last_chunk(bytes.len() as u64));
    assert_eq!(bytes.len() as u64, padded_len(bytes.len() as u64));
    let out = t.0.join("out");
    let s = container2::unpack(&bytes[..], Some(&out), u64::MAX, Some(ID), |_, _| {}).unwrap();
    assert_eq!((s.files, s.dirs), (4, 2));
    assert_eq!(
        fs::read(out.join("album/text.txt")).unwrap(),
        b"hello hello hello hello\n".repeat(500)
    );
    assert_eq!(fs::read(out.join("album/noise.bin")).unwrap(), noise(100_000));
    assert_eq!(fs::read(out.join("album/sub/b.txt")).unwrap(), b"second");
    let when = fs::metadata(out.join("album/text.txt")).unwrap().modified().unwrap();
    assert_eq!(when, UNIX_EPOCH + Duration::from_secs(1_500_000_000));
    // the stream id must match
    let again = t.0.join("again");
    assert!(
        container2::unpack(&bytes[..], Some(&again), u64::MAX, Some([9; 8]), |_, _| {}).is_err()
    );
}

#[test]
fn no_times_leaves_them_out_and_restore_still_works() {
    let t = Tmp::new("notimes");
    tree(&t.0);
    let with = make(&t.0, true);
    let without = make(&t.0, false);
    assert!(without.len() <= with.len());
    container2::unpack(&without[..], Some(&t.0.join("out")), u64::MAX, None, |_, _| {}).unwrap();
    let mut idx = Cursor::new(without.clone());
    let index = Index::open(&mut idx, without.len() as u64, Some(ID)).unwrap();
    index
        .entries(&mut idx, |e| {
            assert_eq!(e.meta.mtime, None);
            Ok(())
        })
        .unwrap();
}

#[test]
fn lists_and_extracts_one_file_through_the_table() {
    let t = Tmp::new("one");
    tree(&t.0);
    let bytes = make(&t.0, true);
    let total = bytes.len() as u64;
    let mut r = Cursor::new(bytes);
    let index = Index::open(&mut r, total, Some(ID)).unwrap();
    let mut found = None;
    let mut names = Vec::new();
    let n = index
        .entries(&mut r, |e| {
            names.push(e.path.clone());
            if e.path == "album/noise.bin" {
                found = Some(e);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(n, 6);
    assert_eq!(
        names,
        [
            "album",
            "album/empty",
            "album/noise.bin",
            "album/sub",
            "album/sub/b.txt",
            "album/text.txt"
        ]
    );
    let target = t.0.join("one.bin");
    index.extract(&mut r, &found.unwrap(), &target).unwrap();
    assert_eq!(fs::read(target).unwrap(), noise(100_000));
}

#[test]
fn the_padding_rule_keeps_the_trailer_in_the_last_chunk_for_every_length() {
    for len in 1..(1u64 << 26) {
        let padded = padded_len(len);
        assert!(padded >= len);
        assert!(trailer_in_last_chunk(padded), "length {len} pads to {padded}");
    }
    // a hand-made container whose last chunk would hold fewer than 16 bytes is refused
    assert!(!trailer_in_last_chunk(65_536 + 15));
    assert!(trailer_in_last_chunk(65_536 + 16));
    assert!(trailer_in_last_chunk(65_536));
}

/// Assemble a container by hand: entries are (path, extra bytes without the length prefix).
fn assemble(entries: &[(&str, &[u8])], count_claim: Option<u32>) -> Vec<u8> {
    let mut out = b"PLC2\0\0\0\0".to_vec();
    out.extend_from_slice(&ID);
    let mut toc = b"PLT2".to_vec();
    toc.extend_from_slice(&count_claim.unwrap_or(entries.len() as u32).to_be_bytes());
    for (path, items) in entries {
        let offset = out.len() as u64;
        let mut extra = (items.len() as u16).to_be_bytes().to_vec();
        extra.extend_from_slice(items);
        out.push(2);
        out.push(0);
        out.extend_from_slice(&(path.len() as u16).to_be_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&extra);
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&0u64.to_be_bytes());
        toc.extend_from_slice(&[2, 0]);
        toc.extend_from_slice(&(path.len() as u16).to_be_bytes());
        toc.extend_from_slice(path.as_bytes());
        toc.extend_from_slice(&extra);
        toc.extend_from_slice(&0u64.to_be_bytes());
        toc.extend_from_slice(&0u64.to_be_bytes());
        toc.extend_from_slice(&offset.to_be_bytes());
    }
    let toc_offset = out.len() as u64;
    out.extend_from_slice(&toc);
    let total = out.len() as u64 + 16;
    out.resize(out.len() + (padded_len(total) - total) as usize, 0);
    out.extend_from_slice(b"PLE2");
    out.extend_from_slice(&toc_offset.to_be_bytes());
    out.extend_from_slice(&(toc.len() as u32).to_be_bytes());
    out
}

fn open_list(bytes: &[u8]) -> Result<u64, ArchiveError> {
    let mut r = Cursor::new(bytes.to_vec());
    let index = Index::open(&mut r, bytes.len() as u64, Some(ID))?;
    index.entries(&mut r, |_| Ok(()))
}

#[test]
fn unknown_extra_types_are_skipped_below_128_and_refused_from_128() {
    let time = [1u8, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5];
    assert_eq!(open_list(&assemble(&[("a", &time)], None)).unwrap(), 1);
    let mut with_unknown = time.to_vec();
    with_unknown.extend_from_slice(&[77, 0, 2, 0xAA, 0xBB]); // an unknown hint after the time
    assert_eq!(open_list(&assemble(&[("a", &with_unknown)], None)).unwrap(), 1);
    let mut newer = time.to_vec();
    newer.extend_from_slice(&[130, 0, 0]);
    assert!(matches!(open_list(&assemble(&[("a", &newer)], None)), Err(ArchiveError::Newer)));
    // out of order, repeated, wrong length, executable with a value
    for bad in [
        &[2u8, 0, 0, 1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5][..],
        &[1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5, 1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5],
        &[1, 0, 4, 0, 0, 0, 5],
        &[2, 0, 1, 7],
    ] {
        assert!(
            matches!(open_list(&assemble(&[("a", bad)], None)), Err(ArchiveError::Malformed(_))),
            "{bad:?}"
        );
    }
    // an extra over 4 KiB
    let big = vec![77u8; 0]
        .into_iter()
        .chain([77u8, 0x10, 0x01])
        .chain(vec![0u8; 0x1001])
        .collect::<Vec<u8>>();
    assert!(open_list(&assemble(&[("a", &big)], None)).is_err());
}

#[test]
fn hostile_tables_are_refused_before_anything_is_allocated_by_their_claims() {
    // a table that claims 4 billion entries
    assert!(matches!(
        open_list(&assemble(&[("a", &[])], Some(u32::MAX))),
        Err(ArchiveError::TooManyEntries)
    ));
    // a count that does not match the length
    assert!(open_list(&assemble(&[("a", &[]), ("b", &[])], Some(5))).is_err());
    // a trailer that points outside
    let mut bytes = assemble(&[("a", &[])], None);
    let n = bytes.len();
    bytes[n - 12..n - 4].copy_from_slice(&u64::MAX.to_be_bytes());
    assert!(open_list(&bytes).is_err());
    // nothing but a head
    assert!(open_list(b"PLC2\0\0\0\0\x01\x02\x03\x04\x05\x06\x07\x08").is_err());
    // duplicate paths ignoring case, a path with '..'
    assert!(matches!(
        open_list(&assemble(&[("a", &[]), ("A", &[])], None)),
        Err(ArchiveError::Duplicate(_))
    ));
    assert!(open_list(&assemble(&[("..", &[])], None)).is_err());
}

#[test]
fn a_file_that_claims_every_byte_there_can_be_is_refused_not_added_up() {
    let whole = assemble(&[("a", &[])], None);
    let n = whole.len();
    let toc_offset = u64::from_be_bytes(whole[n - 12..n - 4].try_into().unwrap()) as usize;
    let toc_len = u32::from_be_bytes(whole[n - 4..].try_into().unwrap()) as usize;
    let stored = toc_offset + toc_len - 16;
    for claim in [u64::MAX, u64::MAX - 8, u64::MAX / 2] {
        let mut bytes = whole.clone();
        bytes[stored..stored + 8].copy_from_slice(&claim.to_be_bytes());
        assert!(matches!(open_list(&bytes), Err(ArchiveError::Malformed(_))), "{claim}");
    }
}

#[test]
fn damage_to_a_whole_container_is_refused_not_trusted() {
    let t = Tmp::new("tamper");
    tree(&t.0);
    let good = make(&t.0, true);
    // flip one byte at a spread of places: every result is an error or the same files, never a panic
    for (n, at) in (0..good.len()).step_by(good.len() / 97 + 1).enumerate() {
        let mut bytes = good.clone();
        bytes[at] ^= 0x55;
        let dest = t.0.join(format!("t{n}"));
        let _ = container2::unpack(&bytes[..], Some(&dest), u64::MAX, Some(ID), |_, _| {});
    }
    // nonzero padding, data after the trailer, a changed table
    let mut bytes = good.clone();
    let end = bytes.len();
    let toc_len = u32::from_be_bytes(bytes[end - 4..].try_into().unwrap()) as usize;
    let toc_off = u64::from_be_bytes(bytes[end - 12..end - 4].try_into().unwrap()) as usize;
    let pad_at = toc_off + toc_len;
    if pad_at + 16 < end {
        bytes[pad_at] = 1;
        assert!(
            container2::unpack(&bytes[..], Some(&t.0.join("p1")), u64::MAX, Some(ID), |_, _| {})
                .is_err()
        );
    }
    let mut bytes = good.clone();
    bytes.push(0);
    assert!(
        container2::unpack(&bytes[..], Some(&t.0.join("p2")), u64::MAX, Some(ID), |_, _| {})
            .is_err()
    );
    let mut bytes = good;
    bytes[toc_off + 12] ^= 0xFF;
    assert!(
        container2::unpack(&bytes[..], Some(&t.0.join("p3")), u64::MAX, Some(ID), |_, _| {})
            .is_err()
    );
}

#[test]
fn extra_bytes_match_the_specification() {
    let e = extra_bytes(Meta { mtime: Some(1_700_000_000), exe: true }, false);
    assert_eq!(&e[..2], &[0, 14]);
    assert_eq!(&e[2..5], &[1, 0, 8]);
    assert_eq!(&e[13..], &[2, 0, 0]);
    assert_eq!(extra_bytes(Meta::default(), false), [0, 0]);
    assert_eq!(extra_bytes(Meta { mtime: None, exe: true }, true), [0, 0]);
}

#[test]
fn salvage_writes_the_complete_files_and_never_a_cut_one() {
    let t = Tmp::new("salvage");
    tree(&t.0);
    let bytes = make(&t.0, true);
    let mut last_count = 0;
    let mut cuts_seen = 0;
    for cut in (0..=bytes.len()).step_by(997).chain([bytes.len()]) {
        let out = t.0.join(format!("out-{cut}"));
        let found = container2::salvage(&bytes[..cut], Some(&out), u64::MAX, Some(ID), |_, _| {});
        if cut < 16 {
            assert!(found.is_err(), "a head of {cut} bytes is no container");
            continue;
        }
        let found = found.unwrap();
        assert!(found.files.len() >= last_count, "fewer files with more data at {cut}");
        last_count = found.files.len();
        // every file reported is on disk and exactly as it was; nothing else is
        for (path, size) in &found.files {
            let got = fs::read(out.join(path)).unwrap();
            assert_eq!(got.len() as u64, *size);
            assert_eq!(got, fs::read(t.0.join(path)).unwrap(), "{path} at {cut}");
        }
        if let Some(c) = &found.cut {
            cuts_seen += 1;
            assert!(!out.join(&c.path).exists(), "{} was written in part at {cut}", c.path);
            assert!(c.got < c.stored);
        }
        let mut on_disk = Vec::new();
        let mut stack = vec![out.clone()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                assert!(!name.contains("cut-short"), "{name} left behind at {cut}");
                if entry.file_type().unwrap().is_dir() {
                    stack.push(entry.path());
                } else {
                    on_disk.push(entry.path().strip_prefix(&out).unwrap().to_owned());
                }
            }
        }
        assert_eq!(on_disk.len(), found.files.len(), "files on disk and reported differ at {cut}");
    }
    assert!(cuts_seen > 3, "only {cuts_seen} cuts fell inside a file");
    let whole =
        container2::salvage(&bytes[..], Some(&t.0.join("whole")), u64::MAX, Some(ID), |_, _| {})
            .unwrap();
    assert!(whole.reached_table && whole.cut.is_none() && whole.files.len() == 4);
}

#[test]
fn salvage_refuses_what_is_not_a_cut_stream() {
    let t = Tmp::new("salvage-refuse");
    tree(&t.0);
    let bytes = make(&t.0, true);
    // a limit smaller than the files, another video's identifier, a head that is no container
    let small = container2::salvage(&bytes[..], Some(&t.0.join("a")), 10, Some(ID), |_, _| {});
    assert!(matches!(small, Err(pellicula_archive::ArchiveError::TooLarge { .. })));
    let other =
        container2::salvage(&bytes[..], Some(&t.0.join("b")), u64::MAX, Some([1; 8]), |_, _| {});
    assert!(other.is_err());
    let mut broken = bytes.clone();
    broken[0] ^= 0xff;
    assert!(
        container2::salvage(&broken[..], Some(&t.0.join("c")), u64::MAX, Some(ID), |_, _| {})
            .is_err()
    );
    // a record that breaks a rule is an error, not the end of the data
    let mut odd = bytes.clone();
    odd[16] = 0x7f; // the first record's type byte
    let walked = container2::salvage(&odd[..], Some(&t.0.join("d")), u64::MAX, Some(ID), |_, _| {});
    assert!(walked.is_err(), "{walked:?}");
    // and an existing destination is never written into
    fs::create_dir(t.0.join("e")).unwrap();
    assert!(
        container2::salvage(&bytes[..], Some(&t.0.join("e")), u64::MAX, Some(ID), |_, _| {})
            .is_err()
    );
}

/// Whole files must survive whatever names the video holds: a file that looks like a
/// temporary name of another file, in either order and in other letter case.
#[test]
fn salvage_keeps_every_file_when_names_look_like_temporary_names() {
    for (n, names) in [
        vec![".a.txt.cut-short", "a.txt"],
        vec![".A.TXT.cut-short", "a.txt"],
        vec!["a.txt", "b.txt", ".b.txt.cut-short", ".a.txt.cut-short"],
        vec!["d/.f.cut-short", "d/f", ".d.part"],
    ]
    .into_iter()
    .enumerate()
    {
        let t = Tmp::new(&format!("lookalike{n}"));
        let src = t.0.join("src");
        for name in &names {
            let p = src.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, format!("content of {name}").repeat(50)).unwrap();
        }
        let bytes = {
            let mut v = Vec::new();
            let plan = container2::plan(&src, false).unwrap();
            container2::write(&plan, ID, &mut v).unwrap();
            v
        };
        // whole stream, then cut inside the last record: all earlier files must stay
        for end in [bytes.len(), bytes.len() / 2] {
            let out = t.0.join(format!("out{end}"));
            let found =
                container2::salvage(&bytes[..end], Some(&out), u64::MAX, Some(ID), |_, _| {})
                    .unwrap();
            for (path, size) in &found.files {
                let got = fs::read(out.join(path)).unwrap();
                assert_eq!(got.len() as u64, *size, "{path}");
                assert_eq!(got, fs::read(t.0.join(path)).unwrap(), "{path}");
            }
            if end == bytes.len() {
                assert_eq!(found.files.len(), names.len(), "set {n}");
            }
            // nothing else lies beside the output or in it
            let beside: Vec<_> = fs::read_dir(&t.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|s| s.rsplit('.').next() == Some("part"))
                .collect();
            assert!(beside.is_empty(), "scratch left behind: {beside:?}");
        }
    }
}

/// A stream that fails in the middle of a file (a lost frame): the file is not written, the
/// ones before it are, and the scratch folder is gone.
#[test]
fn salvage_after_a_read_error_leaves_only_whole_files() {
    struct Breaks<'a>(&'a [u8], usize);
    impl std::io::Read for Breaks<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.1 >= self.0.len() {
                return Err(std::io::Error::other("frame lost"));
            }
            let n = buf.len().min(self.0.len() - self.1).min(100);
            buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            Ok(n)
        }
    }
    let t = Tmp::new("breaks");
    let src = t.0.join("src");
    fs::create_dir_all(&src).unwrap();
    for (name, n) in [("one", 3000), ("two", 6000), ("three", 9000)] {
        fs::write(src.join(name), noise(n)).unwrap();
    }
    let mut bytes = Vec::new();
    container2::write(&container2::plan(&src, false).unwrap(), ID, &mut bytes).unwrap();
    for cut in (40..bytes.len() - 40).step_by(701) {
        let out = t.0.join(format!("o{cut}"));
        let found = container2::salvage(
            Breaks(&bytes[..cut], 0),
            Some(&out),
            u64::MAX,
            Some(ID),
            |_, _| {},
        )
        .unwrap();
        for (path, size) in &found.files {
            assert_eq!(fs::read(out.join(path)).unwrap(), fs::read(t.0.join(path)).unwrap());
            assert_eq!(fs::metadata(out.join(path)).unwrap().len(), *size);
        }
        let n = fs::read_dir(out.join("src")).map_or(0, Iterator::count);
        assert_eq!(n, found.files.len(), "extra entries under the output at {cut}");
        assert!(
            fs::read_dir(&t.0).unwrap().all(|e| e
                .unwrap()
                .path()
                .extension()
                .is_none_or(|x| x != "part"))
        );
    }
}

#[derive(Debug)]
struct Gone(u64);
impl std::fmt::Display for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "lost {}", self.0)
    }
}
impl std::error::Error for Gone {}

/// A stream with a hole: a read that touches it fails, as a lost frame does.
struct Holey {
    inner: Cursor<Vec<u8>>,
    hole: std::ops::Range<u64>,
}
impl std::io::Read for Holey {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let at = self.inner.position();
        // like a chunk reader: a read stops where the lost part begins
        let want = if at < self.hole.start {
            buf.len().min((self.hole.start - at) as usize)
        } else {
            buf.len()
        };
        let (buf, end) = (&mut buf[..want], at + want as u64);
        if at < self.hole.end && end > self.hole.start {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                Gone(self.hole.start),
            ));
        }
        self.inner.read(buf)
    }
}
impl std::io::Seek for Holey {
    fn seek(&mut self, p: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(p)
    }
}

/// Without a table, a hole in a file's data costs that file only; a hole in a record's head
/// ends the walk and says so.
#[test]
fn the_walk_without_a_table_steps_over_a_lost_file_and_stops_at_a_lost_head() {
    let t = Tmp::new("walkhole");
    let src = t.0.join("src");
    fs::create_dir_all(&src).unwrap();
    for (name, n) in [("a", 3000), ("b", 7000), ("c", 5000), ("d", 4000)] {
        fs::write(src.join(name), noise(n + name.len())).unwrap();
    }
    let mut bytes = Vec::new();
    container2::write(&container2::plan(&src, false).unwrap(), ID, &mut bytes).unwrap();
    let mut cur = Cursor::new(bytes.clone());
    let index = Index::open(&mut cur, bytes.len() as u64, Some(ID)).unwrap();
    let mut entries = Vec::new();
    index
        .entries(&mut cur, |e| {
            entries.push(e);
            Ok(())
        })
        .unwrap();
    let find = |p: &str| entries.iter().find(|e| e.path.ends_with(p)).unwrap().clone();
    let lost = |e: &std::io::Error| e.get_ref()?.downcast_ref::<Gone>().map(|g| g.0);
    // hole in the middle of b's data
    let b = find("/b");
    let mid = b.offset + (b.end() - b.offset) / 2;
    let mut r = Holey { inner: Cursor::new(bytes.clone()), hole: mid..mid + 10 };
    let out = t.0.join("o1");
    let found =
        container2::salvage_seek(&mut r, &out, u64::MAX, Some(ID), &lost, |_, _| {}).unwrap();
    let mut names: Vec<_> =
        found.files.iter().map(|f| f.0.rsplit('/').next().unwrap().to_owned()).collect();
    names.sort();
    assert_eq!(names, ["a", "c", "d"]);
    assert_eq!(found.damaged.len(), 1);
    assert!(found.damaged[0].0.ends_with("/b") && !found.lost_head && found.reached_table);
    assert!(!out.join("src/b").exists());
    for n in ["a", "c", "d"] {
        assert_eq!(fs::read(out.join("src").join(n)).unwrap(), fs::read(src.join(n)).unwrap());
    }
    // hole in the head of c: a and b are given, the walk stops and says so
    let c = find("/c");
    let mut r = Holey { inner: Cursor::new(bytes.clone()), hole: c.offset..c.offset + 3 };
    let out = t.0.join("o2");
    let found =
        container2::salvage_seek(&mut r, &out, u64::MAX, Some(ID), &lost, |_, _| {}).unwrap();
    assert!(found.lost_head && !found.reached_table);
    assert_eq!(found.files.len(), 2);
    assert!(!out.join("src/c").exists() && !out.join("src/d").exists());
    // no scratch folder is left beside either output
    assert!(
        fs::read_dir(&t.0).unwrap().all(|e| e
            .unwrap()
            .path()
            .extension()
            .is_none_or(|x| x != "part"))
    );
}

#[test]
fn a_scratch_folder_of_a_killed_run_is_removed_by_the_next_run_and_nothing_else_is() {
    let t = Tmp::new("stale");
    let dest = t.0.join("out");
    let gone = 4_294_967_000u32; // no process has this number
    let make = |name: &str, owner: Option<String>| {
        let dir = t.0.join(name);
        fs::create_dir_all(dir.join("half")).unwrap();
        fs::write(dir.join("half/file"), b"x").unwrap();
        if let Some(owner) = owner {
            fs::write(dir.join(".pellicula-scratch"), owner).unwrap();
        }
        dir
    };
    let stale = make(
        &format!(".out.{gone}.0.part"),
        Some(format!("pellicula scratch folder of process {gone}\n")),
    );
    // not surely ours: no owner file, another text, another pid in the file, another name
    let no_owner = make(&format!(".out.{gone}.1.part"), None);
    let other_text = make(&format!(".out.{gone}.2.part"), Some("something else\n".into()));
    let other_pid = make(
        &format!(".out.{gone}.3.part"),
        Some(format!("pellicula scratch folder of process {}\n", gone - 1)),
    );
    let other_dest = make(
        &format!(".other.{gone}.0.part"),
        Some(format!("pellicula scratch folder of process {gone}\n")),
    );
    let not_a_scratch = make(
        &format!(".out.{gone}.x.part"),
        Some(format!("pellicula scratch folder of process {gone}\n")),
    );
    let file_like = t.0.join(format!(".out.{gone}.4.part"));
    fs::write(&file_like, b"a plain file").unwrap();
    // a run that is alive keeps its folder
    let live = container2::Scratch::beside(&dest).unwrap();
    assert!(!stale.exists(), "the folder of the dead run is still there");
    for kept in [&no_owner, &other_text, &other_pid, &other_dest, &not_a_scratch, &file_like] {
        assert!(kept.exists(), "{} was removed but is not surely a leftover", kept.display());
    }
    let second = container2::Scratch::beside(&dest).unwrap();
    assert!(live.path().exists() && second.path().exists());
    let (first, again) = (live.path().to_owned(), second.path().to_owned());
    drop((live, second));
    assert!(!first.exists() && !again.exists());
}
