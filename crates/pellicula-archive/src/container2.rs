//! The container inside the encryption in format 2 (FORMAT-2.md, chapter 5).
//!
//! ```text
//! container = head record* toc zeros trailer
//! head      = "PLC2" 00 00 00 00 stream-id:8
//! record    = 01 path extra | 02 flags path extra size:u64 stored:u64 data
//! toc       = "PLT2" count:u32 entry*
//! entry     = type flags path extra size:u64 stored:u64 offset:u64
//! trailer   = "PLE2" toc-offset:u64 toc-length:u32
//! ```

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lz4_flex::frame::{FrameDecoder, FrameEncoder};

use crate::{
    ArchiveError, MAX_PATH, Summary, check_extracted_length, check_path, io_at, io_stream,
};

/// Most entries a container may hold.
pub const MAX_ENTRIES: u64 = 1_048_576;
/// Most bytes of the `extra` field of one entry.
pub const MAX_EXTRA: usize = 4096;
/// Most bytes of paths and extras (with their 2-byte lengths) of all entries together.
pub const MAX_META_BYTES: u64 = 128 * 1024 * 1024;
/// A file expands at most this many times.
pub const MAX_EXPANSION: u64 = 255;
/// Files at least this long are judged by a sample before being compressed twice.
pub const SAMPLE_FROM: u64 = 64 * 1024 * 1024;
/// Bytes of the sample.
pub const SAMPLE: u64 = 1024 * 1024;
/// Length of the head.
pub const HEAD_LEN: u64 = 16;
/// Length of the trailer.
pub const TRAILER_LEN: u64 = 16;

const TAG_DIR: u8 = 1;
const TAG_FILE: u8 = 2;
const TOC_MAGIC: &[u8; 4] = b"PLT2";
const END_MAGIC: &[u8; 4] = b"PLE2";
const HEAD_MAGIC: &[u8; 8] = b"PLC2\0\0\0\0";
const FLAG_LZ4: u8 = 1;
const EXTRA_TIME: u8 = 1;
const EXTRA_EXE: u8 = 2;
const CHUNK: u64 = 65_536;

/// What the format stores besides names and contents.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Meta {
    /// Modification time, seconds since 1970 UTC.
    pub mtime: Option<i64>,
    /// The file is executable.
    pub exe: bool,
}

/// The padded length of a container of `len` bytes (same rule as format 1).
#[must_use]
pub fn padded_len(len: u64) -> u64 {
    if len < 2 {
        return len;
    }
    let bits = u64::from(len.ilog2());
    let kept = u64::from(bits.ilog2()) + 1;
    let mask = (1u64 << (bits - kept)) - 1;
    len.checked_add(mask).map_or(len, |raised| raised & !mask)
}

/// True if the last age chunk of a container of `len` bytes holds at least
/// the 16 bytes of the trailer.
#[must_use]
pub fn trailer_in_last_chunk(len: u64) -> bool {
    len <= CHUNK || len.is_multiple_of(CHUNK) || len % CHUNK >= TRAILER_LEN
}

/// The `extra` field for `meta`, with its length prefix.
#[must_use]
pub fn extra_bytes(meta: Meta, dir: bool) -> Vec<u8> {
    let mut items = Vec::new();
    if let Some(t) = meta.mtime {
        items.push(EXTRA_TIME);
        items.extend_from_slice(&8u16.to_be_bytes());
        items.extend_from_slice(&t.to_be_bytes());
    }
    if meta.exe && !dir {
        items.push(EXTRA_EXE);
        items.extend_from_slice(&0u16.to_be_bytes());
    }
    let mut out = u16::try_from(items.len()).unwrap_or(0).to_be_bytes().to_vec();
    out.extend_from_slice(&items);
    out
}

fn big(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn bad_extra() -> ArchiveError {
    ArchiveError::Malformed("bad extra field")
}

/// Read a validated `extra` (without its length prefix).
fn parse_extra(items: &[u8], dir: bool) -> Result<Meta, ArchiveError> {
    let mut meta = Meta::default();
    let (mut at, mut last) = (0usize, None::<u8>);
    while at < items.len() {
        let head = items.get(at..at + 3).ok_or_else(bad_extra)?;
        let (kind, len) = (head[0], usize::from(u16::from_be_bytes([head[1], head[2]])));
        let value = items.get(at + 3..at + 3 + len).ok_or_else(bad_extra)?;
        if last.is_some_and(|l| kind <= l) {
            return Err(bad_extra());
        }
        last = Some(kind);
        match kind {
            EXTRA_TIME => {
                let raw: [u8; 8] = value.try_into().map_err(|_| bad_extra())?;
                meta.mtime = Some(i64::from_be_bytes(raw));
            }
            EXTRA_EXE if value.is_empty() && !dir => meta.exe = true,
            EXTRA_EXE => return Err(bad_extra()),
            128..=255 => return Err(ArchiveError::Newer),
            _ => {}
        }
        at += 3 + len;
    }
    Ok(meta)
}

// ---------------------------------------------------------------- writing

/// One thing to store.
#[derive(Debug, Clone)]
pub struct Item {
    /// Path inside the container.
    pub path: String,
    /// A directory.
    pub dir: bool,
    /// Where it is on disk.
    pub source: PathBuf,
    /// Size of a file, as seen when planned.
    pub size: u64,
    /// File time and executable bit.
    pub meta: Meta,
}

/// Everything that will be stored, checked against every limit.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// Entries, directories before what is inside them.
    pub items: Vec<Item>,
    /// Links and special files that are left out.
    pub skipped: Vec<PathBuf>,
    /// Totals.
    pub summary: Summary,
}

/// List what is under `input`, refusing anything the format cannot hold, before
/// anything is encoded.
///
/// # Errors
///
/// A name or a limit the format refuses; an unreadable path.
pub fn plan(input: &Path, times: bool) -> Result<Plan, ArchiveError> {
    let absolute = fs::canonicalize(input).map_err(io_at("cannot find", input))?;
    let name = absolute
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ArchiveError::UnsafeName {
            name: input.display().to_string(),
            why: "no usable file name",
        })?
        .to_owned();
    let mut walker = Walker { times, plan: Plan::default(), seen: HashSet::new(), meta_bytes: 0 };
    walker.add(&absolute, &name)?;
    walker.plan.summary.skipped.clone_from(&walker.plan.skipped);
    Ok(walker.plan)
}

