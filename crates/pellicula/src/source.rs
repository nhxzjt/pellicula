//! The byte stream stored in a video, as a reader.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::path::PathBuf;

use anyhow::{Result, ensure};
use pellicula_codec::{DecodeStats, FRAME_LEN, Gap, StreamDecoder};

use crate::ffmpeg::VideoReader;
use crate::meter::Meter;
use crate::probe;

/// Pulls frames from a video as bytes are asked for, so memory use does not
/// grow with the video.
pub(crate) struct VideoSource<'m> {
    ffmpeg: OsString,
    meter: &'m Meter,
    /// Videos not opened yet.
    rest: VecDeque<PathBuf>,
    video: Option<VideoReader>,
    decoder: Option<StreamDecoder<Vec<u8>>>,
    frame: Vec<u8>,
    ready: Vec<u8>,
    at: usize,
    stats: Option<DecodeStats>,
    starts: Vec<(u64, PathBuf)>,
    read: u64,
    held: (u64, u64),
}

impl<'m> VideoSource<'m> {
    /// Read `inputs` one after the other as a single stream, counting video
    /// frames on `meter` and stopping when it is cancelled.
    pub(crate) fn open(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &'m Meter) -> Result<Self> {
        for input in inputs {
            ensure!(input.is_file(), "{} is not a file", input.display());
        }
        let counts: Option<Vec<u64>> =
            inputs.iter().map(|input| probe::frame_count(ffmpeg, input)).collect();
        if let Some(total) = counts.map(|counts| counts.iter().sum()) {
            meter.set_total(total);
        }
        let mut rest: VecDeque<PathBuf> = inputs.iter().cloned().collect();
        let first = rest.pop_front().ok_or_else(|| anyhow::anyhow!("no video given"))?;
        Ok(Self {
            ffmpeg: ffmpeg.to_owned(),
            meter,
            rest,
            video: Some(VideoReader::open(ffmpeg, &first)?),
            decoder: Some(StreamDecoder::new(Vec::new())),
            frame: vec![0; FRAME_LEN],
            ready: Vec::new(),
            at: 0,
            stats: None,
            starts: vec![(0, first)],
            read: 0,
            held: (0, 0),
        })
    }

    /// Decode more of the video into `ready`. Returns `false` at the end.
    fn refill(&mut self) -> io::Result<bool> {
        self.ready.clear();
        self.at = 0;
        loop {
            let (Some(video), Some(decoder)) = (&mut self.video, &mut self.decoder) else {
                return Ok(false);
            };
            self.meter.check()?;
            if video.read(&mut self.frame).map_err(io::Error::other)? {
                self.meter.add(1);
                self.read += 1;
                video.show_on(self.meter, &self.frame);
                let pushed = decoder.push_frame(&self.frame);
                note_gaps(self.meter, &self.starts, &decoder.take_gaps());
                pushed.map_err(io::Error::other)?;
                std::mem::swap(&mut self.ready, decoder.get_mut());
                if !self.ready.is_empty() {
                    self.held = (self.held.1, self.read);
                }
                return Ok(true);
            }
            // Ask FFmpeg first: if it failed, a stream that looks incomplete
            // is only a consequence.
            if let Some(ended) = self.video.take() {
                ended.finish().map_err(io::Error::other)?;
            }
            if let Some(next) = self.rest.pop_front() {
                self.video =
                    Some(VideoReader::open(&self.ffmpeg, &next).map_err(io::Error::other)?);
                self.starts.push((self.read, next));
                continue;
            }
            // End of the last video: the stream must be complete.
            if let Some(mut decoder) = self.decoder.take() {
                let closed = decoder.close();
                note_gaps(self.meter, &self.starts, &decoder.take_gaps());
                closed.map_err(io::Error::other)?;
                let (rest, stats) = decoder.finish().map_err(io::Error::other)?;
                self.ready = rest;
                self.held = (self.held.1, self.read);
                self.stats = Some(stats);
            }
            return Ok(true);
        }
    }

    /// Confirm that everything was consumed and report what was seen.
    pub(crate) fn finish(mut self) -> Result<DecodeStats> {
        let mut extra = [0u8; 1];
        ensure!(self.read(&mut extra)? == 0, "unexpected data after the end of the stream");
        self.stats.ok_or_else(|| anyhow::anyhow!("the video was not read to its end"))
    }
}

const DATA_SHARE: (u64, u64) = (7, 8);

fn note_place(source: &VideoSource<'_>) {
    let Some(window) = source.meter.window() else { return };
    let (Ok(at), Ok(all)) = (u64::try_from(source.at), u64::try_from(source.ready.len())) else {
        return;
    };
    let (from, to) = source.held;
    let frame = from + (to - from) * at * DATA_SHARE.0 / (all.max(1) * DATA_SHARE.1);
    if let Some((start, path)) = source.starts.iter().rfind(|(start, _)| *start <= frame) {
        window.stand(path, frame - start);
    }
}

fn note_gaps(meter: &Meter, starts: &[(u64, PathBuf)], gaps: &[Gap]) {
    let Some(window) = meter.window() else { return };
    for gap in gaps {
        if let Some((start, path)) = starts.iter().rfind(|(start, _)| *start <= gap.at) {
            window.hurt_at(path, gap.at - start, gap.missing, gap.is_lost);
        }
    }
}

impl Read for VideoSource<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.ready.len() {
            if !self.refill()? {
                return Ok(0);
            }
        }
        let rest = &self.ready[self.at..];
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        self.at += n;
        note_place(self);
        Ok(n)
    }
}
