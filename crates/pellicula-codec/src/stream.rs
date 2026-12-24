//! Byte stream to frames and back.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};
use std::thread;

use pellicula_format::header::MAX_GROUP;
use pellicula_format::{GroupError, Header, HeaderError, Layout, frame, group};

use crate::modem::{self, Accumulator, FRAME_LEN};

/// How a stream is laid out and protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodeParams {
    /// Body cell geometry.
    pub layout: Layout,
    /// Data frames per group, 1 to 255.
    pub group_data: u8,
    /// Parity frames per group. Any this many frames of a group may be lost.
    pub group_parity: u8,
    /// Random identifier that ties the frames of this stream together.
    pub stream_id: [u8; 8],
}

/// Why encoding stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum EncodeError {
    /// Reading the input failed.
    Io(io::Error),
    /// The parameters break the format rules.
    Params(HeaderError),
    /// The input needs more frames than a stream can number.
    TooLong,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read input: {e}"),
            Self::Params(e) => write!(f, "invalid encoding parameters: {e}"),
            Self::TooLong => f.write_str("input is too long for one stream"),
        }
    }
}

impl std::error::Error for EncodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Params(e) => Some(e),
            Self::TooLong => None,
        }
    }
}

impl From<io::Error> for EncodeError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Threads used for the per-frame work.
pub(crate) fn workers() -> usize {
    thread::available_parallelism().map_or(1, |n| n.get().min(16))
}

/// Apply `work` to every item, on several threads, keeping the order.
pub(crate) fn parallel_map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = workers();
    if threads <= 1 || items.len() <= 1 {
        return items.iter().map(work).collect();
    }
    let work = &work;
    thread::scope(|scope| {
        let running: Vec<_> = items
            .chunks(items.len().div_ceil(threads))
            .map(|part| scope.spawn(move || part.iter().map(work).collect::<Vec<R>>()))
            .collect();
        running
            .into_iter()
            .flat_map(|thread| {
                thread.join().unwrap_or_else(|cause| std::panic::resume_unwind(cause))
            })
            .collect()
    })
}

/// Reads bytes and yields luma frames. Memory use is one group of payloads,
/// whatever the input size.
pub struct StreamEncoder<R> {
    reader: R,
    params: EncodeParams,
    group: u32,
    /// One byte read ahead to learn whether the last group was the final one.
    carry: Option<u8>,
    consumed: u64,
    queue: VecDeque<(Header, Vec<u8>)>,
    /// Frames drawn ahead, several at a time.
    drawn: VecDeque<Vec<u8>>,
    done: bool,
}

impl<R: Read> StreamEncoder<R> {
    /// Start encoding `reader`.
    ///
    /// # Errors
    ///
    /// [`EncodeError::Params`] if the group shape is invalid.
    pub fn new(reader: R, params: EncodeParams) -> Result<Self, EncodeError> {
        // Encoding a header once validates the group shape.
        Header {
            profile: params.layout.profile(),
            stream_id: params.stream_id,
            sequence: 0,
            group_data: params.group_data,
            group_parity: params.group_parity,
            stream_len: None,
        }
        .encode()
        .map_err(EncodeError::Params)?;
        Ok(Self {
            reader,
            params,
            group: 0,
            carry: None,
            consumed: 0,
            queue: VecDeque::new(),
            drawn: VecDeque::new(),
            done: false,
        })
    }