struct Walker {
    times: bool,
    plan: Plan,
    seen: HashSet<String>,
    meta_bytes: u64,
}

fn meta_of(m: &fs::Metadata, times: bool) -> Meta {
    let mtime =
        times.then(|| m.modified().ok()).flatten().map(|t| match t.duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            Err(e) => {
                let before = e.duration();
                i64::try_from(before.as_secs())
                    .map_or(i64::MIN, |s| -s - i64::from(before.subsec_nanos() > 0))
            }
        });
    #[cfg(unix)]
    let exe = {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let exe = false;
    Meta { mtime, exe }
}

impl Walker {
    fn add(&mut self, path: &Path, stored: &str) -> Result<(), ArchiveError> {
        let md = fs::symlink_metadata(path).map_err(io_at("cannot read", path))?;
        if !md.is_dir() && !md.is_file() {
            self.plan.skipped.push(path.to_owned());
            return Ok(());
        }
        check_path(stored)?;
        if !self.seen.insert(stored.to_lowercase()) {
            return Err(ArchiveError::Duplicate(stored.to_owned()));
        }
        let meta = meta_of(&md, self.times);
        let extra = extra_bytes(meta, md.is_dir());
        self.meta_bytes += u64::try_from(stored.len() + extra.len()).unwrap_or(u64::MAX);
        if big(self.plan.items.len()) >= MAX_ENTRIES || self.meta_bytes > MAX_META_BYTES {
            return Err(ArchiveError::TooManyEntries);
        }
        self.plan.items.push(Item {
            path: stored.to_owned(),
            dir: md.is_dir(),
            source: path.to_owned(),
            size: md.len(),
            meta,
        });
        if md.is_file() {
            self.plan.summary.files += 1;
            self.plan.summary.bytes += md.len();
            return Ok(());
        }
        self.plan.summary.dirs += 1;
        let mut names = Vec::new();
        for entry in fs::read_dir(path).map_err(io_at("cannot list", path))? {
            let entry = entry.map_err(io_at("cannot list", path))?;
            let name = entry.file_name().into_string().map_err(|raw| ArchiveError::UnsafeName {
                name: raw.to_string_lossy().into_owned(),
                why: "not valid Unicode",
            })?;
            names.push(name);
        }
        names.sort_unstable();
        for name in names {
            self.add(&path.join(&name), &format!("{stored}/{name}"))?;
        }
        Ok(())
    }
}

struct Count<W> {
    inner: W,
    n: u64,
}

impl<W: Write> Write for Count<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let k = self.inner.write(buf)?;
        self.n += u64::try_from(k).unwrap_or(0);
        Ok(k)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<R: Read> Read for Count<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.n += u64::try_from(k).unwrap_or(0);
        Ok(k)
    }
}

fn lz4_error(e: impl std::fmt::Display) -> ArchiveError {
    ArchiveError::Io { what: "cannot compress".into(), source: io::Error::other(e.to_string()) }
}

fn compressed_len(source: &Path, limit: Option<u64>) -> Result<u64, ArchiveError> {
    let file = File::open(source).map_err(io_at("cannot open", source))?;
    let mut sink = FrameEncoder::new(Count { inner: io::sink(), n: 0 });
    let mut reader = file.take(limit.unwrap_or(u64::MAX));
    io::copy(&mut reader, &mut sink).map_err(io_at("cannot read", source))?;
    Ok(sink.finish().map_err(lz4_error)?.n)
}

/// Decide whether `item` is stored compressed, and its stored length. Two ways:
/// compress once to count (the result is thrown away), then again to write; for a
/// big file a sample decides "raw" first.
fn decide(item: &Item) -> Result<(u8, u64), ArchiveError> {
    if item.size == 0 {
        return Ok((0, 0));
    }
    if item.size >= SAMPLE_FROM {
        let sample = compressed_len(&item.source, Some(SAMPLE))?;
        if sample * 100 >= SAMPLE * 95 {
            return Ok((0, item.size));
        }
    }
    let packed = compressed_len(&item.source, None)?;
    Ok(if packed < item.size { (FLAG_LZ4, packed) } else { (0, item.size) })
}

