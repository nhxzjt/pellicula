//! Random access to the body frames of a video (FORMAT-2.md, chapter 6).
//!
//! [`SeekSource`] answers "give me body frame `seq`" by jumping to the place
//! where that frame should be, reading a few frames, and correcting the guess
//! by the sequence numbers it reads. The guess is a straight line through two
//! known frames; a video that was cut, re-timed or has lost frames makes the
//! line wrong, and the numbers read correct it. After a bounded number of
//! jumps it scans from the last frame known to lie before the one asked for.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;

use crate::reader2::{BodySource, StreamInfo, VideoSource};

/// Video frames read forward, rather than jumping, to reach a frame that lies this close ahead.
const FORWARD: u64 = 150;
/// Jumps before a scan.
const MAX_JUMPS: u32 = 8;
/// Decoded frames kept for later requests.
const KEEP: usize = 1024;

/// Opens the frames of a video from a time on.
pub trait VideoAt {
    /// The frames, as luma pictures in video order.
    type Frames: Iterator<Item = io::Result<Vec<u8>>>;

    /// Frames from `start` seconds into the video on.
    ///
    /// # Errors
    ///
    /// Whatever the player fails with.
    fn open_at(&mut self, start: f64) -> io::Result<Self::Frames>;
}

/// A body frame whose place in the video is known: seconds from the start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// Seconds into the video.
    pub time: f64,
    /// Sequence number of the body frame.
    pub seq: u64,
}

/// What a [`SeekSource`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeekStats {
    /// Video frames taken from the player.
    pub video_frames: u64,
    /// Times the player was started at some place.
    pub jumps: u32,
    /// Jumps that had to fall back to a scan.
    pub scans: u32,
}

struct Reading<F> {
    src: VideoSource<F>,
    last: Option<u64>,
}

enum Pump {
    Found(Option<Vec<u8>>),
    Absent,
    Short,
}

/// Body frames of a video by sequence number, reading only what is needed.
pub struct SeekSource<V: VideoAt> {
    video: V,
    info: StreamInfo,
    first: Anchor,
    last: Anchor,
    fps: f64,
    duration: f64,
    margin: f64,
    per_seq: f64,
    cur: Option<Reading<V::Frames>>,
    retired: u64,
    recent: HashMap<u64, Option<Vec<u8>>>,
    order: VecDeque<u64>,
    holes: BTreeMap<u64, u64>,
    stats: SeekStats,
}

impl<V: VideoAt> SeekSource<V> {
    /// A source over `video`, of which two body frames are known: `first` and `last`
    /// (the first and the last body frame found), a frame rate and a duration in seconds.
    #[must_use]
    pub fn new(
        video: V,
        info: StreamInfo,
        first: Anchor,
        last: Anchor,
        fps: f64,
        duration: f64,
    ) -> Self {
        let fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
        let span = last.seq.saturating_sub(first.seq).max(1);
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
        let per_seq = ((last.time - first.time) * fps / span as f64).max(1.0);
        let margin = (12.0 + 3.0 * f64::from(info.hold)) / fps;
        Self {
            video,
            info,
            first,
            last,
            fps,
            duration,
            margin,
            per_seq,
            cur: None,
            retired: 0,
            recent: HashMap::new(),
            order: VecDeque::new(),
            holes: BTreeMap::new(),
            stats: SeekStats::default(),
        }
    }

    /// What was done so far.
    #[must_use]
    pub fn stats(&self) -> SeekStats {
        let mut s = self.stats;
        s.video_frames = self.retired + self.cur.as_ref().map_or(0, |c| c.src.stats().video_frames);
        s
    }

    fn remember(&mut self, seq: u64, body: Option<Vec<u8>>) {
        if body.is_none() && self.recent.contains_key(&seq) {
            return;
        }
        if self.recent.insert(seq, body).is_none() {
            self.order.push_back(seq);
            while self.order.len() > KEEP {
                if let Some(old) = self.order.pop_front() {
                    self.recent.remove(&old);
                }
            }
        }
    }

    fn is_in_hole(&self, seq: u64) -> bool {
        self.holes.range(..=seq).next_back().is_some_and(|(_, &end)| seq < end)
    }

    fn retire(&mut self) {
        if let Some(c) = self.cur.take() {
            self.retired += c.src.stats().video_frames;
        }
    }