    /// The next frame, [`FRAME_LEN`] luma bytes, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`EncodeError::Io`] if the input fails, [`EncodeError::TooLong`] if
    /// the frame numbering is exhausted.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, EncodeError> {
        if let Some(luma) = self.drawn.pop_front() {
            return Ok(Some(luma));
        }
        if self.queue.is_empty() && !self.done {
            self.fill_group()?;
        }
        let batch: Vec<_> = (0..workers()).map_while(|_| self.queue.pop_front()).collect();
        let layout = self.params.layout;
        for luma in parallel_map(&batch, |(header, payload)| {
            // Lengths were fixed when the group was built, so these cannot fail.
            let body = frame::encode_body(layout, payload).map_err(|_| EncodeError::TooLong)?;
            let header = header.encode().map_err(EncodeError::Params)?;
            Ok::<_, EncodeError>(modem::render(layout, &header, &body))
        }) {
            self.drawn.push_back(luma?);
        }
        Ok(self.drawn.pop_front())
    }

    fn fill_group(&mut self) -> Result<(), EncodeError> {
        let frame_len = self.params.layout.payload_len();
        let data = usize::from(self.params.group_data);
        let parity = usize::from(self.params.group_parity);

        let mut buf = vec![0u8; data * frame_len];
        let mut filled = 0;
        if let Some(byte) = self.carry.take() {
            buf[0] = byte;
            filled = 1;
        }
        filled += read_full(&mut self.reader, &mut buf[filled..])?;
        let mut is_final = filled < buf.len();
        if !is_final {
            let mut ahead = [0u8; 1];
            if read_full(&mut self.reader, &mut ahead)? == 1 {
                self.carry = Some(ahead[0]);
            } else {
                is_final = true;
            }
        }
        self.consumed += u64::try_from(filled).map_err(|_| EncodeError::TooLong)?;
        self.done = is_final;

        let used = filled.div_ceil(frame_len).max(1);
        let frames: Vec<Vec<u8>> =
            buf.chunks_exact(frame_len).take(used).map(<[u8]>::to_vec).collect();
        let checks = group::parity_frames(&frames, parity).map_err(|_| EncodeError::TooLong)?;

        let group_len = u32::from(self.params.group_data) + u32::from(self.params.group_parity);
        let base = self.group.checked_mul(group_len).ok_or(EncodeError::TooLong)?;
        base.checked_add(group_len).ok_or(EncodeError::TooLong)?;
        for (index, payload) in (0u32..).zip(frames.into_iter().chain(checks)) {
            let header = Header {
                profile: self.params.layout.profile(),
                stream_id: self.params.stream_id,
                sequence: base + index,
                group_data: self.params.group_data,
                group_parity: self.params.group_parity,
                stream_len: is_final.then_some(self.consumed),
            };
            self.queue.push_back((header, payload));
        }
        self.group = self.group.checked_add(1).ok_or(EncodeError::TooLong)?;
        Ok(())
    }
}

fn read_full(reader: &mut impl Read, mut buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while !buf.is_empty() {
        match reader.read(buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                buf = &mut buf[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

/// Why decoding stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum DecodeError {
    /// Writing the output failed.
    Io(io::Error),
    /// A frame passed to the decoder is not [`FRAME_LEN`] bytes.
    WrongFrameSize,
    /// No frame of any stream was found.
    NoStream,
    /// A group lost more frames than its parity can rebuild.
    GroupLost {
        /// Index of the group, counting from zero.
        group: u32,
        /// What was missing.
        cause: GroupError,
    },
    /// The video ended before the end of the stream.
    Truncated,
    /// The frames describe a stream that cannot exist.
    Inconsistent,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot write output: {e}"),
            Self::WrongFrameSize => f.write_str("frame has the wrong size"),
            Self::NoStream => f.write_str("no pellicula data found in the video"),
            Self::GroupLost { group, cause } => write!(f, "group {group} is lost: {cause}"),
            Self::Truncated => f.write_str("the video ends before the data does"),
            Self::Inconsistent => f.write_str("the frames contradict each other"),
        }
    }
}

impl std::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            // `GroupLost` already prints its cause; listing it again as a
            // source would show it twice.
            _ => None,
        }
    }
}

impl From<io::Error> for DecodeError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// The stream a picture belongs to, if it is a readable frame of one.
#[must_use]
pub fn stream_id_of(luma: &[u8]) -> Option<[u8; 8]> {
    (luma.len() == FRAME_LEN)
        .then(|| modem::read_header(luma))
        .flatten()
        .map(|(header, _)| header.stream_id)
}

/// What the decoder saw. Useful for judging how close a video is to failing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeStats {
    /// Video frames given to the decoder.
    pub video_frames: u64,
    /// Video frames whose header could not be read.
    pub unreadable_headers: u64,
    /// Video frames that belong to another stream or contradict this one.
    pub foreign_frames: u64,
    /// Distinct data or parity frames whose body was read correctly.
    pub good_frames: u64,
    /// Distinct frames whose body was beyond repair.
    pub bad_frames: u64,
    /// Data frames rebuilt from parity frames.
    pub rebuilt_frames: u64,
    /// The most frames any one group was missing, out of its parity count.
    pub worst_group_missing: u32,
    /// Bytes written.
    pub bytes: u64,
    /// Body cell edge in pixels, 0 until a stream is found.
    pub cell: u8,
    /// Data frames per group.
    pub group_data: u8,
    /// Parity frames per group.
    pub group_parity: u8,
}

struct Locked {
    layout: Layout,
    stream_id: [u8; 8],
    group_data: u8,
    group_parity: u8,
}

struct Group {
    frames: Vec<Option<Vec<u8>>>,
    seen: Vec<Option<u64>>,
    /// `Some` when this is the final group.
    stream_len: Option<u64>,
}