/// Write the container for `plan`: head, records, table, padding, trailer.
///
/// A file that changed since it was planned ends the write with
/// [`ArchiveError::Changed`]; the caller discards the output.
///
/// # Errors
///
/// See [`ArchiveError`].
pub fn write<W: Write>(plan: &Plan, stream_id: [u8; 8], out: W) -> Result<(), ArchiveError> {
    let w = |e: io::Error| io_stream("cannot write the container")(e);
    let mut out = Count { inner: BufWriter::new(out), n: 0 };
    out.write_all(HEAD_MAGIC).map_err(w)?;
    out.write_all(&stream_id).map_err(w)?;
    let mut entries: Vec<(u8, u8, u64, u64)> = Vec::with_capacity(plan.items.len());
    for item in &plan.items {
        let offset = out.n;
        let path = item.path.as_bytes();
        let len =
            u16::try_from(path.len()).map_err(|_| ArchiveError::Malformed("path too long"))?;
        let extra = extra_bytes(item.meta, item.dir);
        if item.dir {
            out.write_all(&[TAG_DIR]).map_err(w)?;
            out.write_all(&len.to_be_bytes()).map_err(w)?;
            out.write_all(path).map_err(w)?;
            out.write_all(&extra).map_err(w)?;
            entries.push((TAG_DIR, 0, 0, offset));
            continue;
        }
        let (flags, stored) = decide(item)?;
        out.write_all(&[TAG_FILE, flags]).map_err(w)?;
        out.write_all(&len.to_be_bytes()).map_err(w)?;
        out.write_all(path).map_err(w)?;
        out.write_all(&extra).map_err(w)?;
        out.write_all(&item.size.to_be_bytes()).map_err(w)?;
        out.write_all(&stored.to_be_bytes()).map_err(w)?;
        let before = out.n;
        let file = File::open(&item.source).map_err(io_at("cannot open", &item.source))?;
        let mut input = Count { inner: file.take(item.size.saturating_add(1)), n: 0 };
        if flags & FLAG_LZ4 == 0 {
            io::copy(&mut input, &mut out).map_err(io_at("cannot read", &item.source))?;
        } else {
            let mut enc = FrameEncoder::new(&mut out);
            io::copy(&mut input, &mut enc).map_err(io_at("cannot read", &item.source))?;
            enc.finish().map_err(lz4_error)?;
        }
        if input.n != item.size || out.n - before != stored {
            return Err(ArchiveError::Changed(item.source.clone()));
        }
        entries.push((TAG_FILE, flags, stored, offset));
    }
    let toc_offset = out.n;
    let mut toc: Vec<u8> = Vec::new();
    toc.extend_from_slice(TOC_MAGIC);
    toc.extend_from_slice(
        &u32::try_from(plan.items.len()).map_err(|_| ArchiveError::TooManyEntries)?.to_be_bytes(),
    );
    let mut toc_len = 0u64;
    for (item, &(tag, flags, stored, offset)) in plan.items.iter().zip(&entries) {
        toc.extend_from_slice(&[tag, flags]);
        toc.extend_from_slice(&u16::try_from(item.path.len()).unwrap_or(0).to_be_bytes());
        toc.extend_from_slice(item.path.as_bytes());
        toc.extend_from_slice(&extra_bytes(item.meta, item.dir));
        let size = if item.dir { 0 } else { item.size };
        toc.extend_from_slice(&size.to_be_bytes());
        toc.extend_from_slice(&stored.to_be_bytes());
        toc.extend_from_slice(&offset.to_be_bytes());
        if toc.len() > 1 << 20 {
            toc_len += big(toc.len());
            out.write_all(&toc).map_err(w)?;
            toc.clear();
        }
    }
    toc_len += big(toc.len());
    out.write_all(&toc).map_err(w)?;
    let total = out.n + TRAILER_LEN;
    let mut zeros = padded_len(total) - total;
    let block = [0u8; 8192];
    while zeros > 0 {
        let n = usize::try_from(zeros).map_or(block.len(), |z| z.min(block.len()));
        out.write_all(&block[..n]).map_err(w)?;
        zeros -= big(n);
    }
    out.write_all(END_MAGIC).map_err(w)?;
    out.write_all(&toc_offset.to_be_bytes()).map_err(w)?;
    out.write_all(&u32::try_from(toc_len).map_err(|_| ArchiveError::TooManyEntries)?.to_be_bytes())
        .map_err(w)?;
    out.flush().map_err(w)
}

// ---------------------------------------------------------------- reading

/// One entry of the table, as the table states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// A directory.
    pub dir: bool,
    /// Bit 0: stored as an LZ4 frame.
    pub flags: u8,
    /// Path inside the container.
    pub path: String,
    /// File time and executable bit.
    pub meta: Meta,
    /// Size of the file.
    pub size: u64,
    /// Bytes stored.
    pub stored: u64,
    /// Where the record starts.
    pub offset: u64,
    extra: Vec<u8>,
}

impl Entry {
    /// Where the record ends: the offset of the next one.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(self.record_len())
    }

    fn record_len(&self) -> u64 {
        let head = if self.dir { 1 } else { 2 };
        let sizes = if self.dir { 0 } else { 16 };
        let around = head + 2 + big(self.path.len()) + big(self.extra.len()) + sizes;
        self.stored.saturating_add(around)
    }
}

struct Checker {
    seen: HashSet<String>,
    dirs: HashSet<String>,
    entries: u64,
    meta_bytes: u64,
}

impl Checker {
    fn new() -> Self {
        Self { seen: HashSet::new(), dirs: HashSet::new(), entries: 0, meta_bytes: 0 }
    }

    /// The rules for paths, order, duplicates and limits that apply to records and entries alike.
    fn admit(&mut self, e: &Entry) -> Result<(), ArchiveError> {
        check_path(&e.path)?;
        self.entries += 1;
        self.meta_bytes += big(e.path.len() + e.extra.len());
        if self.entries > MAX_ENTRIES || self.meta_bytes > MAX_META_BYTES {
            return Err(ArchiveError::TooManyEntries);
        }
        let folded = e.path.to_lowercase();
        if !self.seen.insert(folded.clone()) {
            return Err(ArchiveError::Duplicate(e.path.clone()));
        }
        if let Some((parent, _)) = folded.rsplit_once('/') {
            if !self.dirs.contains(parent) {
                return Err(ArchiveError::Malformed("entry outside a listed directory"));
            }
        }
        if e.dir {
            if e.flags != 0 || e.size != 0 || e.stored != 0 {
                return Err(ArchiveError::Malformed("a directory has no data"));
            }
            self.dirs.insert(folded);
        } else if e.flags & !FLAG_LZ4 != 0 || (e.flags & FLAG_LZ4 == 0 && e.stored != e.size) {
            return Err(ArchiveError::Malformed("bad flags or sizes"));
        } else if e.flags & FLAG_LZ4 != 0
            && e.size > e.stored.saturating_mul(MAX_EXPANSION).saturating_add(64)
        {
            return Err(ArchiveError::Malformed("a file expands too much"));
        }
        Ok(())
    }
}

fn read_array<const N: usize>(r: &mut impl Read) -> Result<[u8; N], ArchiveError> {
    let mut buf = [0u8; N];
    r.read_exact(&mut buf).map_err(io_stream("cannot read the container"))?;
    Ok(buf)
}

