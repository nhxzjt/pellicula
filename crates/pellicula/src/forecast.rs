#![allow(missing_docs)]

use std::fs;
use std::path::Path;

use pellicula_codec::{COPY_PARITY, Layout, Plan2};

use crate::ops::EncodeJob;
use crate::padding::padded_len;

const AGE_HEADER: u64 = 2600;
const AGE_CHUNK: u64 = 65_536;
const AGE_TAG: u64 = 16;
const ENTRY: u64 = 128;
const LZ4_BLOCK: u64 = 16_384;
const FIXED: u64 = 256;
const LEADER_BYTES: u64 = 1_700_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub names: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Longest {
    pub seconds: u64,
    pub videos: u64,
    pub bytes: Option<u64>,
}

fn bytes_a_frame(job: &EncodeJob) -> Option<u64> {
    if job.crf != 12 {
        return None;
    }
    match (job.cell, job.hold) {
        (4, 1) => Some(72_000),
        (8, 1) => Some(13_400),
        (8, 3) => Some(5_300),
        _ => None,
    }
}

#[must_use]
pub fn weigh(input: &Path) -> Contents {
    let mut found = Contents::default();
    let name = input.file_name().map_or(0, |n| length(n.len()));
    let mut waiting = vec![(input.to_owned(), name)];
    while let Some((path, stored)) = waiting.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.is_file() {
            found.files += 1;
            found.bytes += meta.len();
        } else if meta.is_dir() {
            found.folders += 1;
            for entry in fs::read_dir(&path).into_iter().flatten().filter_map(Result::ok) {
                waiting.push((entry.path(), stored + 1 + length(entry.file_name().len())));
            }
        } else {
            continue;
        }
        found.names += stored;
    }
    found
}

#[must_use]
pub fn longest(job: &EncodeJob, contents: &Contents) -> Option<Longest> {
    let layout = Layout::from_profile(job.cell)?;
    let payload = length(layout.payload_len()).max(1);
    let (hold, fps) = (u64::from(job.hold), u64::from(job.fps).max(1));
    let names = contents.names * if job.format == 2 { 2 } else { 1 };
    let entries = (contents.files + contents.folders) * ENTRY;
    let packed = contents.bytes + contents.bytes / LZ4_BLOCK + names + entries + FIXED;
    let padded = padded_len(packed);
    let sealed = padded + (padded / AGE_CHUNK + 1) * AGE_TAG + AGE_HEADER;
    let data = sealed.div_ceil(payload).max(1);
    let drawn = if job.format == 2 {
        let copy = AGE_HEADER.div_ceil(payload) + u64::from(COPY_PARITY);
        Plan2::new(job.group_data, job.group_parity, job.depth, data)?.total_frames() + copy
    } else {
        data + data.div_ceil(u64::from(job.group_data).max(1)) * u64::from(job.group_parity)
    };
    let shown = drawn * hold;
    let limit = job.volume_frames.filter(|&frames| frames > 0);
    let videos = limit.map_or(1, |frames| shown.div_ceil((frames / hold).max(1) * hold));
    let has_leader = job.format == 2 && job.leader;
    let leaders = if has_leader { videos } else { 0 };
    let leading = crate::cards::leader_frames(job.fps) * leaders;
    let more_key_frames = if job.format == 2 { 103 } else { 100 };
    let bytes = bytes_a_frame(job)
        .map(|each| shown * each * more_key_frames / 100 + leaders * LEADER_BYTES);
    Some(Longest { seconds: (shown + leading).div_ceil(fps), videos, bytes })
}

fn length(of: usize) -> u64 {
    u64::try_from(of).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Preset;

    #[test]
    fn the_contents_of_a_folder_are_counted_without_following_links() {
        let dir = std::env::temp_dir().join(format!("pellicula-weigh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("album/sub")).unwrap();
        fs::write(dir.join("album/a"), [0u8; 10]).unwrap();
        fs::write(dir.join("album/sub/b"), [0u8; 5]).unwrap();
        let found = weigh(&dir.join("album"));
        assert_eq!((found.files, found.folders, found.bytes), (2, 2, 15));
        assert_eq!(found.names, 5 + 7 + 9 + 11);
        assert_eq!(weigh(&dir.join("nothing")), Contents::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn more_bytes_or_a_slower_speed_make_a_longer_video() {
        let of = |preset, bytes| {
            let job = EncodeJob::new("in".into(), "out.mp4".into(), preset);
            let contents = Contents { files: 1, bytes, ..Contents::default() };
            longest(&job, &contents).unwrap().seconds
        };
        assert!(of(Preset::Fast, 1 << 30) > of(Preset::Fast, 1 << 20));
        assert!(of(Preset::Safe, 1 << 30) > 11 * of(Preset::Fast, 1 << 30));
        let mut split = EncodeJob::new("in".into(), "out.mp4".into(), Preset::Fast);
        split.split_every(1);
        let contents = Contents { files: 1, bytes: 100 << 20, ..Contents::default() };
        assert_eq!(longest(&split, &contents).unwrap().videos, 6);
    }
}