struct Pending {
    header: Header,
    threshold: f32,
    sum: Accumulator,
    at: u64,
}

#[allow(missing_docs)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub at: u64,
    pub missing: u64,
    pub is_lost: bool,
}

fn gaps_in(seen: &[Option<u64>], is_lost: bool) -> Vec<Gap> {
    let first = seen.iter().flatten().next().copied().unwrap_or(0);
    let mut before = None;
    let mut gaps: Vec<Gap> = Vec::new();
    for slot in seen {
        match (slot, gaps.last_mut()) {
            (Some(at), _) => before = Some(*at),
            (None, Some(gap)) if Some(gap.at) == before.map_or(Some(first), |b| Some(b + 1)) => {
                gap.missing += 1;
            }
            (None, _) => {
                let at = before.map_or(first, |b| b + 1);
                gaps.push(Gap { at, missing: 1, is_lost });
            }
        }
    }
    gaps
}

/// Takes luma frames in display order and writes the stream they carry.
pub struct StreamDecoder<W> {
    out: W,
    locked: Option<Locked>,
    pending: Option<Pending>,
    /// Frames seen in full, waiting to be read several at a time.
    waiting: Vec<Pending>,
    group: Option<Group>,
    next_group: u32,
    finished: bool,
    stats: DecodeStats,
    gaps: Vec<Gap>,
    last_placed: u64,
}

impl<W: Write> StreamDecoder<W> {
    /// Start decoding into `out`.
    pub fn new(out: W) -> Self {
        Self {
            out,
            locked: None,
            pending: None,
            waiting: Vec::new(),
            group: None,
            next_group: 0,
            finished: false,
            stats: DecodeStats::default(),
            gaps: Vec::new(),
            last_placed: 0,
        }
    }

    #[allow(missing_docs)]
    pub fn take_gaps(&mut self) -> Vec<Gap> {
        std::mem::take(&mut self.gaps)
    }