/// Read `path extra` (and for files `size stored`) after the tag (and flags).
fn read_body(
    r: &mut impl Read,
    tag: u8,
    flags: u8,
    with_sizes: bool,
) -> Result<Entry, ArchiveError> {
    let len = usize::from(u16::from_be_bytes(read_array(r)?));
    if len > MAX_PATH {
        return Err(ArchiveError::Malformed("path too long"));
    }
    let mut raw = vec![0u8; len];
    r.read_exact(&mut raw).map_err(io_stream("cannot read the container"))?;
    let path = String::from_utf8(raw).map_err(|_| ArchiveError::Malformed("path is not UTF-8"))?;
    let elen = usize::from(u16::from_be_bytes(read_array(r)?));
    if elen > MAX_EXTRA {
        return Err(ArchiveError::Malformed("extra field too long"));
    }
    let mut items = vec![0u8; elen];
    r.read_exact(&mut items).map_err(io_stream("cannot read the container"))?;
    let dir = tag == TAG_DIR;
    let meta = parse_extra(&items, dir)?;
    let mut extra = u16::try_from(elen).unwrap_or(0).to_be_bytes().to_vec();
    extra.extend_from_slice(&items);
    let (size, stored) = if with_sizes {
        (u64::from_be_bytes(read_array(r)?), u64::from_be_bytes(read_array(r)?))
    } else {
        (0, 0)
    };
    Ok(Entry { dir, flags, path, meta, size, stored, offset: 0, extra })
}

fn same_as_record(toc: &Entry, record: &Entry) -> bool {
    (toc.dir, toc.flags, &toc.path, &toc.extra, toc.size, toc.stored)
        == (record.dir, record.flags, &record.path, &record.extra, record.size, record.stored)
}

/// Read the table as a stream, calling `visit` for each entry in order. Checks
/// every limit and that the records are contiguous from the head to the table.
fn read_toc<R: Read + Seek>(
    r: &mut R,
    total: u64,
    toc_offset: u64,
    toc_len: u64,
    mut visit: impl FnMut(Entry) -> Result<(), ArchiveError>,
) -> Result<u64, ArchiveError> {
    let bad = ArchiveError::Malformed;
    let end = toc_offset.checked_add(toc_len).and_then(|e| e.checked_add(TRAILER_LEN));
    if toc_offset < HEAD_LEN || end.is_none_or(|end| end > total) {
        return Err(bad("the table lies outside the container"));
    }
    if !(8..=8 + 30 * MAX_ENTRIES + MAX_META_BYTES).contains(&toc_len) {
        return Err(bad("table length out of range"));
    }
    r.seek(SeekFrom::Start(toc_offset)).map_err(io_stream("cannot read the container"))?;
    let mut r = BufReader::new(r.take(toc_len));
    if &read_array::<4>(&mut r)? != TOC_MAGIC {
        return Err(bad("the table does not start where the trailer says"));
    }
    let count = u64::from(u32::from_be_bytes(read_array(&mut r)?));
    if count > MAX_ENTRIES {
        return Err(ArchiveError::TooManyEntries);
    }
    let (mut next, mut used) = (HEAD_LEN, 8u64);
    let mut checker = Checker::new();
    for _ in 0..count {
        let [tag, flags] = read_array(&mut r)?;
        if tag != TAG_DIR && tag != TAG_FILE {
            return Err(bad("unknown entry type"));
        }
        let mut e = read_body(&mut r, tag, flags, true)?;
        e.offset = u64::from_be_bytes(read_array(&mut r)?);
        used += 4 + big(e.path.len()) + big(e.extra.len()) + 24;
        if used > toc_len {
            return Err(bad("the table is longer than it says"));
        }
        if e.offset != next {
            return Err(bad("records are not contiguous"));
        }
        next = next
            .checked_add(e.record_len())
            .filter(|&n| n <= toc_offset)
            .ok_or(bad("a record runs into the table"))?;
        checker.admit(&e)?;
        visit(e)?;
    }
    if used != toc_len || next != toc_offset {
        return Err(bad("the table does not match its length or the records"));
    }
    Ok(count)
}

/// The trailer of a container of `total` bytes: `(toc_offset, toc_length)`.
fn read_trailer<R: Read + Seek>(r: &mut R, total: u64) -> Result<(u64, u64), ArchiveError> {
    if total < HEAD_LEN + TRAILER_LEN + 8 || !trailer_in_last_chunk(total) {
        return Err(ArchiveError::Malformed("the container has no trailer"));
    }
    r.seek(SeekFrom::Start(total - TRAILER_LEN)).map_err(io_stream("cannot read the container"))?;
    let t: [u8; 16] = read_array(r)?;
    if &t[..4] != END_MAGIC {
        return Err(ArchiveError::Malformed("the container has no trailer"));
    }
    let off = u64::from_be_bytes([t[4], t[5], t[6], t[7], t[8], t[9], t[10], t[11]]);
    let len = u64::from(u32::from_be_bytes([t[12], t[13], t[14], t[15]]));
    if off.checked_add(len).and_then(|e| e.checked_add(TRAILER_LEN)).map(padded_len) != Some(total)
    {
        return Err(ArchiveError::Malformed("the padding is not the one the format prescribes"));
    }
    Ok((off, len))
}

/// A container opened through its table, for a list or for one file.
pub struct Index {
    total: u64,
    toc: (u64, u64),
}

impl Index {
    /// Check the head against `stream_id` and the trailer, for a container of
    /// `total` bytes (the plaintext of the age file).
    ///
    /// # Errors
    ///
    /// The container is not one, or not this video's.
    pub fn open<R: Read + Seek>(
        r: &mut R,
        total: u64,
        stream_id: Option<[u8; 8]>,
    ) -> Result<Self, ArchiveError> {
        r.seek(SeekFrom::Start(0)).map_err(io_stream("cannot read the container"))?;
        let head: [u8; 16] = read_array(r)?;
        if &head[..8] != HEAD_MAGIC {
            return Err(ArchiveError::Malformed("wrong signature"));
        }
        if stream_id.is_some_and(|id| id != head[8..]) {
            return Err(ArchiveError::Malformed("the container belongs to another video"));
        }
        Ok(Self { total, toc: read_trailer(r, total)? })
    }