    fn open(&mut self, start: f64) -> io::Result<()> {
        self.retire();
        let at = start.clamp(0.0, self.duration.max(0.0));
        let frames = self.video.open_at(at)?;
        self.stats.jumps += 1;
        self.cur = Some(Reading { src: VideoSource::new(frames, self.info.clone()), last: None });
        Ok(())
    }

    fn read_one(&mut self) -> io::Result<Option<(u64, Option<Vec<u8>>)>> {
        let Some(open) = self.cur.as_mut() else { return Ok(None) };
        let got = open.src.next_body()?;
        match &got {
            Some((s, _)) => open.last = Some(*s),
            None => self.retire(),
        }
        Ok(got)
    }

    /// Read forward from the open reading until `seq` is reached or passed, or `limit` video frames are used.
    fn pump(&mut self, seq: u64, limit: u64) -> io::Result<Pump> {
        let stop =
            self.cur.as_ref().map_or(0, |c| c.src.stats().video_frames).saturating_add(limit);
        loop {
            let before = match &self.cur {
                None => return Ok(Pump::Absent),
                Some(c) if c.src.stats().video_frames > stop => return Ok(Pump::Short),
                Some(c) => c.last,
            };
            match self.read_one()? {
                None => {
                    self.remember(seq, None);
                    return Ok(Pump::Absent);
                }
                Some((s, body)) => {
                    self.remember(s, body.clone());
                    if s == seq {
                        return Ok(Pump::Found(body));
                    }
                    if s > seq {
                        // the frames between the one before and this one are not in the video
                        let from = before.filter(|&b| b < seq).map_or(seq, |b| b + 1);
                        let end = self.holes.entry(from).or_insert(s);
                        *end = s.max(*end);
                        return Ok(Pump::Absent);
                    }
                }
            }
        }
    }

    fn locate(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        let (mut lo, mut hi) = (self.first, self.last);
        for _ in 0..MAX_JUMPS {
            #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
            let est = if hi.seq > lo.seq {
                lo.time
                    + (seq.saturating_sub(lo.seq)) as f64 * (hi.time - lo.time)
                        / (hi.seq - lo.seq) as f64
            } else {
                lo.time
            };
            let start = (est - self.margin).max(0.0);
            self.open(start)?;
            let Some((found, body)) = self.read_one()? else { break };
            self.remember(found, body.clone());
            if found == seq {
                return Ok(body);
            }
            if found > seq {
                if start <= lo.time {
                    // nothing between the frame known to lie before and this one: lost
                    self.remember(seq, None);
                    return Ok(None);
                }
                hi = Anchor { time: start, seq: found };
                continue;
            }
            match self.pump(seq, FORWARD)? {
                Pump::Found(body) => return Ok(body),
                Pump::Absent => return Ok(None),
                Pump::Short => {
                    let used = self.cur.as_ref().map_or(0, |c| c.src.stats().video_frames);
                    let reached = self.cur.as_ref().and_then(|c| c.last).unwrap_or(found);
                    #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
                    let time = start + used as f64 / self.fps;
                    lo = Anchor { time, seq: reached };
                }
            }
        }
        self.stats.scans += 1;
        self.open((lo.time - self.margin).max(0.0))?;
        match self.pump(seq, u64::MAX)? {
            Pump::Found(body) => Ok(body),
            Pump::Absent | Pump::Short => Ok(None),
        }
    }
}

impl<V: VideoAt> BodySource for SeekSource<V> {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        if let Some(hit) = self.recent.get(&seq) {
            return Ok(hit.clone());
        }
        if self.is_in_hole(seq) {
            return Ok(None);
        }
        if seq < self.first.seq || seq > self.last.seq {
            return Ok(None);
        }
        if let Some(last) = self.cur.as_ref().and_then(|c| c.last) {
            #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
            let near = seq > last && (seq - last) as f64 * self.per_seq <= FORWARD as f64;
            if near {
                match self.pump(seq, FORWARD * 2)? {
                    Pump::Found(body) => return Ok(body),
                    Pump::Absent => return Ok(None),
                    Pump::Short => {}
                }
            }
        }
        self.locate(seq)
    }

    fn sequential(&self) -> bool {
        false
    }
}