    /// The output, for callers that drain it between frames.
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.out
    }

    /// Give the decoder the next video frame.
    ///
    /// # Errors
    ///
    /// Any [`DecodeError`]. After an error the decoder must not be used again.
    pub fn push_frame(&mut self, luma: &[u8]) -> Result<(), DecodeError> {
        if luma.len() != FRAME_LEN {
            return Err(DecodeError::WrongFrameSize);
        }
        self.stats.video_frames += 1;
        if self.finished {
            return Ok(());
        }
        let Some((header, threshold)) = modem::read_header(luma) else {
            self.stats.unreadable_headers += 1;
            return Ok(());
        };
        if !self.belongs(&header) {
            self.stats.foreign_frames += 1;
            return Ok(());
        }
        match &mut self.pending {
            Some(pending) if pending.header == header => pending.sum.add(luma),
            _ => {
                let at = self.stats.video_frames - 1;
                let next = Pending { header, threshold, sum: Accumulator::new(luma), at };
                self.waiting.extend(self.pending.replace(next));
                if self.waiting.len() >= workers() {
                    self.read_waiting()?;
                }
            }
        }
        Ok(())
    }

    /// Declare the end of the video, finish the stream and return the output.
    ///
    /// # Errors
    ///
    /// [`DecodeError::NoStream`] if nothing was found, [`DecodeError::Truncated`]
    /// if the stream's end is missing, or any error of [`Self::push_frame`].
    pub fn finish(mut self) -> Result<(W, DecodeStats), DecodeError> {
        self.close()?;
        Ok((self.out, self.stats))
    }

    #[allow(missing_docs, clippy::missing_errors_doc)]
    pub fn close(&mut self) -> Result<(), DecodeError> {
        self.waiting.extend(self.pending.take());
        self.read_waiting()?;
        if self.locked.is_none() {
            return Err(DecodeError::NoStream);
        }
        if !self.finished {
            match &self.group {
                Some(group) if group.stream_len.is_some() => self.complete_group()?,
                _ => return Err(DecodeError::Truncated),
            }
        }
        self.out.flush()?;
        Ok(())
    }

    /// Lock onto the first readable stream; afterwards accept only its frames.
    fn belongs(&mut self, header: &Header) -> bool {
        if let Some(l) = &self.locked {
            return l.stream_id == header.stream_id
                && l.layout.profile() == header.profile
                && l.group_data == header.group_data
                && l.group_parity == header.group_parity;
        }
        let Some(layout) = Layout::from_profile(header.profile) else { return false };
        self.stats.cell = header.profile;
        self.stats.group_data = header.group_data;
        self.stats.group_parity = header.group_parity;
        self.locked = Some(Locked {
            layout,
            stream_id: header.stream_id,
            group_data: header.group_data,
            group_parity: header.group_parity,
        });
        true
    }

    /// Read the bodies of all waiting frames, in parallel, then place them
    /// in order.
    fn read_waiting(&mut self) -> Result<(), DecodeError> {
        let waiting = std::mem::take(&mut self.waiting);
        let Some(layout) = self.locked.as_ref().map(|locked| locked.layout) else {
            return Ok(());
        };
        let oldest = self.next_group;
        let bodies = parallel_map(&waiting, |frame| {
            // A late copy of a frame from a finished group is not worth reading.
            (frame.header.group_index() >= oldest).then(|| frame.sum.body(layout, frame.threshold))
        });
        for (frame, body) in waiting.iter().zip(bodies) {
            if let Some(body) = body {
                self.place(frame.header, body.ok(), frame.at)?;
            }
        }
        Ok(())
    }

    fn place(
        &mut self,
        header: Header,
        payload: Option<Vec<u8>>,
        at: u64,
    ) -> Result<(), DecodeError> {
        let Some(locked) = &self.locked else { return Ok(()) };
        let group_index = header.group_index();
        if self.finished || group_index < self.next_group {
            return Ok(());
        }
        let Some(payload) = payload else {
            self.stats.bad_frames += 1;
            return Ok(());
        };
        let group_len = usize::from(locked.group_data) + usize::from(locked.group_parity);

        // The video has moved on: everything before this group must be complete now.
        while self.next_group < group_index {
            self.complete_group()?;
            if self.finished {
                return Ok(());
            }
        }
        let group = self.group.get_or_insert_with(|| Group {
            frames: vec![None; group_len],
            seen: vec![None; group_len],
            stream_len: header.stream_len,
        });
        if group.stream_len != header.stream_len {
            self.stats.foreign_frames += 1;
            return Ok(());
        }
        let index =
            usize::try_from(header.index_in_group()).map_err(|_| DecodeError::Inconsistent)?;
        if let Some(slot) = group.frames.get_mut(index) {
            if slot.is_none() {
                *slot = Some(payload);
                group.seen[index] = Some(at);
                self.last_placed = at;
                self.stats.good_frames += 1;
            }
        }
        Ok(())
    }

    /// Rebuild and write group `next_group`.
    fn complete_group(&mut self) -> Result<(), DecodeError> {
        let locked = self.locked.as_ref().ok_or(DecodeError::NoStream)?;
        let index = self.next_group;
        let frame_len = locked.layout.payload_len();
        let parity = usize::from(locked.group_parity);
        let full = usize::from(locked.group_data);
        let lost = |cause| DecodeError::GroupLost { group: index, cause };
        let Some(mut group) = self.group.take() else {
            self.gaps.push(Gap {
                at: self.last_placed,
                missing: u64::try_from(full + parity).unwrap_or(u64::MAX),
                is_lost: true,
            });
            return Err(lost(GroupError::TooManyMissing { missing: full + parity, parity }));
        };

        // Bytes of this group to write, and how many data frames hold them.
        let (wanted, data) = match group.stream_len {
            None => (full * frame_len, full),
            Some(stream_len) => {
                let remaining = stream_len
                    .checked_sub(self.stats.bytes)
                    .and_then(|r| usize::try_from(r).ok())
                    .filter(|&r| r <= full * frame_len)
                    .ok_or(DecodeError::Inconsistent)?;
                (remaining, remaining.div_ceil(frame_len).max(1))
            }
        };
        debug_assert!(data + parity <= MAX_GROUP);
        group.frames.truncate(data + parity);

        let missing = group.frames.iter().filter(|f| f.is_none()).count();
        let missing_data = group.frames.iter().take(data).filter(|f| f.is_none()).count();
        if missing > 0 {
            self.gaps.extend(gaps_in(&group.seen[..data + parity], missing > parity));
        }
        group::rebuild(&mut group.frames, data, frame_len).map_err(lost)?;
        self.stats.rebuilt_frames += u64::try_from(missing_data).unwrap_or(u64::MAX);
        self.stats.worst_group_missing =
            self.stats.worst_group_missing.max(u32::try_from(missing).unwrap_or(u32::MAX));

        let mut left = wanted;
        for payload in group.frames.iter().take(data).flatten() {
            let take = left.min(payload.len());
            self.out.write_all(&payload[..take])?;
            left -= take;
        }
        self.stats.bytes += u64::try_from(wanted).unwrap_or(u64::MAX);
        self.finished = group.stream_len.is_some();
        self.next_group = index.checked_add(1).ok_or(DecodeError::Inconsistent)?;
        Ok(())
    }
}