    /// Open the table without reading the head of the container, which may be in a part of
    /// the stream that is lost: the table stands in the same age file, so it is bound to the
    /// data by age's authentication, not by the head.
    ///
    /// # Errors
    ///
    /// The trailer or table cannot be read.
    pub fn open_without_head<R: Read + Seek>(r: &mut R, total: u64) -> Result<Self, ArchiveError> {
        Ok(Self { total, toc: read_trailer(r, total)? })
    }

    /// Visit every entry of the table in order. Nothing is allocated by what
    /// the table claims; each entry is checked before the next is read.
    ///
    /// # Errors
    ///
    /// The table breaks a rule of the format.
    pub fn entries<R: Read + Seek>(
        &self,
        r: &mut R,
        visit: impl FnMut(Entry) -> Result<(), ArchiveError>,
    ) -> Result<u64, ArchiveError> {
        read_toc(r, self.total, self.toc.0, self.toc.1, visit)
    }

    /// Write the file `entry` (found by [`Self::entries`]) to `target`. The record is
    /// compared to the entry first.
    ///
    /// # Errors
    ///
    /// The record differs from the table, or the data is damaged.
    pub fn extract<R: Read + Seek>(
        &self,
        r: &mut R,
        entry: &Entry,
        target: &Path,
    ) -> Result<(), ArchiveError> {
        if entry.dir {
            fs::create_dir_all(target).map_err(io_at("cannot create", target))?;
            apply_meta(target, entry.meta, true);
            return Ok(());
        }
        r.seek(SeekFrom::Start(entry.offset)).map_err(io_stream("cannot read the container"))?;
        let mut r = BufReader::new(r.take(entry.record_len()));
        let record = read_record(&mut r)?;
        if !same_as_record(entry, &record) {
            return Err(ArchiveError::Malformed("a record differs from the table"));
        }
        let mut data = (&mut r).take(record.stored);
        write_file(&mut data, &record, Some(target))?;
        apply_meta(target, entry.meta, false);
        Ok(())
    }
}

fn read_record(r: &mut impl Read) -> Result<Entry, ArchiveError> {
    let [tag] = read_array(r)?;
    match tag {
        TAG_DIR => read_body(r, tag, 0, false),
        TAG_FILE => {
            let [flags] = read_array(r)?;
            read_body(r, tag, flags, true)
        }
        _ => Err(ArchiveError::Malformed("unknown entry type")),
    }
}

/// Write the data of a file record from `data`, which is limited to `stored` bytes.
fn write_file<R: Read>(
    data: &mut io::Take<R>,
    e: &Entry,
    target: Option<&Path>,
) -> Result<(), ArchiveError> {
    let name = target.unwrap_or(Path::new("(not kept)"));
    let sink: Box<dyn Write> = match target {
        Some(target) => Box::new(BufWriter::new(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
                .map_err(io_at("cannot create", target))?,
        )),
        None => Box::new(io::sink()),
    };
    let mut out = sink;
    let copied = if e.flags & FLAG_LZ4 == 0 {
        io::copy(data, &mut out)
    } else {
        // The decoded size must equal `size` exactly: stop one byte past it.
        io::copy(&mut FrameDecoder::new(&mut *data).take(e.size.saturating_add(1)), &mut out)
    }
    .map_err(io_at("cannot write", name))?;
    if copied != e.size {
        return Err(ArchiveError::Malformed("a file is not the size its record says"));
    }
    out.flush().map_err(io_at("cannot write", name))?;
    drop(out);
    // whatever the frame left unread is not part of the file
    io::copy(data, &mut io::sink()).map_err(io_stream("cannot read the container"))?;
    Ok(())
}

/// Set the file time and the executable bit. Never fails: a time or bit that
/// cannot be set is skipped.
fn apply_meta(target: &Path, meta: Meta, dir: bool) {
    if let Some(t) = meta.mtime {
        let secs = Duration::from_secs(t.unsigned_abs());
        let when = if t >= 0 { UNIX_EPOCH.checked_add(secs) } else { UNIX_EPOCH.checked_sub(secs) };
        let set = |time: SystemTime| {
            let file =
                if dir { File::open(target) } else { OpenOptions::new().write(true).open(target) };
            file.and_then(|f| f.set_modified(time)).is_ok()
        };
        // A time the system will not take becomes the nearest it will.
        if !(when.is_some_and(set) || (t < 0 && set(UNIX_EPOCH))) {
            let _ = set(SystemTime::now());
        }
    }
    #[cfg(unix)]
    if meta.exe && !dir {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(md) = fs::metadata(target) {
            let mut p = md.permissions();
            p.set_mode(p.mode() | 0o111);
            let _ = fs::set_permissions(target, p);
        }
    }
}

/// A reader that notes whether the stream under it failed or ended, as opposed to the writer
/// beside it.
struct Tracked<'a, R> {
    inner: R,
    failed: &'a std::cell::Cell<bool>,
}

impl<R: Read> Read for Tracked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let got = self.inner.read(buf);
        if got.is_err() || (got.as_ref().is_ok_and(|&n| n == 0) && !buf.is_empty()) {
            self.failed.set(true);
        }
        got
    }
}

/// A file whose record the data stopped in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// Path inside the container.
    pub path: String,
    /// Size of the file.
    pub size: u64,
    /// Bytes stored for it (equal to the size unless compressed).
    pub stored: u64,
    /// Of those, the bytes that came.
    pub got: u64,
}

/// A folder for half-written files, next to a destination and not in it, so that no name of
/// the video can meet one of its files. Removed when dropped, on every way out.
///
/// A program that is killed cannot remove it. Every folder holds a file that says whose it
/// is; the next run for the same destination removes a folder only if that file is there,
/// says exactly what it should, and the process it names is gone ([`Scratch::clear_stale`]).
pub struct Scratch {
    dir: PathBuf,
    /// Held open for as long as the process lives (on Windows without sharing).
    owner: Option<File>,
}

const OWNER_FILE: &str = ".pellicula-scratch";

fn owner_text(pid: u32) -> String {
    format!("pellicula scratch folder of process {pid}\n")
}

/// The process id in the name `.NAME.PID.N.part`, if `name` is one for `dest_name`.
fn scratch_pid(name: &str, dest_name: &str) -> Option<u32> {
    let rest = name.strip_prefix('.')?.strip_prefix(dest_name)?.strip_prefix('.')?;
    let rest = rest.strip_suffix(".part")?;
    let (pid, n) = rest.split_once('.')?;
    n.parse::<u32>().ok()?;
    pid.parse().ok()
}

/// Whether the process `pid` may still be running, as far as can be told here. Unknown counts
/// as running: nothing is removed on a guess.
fn process_may_run(pid: u32, folder: &Path) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // the owner holds its marker file without sharing for as long as it lives
        let _ = pid;
        OpenOptions::new().read(true).share_mode(0).open(folder.join(OWNER_FILE)).is_err()
    }
    #[cfg(target_os = "linux")]
    {
        let _ = folder;
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = folder;
        std::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "pid="])
            .stdin(std::process::Stdio::null())
            .output()
            .map_or(true, |ps| ps.status.code() != Some(1) || !ps.stdout.is_empty())
    }
}

impl Scratch {
    /// Make a new folder beside `dest` (same drive, so a file moves in by rename), after
    /// removing the leftovers of earlier runs that were killed.
    ///
    /// # Errors
    ///
    /// The folder cannot be made.
    pub fn beside(dest: &Path) -> Result<Self, ArchiveError> {
        Self::clear_stale(dest);
        let name =
            dest.file_name().map_or_else(|| "out".into(), |n| n.to_string_lossy().into_owned());
        for n in 0..1000u32 {
            let dir = dest.with_file_name(format!(".{name}.{}.{n}.part", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => {
                    let mut options = OpenOptions::new();
                    options.write(true).create_new(true);
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::OpenOptionsExt;
                        options.share_mode(0);
                    }
                    let mut owner =
                        options.open(dir.join(OWNER_FILE)).map_err(io_at("cannot create", &dir))?;
                    owner
                        .write_all(owner_text(std::process::id()).as_bytes())
                        .map_err(io_at("cannot write", &dir))?;
                    return Ok(Self { dir, owner: Some(owner) });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io_at("cannot create", &dir)(e)),
            }
        }
        Err(ArchiveError::Malformed("no free name for a scratch folder"))
    }

    /// Remove the scratch folders that a killed run left beside `dest`. A folder goes only if
    /// its name is `.NAME.PID.N.part`, it holds the owner file with exactly the text a run
    /// writes for that PID, and that process is gone. Anything else stays.
    pub fn clear_stale(dest: &Path) {
        let name =
            dest.file_name().map_or_else(|| "out".into(), |n| n.to_string_lossy().into_owned());
        let parent = match dest.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let Ok(entries) = fs::read_dir(parent) else { return };
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let Some(pid) = scratch_pid(&file_name, &name) else { continue };
            let folder = entry.path();
            let Ok(meta) = fs::symlink_metadata(&folder) else { continue };
            if !meta.is_dir() {
                continue;
            }
            let says = fs::read_to_string(folder.join(OWNER_FILE)).unwrap_or_default();
            if says == owner_text(pid) && !process_may_run(pid, &folder) {
                let _ = fs::remove_dir_all(&folder);
            }
        }
    }

    /// The folder.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.owner = None;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What [`salvage`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Salvaged {
    /// Complete files, in order: path and size.
    pub files: Vec<(String, u64)>,
    /// Directories.
    pub dirs: u64,
    /// The file the data stopped in, which was not written.
    pub cut: Option<Cut>,
    /// True if the walk reached the table: nothing of the records is missing.
    pub reached_table: bool,
    /// Files whose data is lost beyond repair (path, size, the frame the read failed on); only
    /// [`salvage_seek`] steps over a loss.
    pub damaged: Vec<(String, u64, u64)>,
    /// The walk stopped at a loss in a record's head: what follows cannot be named.
    pub lost_head: bool,
}

/// Walk the records of a container whose end is missing, from the start, and write every
/// file whose record is complete into `dest` (which must not exist; `None` writes nothing).
/// A file the data stops in is never written, not even in part. `visit` is called for every
/// complete entry. What follows the stop cannot be named: the table that lists it is at the end.
///
/// # Errors
///
/// The head is not a container's or belongs to another video; a record breaks a rule of
/// the format; the limit is passed; `dest` exists or cannot be written.
#[allow(clippy::too_many_lines)]
pub fn salvage<R: Read>(
    input: R,
    dest: Option<&Path>,
    max_bytes: u64,
    stream_id: Option<[u8; 8]>,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Salvaged, ArchiveError> {
    let failed = std::cell::Cell::new(false);
    let mut r = BufReader::new(Tracked { inner: input, failed: &failed });
    let head: [u8; 16] = read_array(&mut r)?;
    if &head[..8] != HEAD_MAGIC {
        return Err(ArchiveError::Malformed("wrong signature"));
    }
    if stream_id.is_some_and(|id| id != head[8..]) {
        return Err(ArchiveError::Malformed("the container belongs to another video"));
    }
    if let Some(dest) = dest {
        match fs::create_dir(dest) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(ArchiveError::DestinationExists(dest.to_owned()));
            }
            Err(e) => return Err(io_at("cannot create", dest)(e)),
        }
    }
    let scratch = dest.map(Scratch::beside).transpose()?;
    let mut counter = 0u64;
    let mut found = Salvaged::default();
    let mut checker = Checker::new();
    let mut dirs: Vec<(PathBuf, Meta)> = Vec::new();
    let mut bytes = 0u64;
    while let Ok([tag]) = read_array::<1>(&mut r) {
        if tag == TOC_MAGIC[0] {
            found.reached_table = true;
            break;
        }
        if tag != TAG_DIR && tag != TAG_FILE {
            return Err(ArchiveError::Malformed("unknown entry type"));
        }
        let flags = if tag == TAG_FILE {
            let Ok([flags]) = read_array::<1>(&mut r) else { break };
            flags
        } else {
            0
        };
        let e = match read_body(&mut r, tag, flags, tag == TAG_FILE) {
            Ok(e) => e,
            // the stream ended inside the record's head: nothing of it can be named
            Err(_) if failed.get() => break,
            Err(err) => return Err(err),
        };
        checker.admit(&e)?;
        let target =
            dest.map(|dest| e.path.split('/').fold(dest.to_owned(), |p, part| p.join(part)));
        if let Some(dest) = dest {
            check_extracted_length(dest, &e.path)?;
        }
        if e.dir {
            visit(&e.path, None);
            if let Some(target) = target {
                fs::create_dir(&target).map_err(io_at("cannot create", &target))?;
                dirs.push((target, e.meta));
            }
            found.dirs += 1;
            continue;
        }
        bytes = bytes.checked_add(e.size).filter(|&t| t <= max_bytes).ok_or(
            ArchiveError::TooLarge { declared: bytes.saturating_add(e.size), limit: max_bytes },
        )?;
        let mut data = (&mut r).take(e.stored);
        let written = match (&target, &scratch) {
            (Some(target), Some(scratch)) => {
                // written beside the destination, never in it: no name in the video can meet it
                counter += 1;
                let part = scratch.path().join(format!("{counter}"));
                match write_file(&mut data, &e, Some(&part)) {
                    Ok(()) => fs::rename(&part, target).map_err(io_at("cannot create", target)),
                    Err(err) => {
                        // `part` was created by this call alone; write_file refuses an existing one
                        let _ = fs::remove_file(&part);
                        Err(err)
                    }
                }
            }
            _ => write_file(&mut data, &e, None),
        };
        match written {
            Ok(()) => {
                if let Some(target) = &target {
                    apply_meta(target, e.meta, false);
                }
                visit(&e.path, Some(e.size));
                found.files.push((e.path.clone(), e.size));
            }
            // the stream ended inside this record: the data that came is not a file
            Err(_) if failed.get() && data.limit() > 0 => {
                let got = e.stored - data.limit();
                found.cut = Some(Cut { path: e.path.clone(), size: e.size, stored: e.stored, got });
                break;
            }
            // anything else (a full disk, a record that breaks a rule) is not a cut stream
            Err(err) => return Err(err),
        }
    }
    for (path, meta) in dirs.into_iter().rev() {
        apply_meta(&path, meta, true);
    }
    Ok(found)
}

/// Like [`salvage`] for a stream that can be searched, whose table is unreadable but whose
/// length is known: a file whose data is lost (`lost` says which read errors mean that, giving
/// the frame) is skipped, and the walk goes on at the next record, whose place the damaged
/// record's own (authenticated) head gives. A loss in a record's head ends the walk, because
/// where the next record starts is then not known (`lost_head`).
///
/// # Errors
///
/// As [`salvage`].
#[allow(clippy::too_many_lines)]
pub fn salvage_seek<R: Read + Seek>(
    input: &mut R,
    dest: &Path,
    max_bytes: u64,
    stream_id: Option<[u8; 8]>,
    lost: &dyn Fn(&io::Error) -> Option<u64>,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Salvaged, ArchiveError> {
    let seek = |r: &mut R, pos: u64| {
        r.seek(SeekFrom::Start(pos)).map(|_| ()).map_err(io_stream("cannot read the container"))
    };
    seek(input, 0)?;
    let head: [u8; 16] = read_array(&mut *input)?;
    if &head[..8] != HEAD_MAGIC {
        return Err(ArchiveError::Malformed("wrong signature"));
    }
    if stream_id.is_some_and(|id| id != head[8..]) {
        return Err(ArchiveError::Malformed("the container belongs to another video"));
    }
    match fs::create_dir(dest) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(ArchiveError::DestinationExists(dest.to_owned()));
        }
        Err(e) => return Err(io_at("cannot create", dest)(e)),
    }
    let scratch = Scratch::beside(dest)?;
    let (mut found, mut checker, mut bytes) = (Salvaged::default(), Checker::new(), 0u64);
    let mut dirs: Vec<(PathBuf, Meta)> = Vec::new();
    let (mut pos, mut counter) = (HEAD_LEN, 0u64);
    loop {
        // getting to the record may already run into the loss: the same as a lost head
        match seek(input, pos) {
            Ok(()) => {}
            Err(ArchiveError::Io { source, .. }) if lost(&source).is_some() => {
                found.lost_head = true;
                break;
            }
            Err(err) => return Err(err),
        }
        let mut r = BufReader::new(&mut *input);
        // the head of a record: a loss or the end of the data here ends the walk
        let head = (|| {
            let [tag] = read_array::<1>(&mut r)?;
            if tag == TOC_MAGIC[0] {
                return Ok(None);
            }
            if tag != TAG_DIR && tag != TAG_FILE {
                return Err(ArchiveError::Malformed("unknown entry type"));
            }
            let flags = if tag == TAG_FILE { read_array::<1>(&mut r)?[0] } else { 0 };
            read_body(&mut r, tag, flags, tag == TAG_FILE).map(Some)
        })();
        let mut e = match head {
            Ok(Some(e)) => e,
            Ok(None) => {
                found.reached_table = true;
                break;
            }
            Err(ArchiveError::Io { source, .. }) if lost(&source).is_some() => {
                found.lost_head = true;
                break;
            }
            Err(err) => return Err(err),
        };
        e.offset = pos;
        checker.admit(&e)?;
        let next = pos.saturating_add(e.record_len());
        let target = e.path.split('/').fold(dest.to_owned(), |p, part| p.join(part));
        check_extracted_length(dest, &e.path)?;
        if e.dir {
            visit(&e.path, None);
            fs::create_dir(&target).map_err(io_at("cannot create", &target))?;
            dirs.push((target, e.meta));
            found.dirs += 1;
            pos = next;
            continue;
        }
        bytes = bytes.checked_add(e.size).filter(|&t| t <= max_bytes).ok_or(
            ArchiveError::TooLarge { declared: bytes.saturating_add(e.size), limit: max_bytes },
        )?;
        counter += 1;
        let part = scratch.path().join(counter.to_string());
        let mut data = (&mut r).take(e.stored);
        let written = write_file(&mut data, &e, Some(&part));
        match written {
            Ok(()) => {
                fs::rename(&part, &target).map_err(io_at("cannot create", &target))?;
                apply_meta(&target, e.meta, false);
                visit(&e.path, Some(e.size));
                found.files.push((e.path.clone(), e.size));
            }
            Err(err) => {
                let _ = fs::remove_file(&part);
                let frame = match &err {
                    ArchiveError::Io { source, .. } => lost(source),
                    _ => None,
                };
                match frame {
                    Some(frame) => found.damaged.push((e.path.clone(), e.size, frame)),
                    None => return Err(err),
                }
            }
        }
        pos = next;
    }
    for (path, meta) in dirs.into_iter().rev() {
        apply_meta(&path, meta, true);
    }
    Ok(found)
}

/// Unpack a whole container read from the start into `dest`, which must not exist.
///
/// Reads the records in order, creating files as it goes, then checks the table
/// against them, the padding for zeros and the trailer. `max_bytes` limits the
/// total size of the files.
///
/// # Errors
///
/// See [`ArchiveError`]. Whatever was created is left for the caller to remove.
#[allow(clippy::too_many_lines)]
pub fn unpack<R: Read>(
    input: R,
    dest: Option<&Path>,
    max_bytes: u64,
    stream_id: Option<[u8; 8]>,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Summary, ArchiveError> {
    let mut r = BufReader::new(input);
    let head: [u8; 16] = read_array(&mut r)?;
    if &head[..8] != HEAD_MAGIC {
        return Err(ArchiveError::Malformed("wrong signature"));
    }
    if stream_id.is_some_and(|id| id != head[8..]) {
        return Err(ArchiveError::Malformed("the container belongs to another video"));
    }
    if let Some(dest) = dest {
        match fs::create_dir(dest) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(ArchiveError::DestinationExists(dest.to_owned()));
            }
            Err(e) => return Err(io_at("cannot create", dest)(e)),
        }
    }
    let mut pos = HEAD_LEN;
    let mut summary = Summary::default();
    let mut checker = Checker::new();
    let mut records: Vec<Entry> = Vec::new();
    let mut dirs: Vec<(PathBuf, Meta)> = Vec::new();
    let toc_offset = loop {
        let [tag] = read_array(&mut r)?;
        if tag == TOC_MAGIC[0] {
            break pos;
        }
        if tag != TAG_DIR && tag != TAG_FILE {
            return Err(ArchiveError::Malformed("unknown entry type"));
        }
        let flags = if tag == TAG_FILE { read_array::<1>(&mut r)?[0] } else { 0 };
        let mut e = read_body(&mut r, tag, flags, tag == TAG_FILE)?;
        e.offset = pos;
        checker.admit(&e)?;
        let target =
            dest.map(|dest| e.path.split('/').fold(dest.to_owned(), |p, part| p.join(part)));
        if let Some(dest) = dest {
            check_extracted_length(dest, &e.path)?;
        }
        visit(&e.path, (!e.dir).then_some(e.size));
        if e.dir {
            if let Some(target) = target {
                fs::create_dir(&target).map_err(io_at("cannot create", &target))?;
                dirs.push((target, e.meta));
            }
            summary.dirs += 1;
        } else {
            summary.bytes = summary.bytes.checked_add(e.size).filter(|&t| t <= max_bytes).ok_or(
                ArchiveError::TooLarge {
                    declared: summary.bytes.saturating_add(e.size),
                    limit: max_bytes,
                },
            )?;
            let mut data = (&mut r).take(e.stored);
            write_file(&mut data, &e, target.as_deref())?;
            if let Some(target) = &target {
                apply_meta(target, e.meta, false);
            }
            summary.files += 1;
        }
        pos = pos.saturating_add(e.record_len());
        records.push(e);
    };
    // the table: its first byte was read already
    if &read_array::<3>(&mut r)? != b"LT2" {
        return Err(ArchiveError::Malformed("unknown entry type"));
    }
    let count = u64::from(u32::from_be_bytes(read_array(&mut r)?));
    if count != big(records.len()) {
        return Err(ArchiveError::Malformed(
            "the table lists another number of entries than the records",
        ));
    }
    let mut used = 8u64;
    for record in &records {
        let [tag, flags] = read_array(&mut r)?;
        let mut e = read_body(&mut r, tag, flags, true)?;
        e.offset = u64::from_be_bytes(read_array(&mut r)?);
        used += 4 + big(e.path.len()) + big(e.extra.len()) + 24;
        let tag_ok = tag == if record.dir { TAG_DIR } else { TAG_FILE };
        if !tag_ok || !same_as_record(&e, record) || e.offset != record.offset {
            return Err(ArchiveError::Malformed("a record differs from the table"));
        }
    }
    // zeros, then the trailer
    let mut at = toc_offset + used;
    let first = loop {
        let [b] = read_array(&mut r)?;
        if b != 0 {
            break b;
        }
        at += 1;
    };
    let mut trailer = [0u8; 16];
    trailer[0] = first;
    r.read_exact(&mut trailer[1..]).map_err(io_stream("cannot read the container"))?;
    let total = at + TRAILER_LEN;
    let mut one = [0u8; 1];
    if r.read(&mut one).map_err(io_stream("cannot read the container"))? != 0 {
        return Err(ArchiveError::Malformed("data after the trailer"));
    }
    let off = u64::from_be_bytes([
        trailer[4],
        trailer[5],
        trailer[6],
        trailer[7],
        trailer[8],
        trailer[9],
        trailer[10],
        trailer[11],
    ]);
    let len = u64::from(u32::from_be_bytes([trailer[12], trailer[13], trailer[14], trailer[15]]));
    if &trailer[..4] != END_MAGIC || off != toc_offset || len != used {
        return Err(ArchiveError::Malformed("the trailer does not match the table"));
    }
    if padded_len(toc_offset + used + TRAILER_LEN) != total || !trailer_in_last_chunk(total) {
        return Err(ArchiveError::Malformed("the padding is not the one the format prescribes"));
    }
    for (path, meta) in dirs.into_iter().rev() {
        apply_meta(&path, meta, true);
    }
    Ok(summary)
}
