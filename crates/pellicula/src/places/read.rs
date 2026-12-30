use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, anyhow, ensure};
use pellicula_archive::container2::{Entry, Index, Scratch};
use pellicula_fec::shares::{combine, join_secret, recipe, secret_for};

use super::head::{HASH, HEAD, Hash, Head, big, hash};
use super::write::{Sheet, seal_of};
use super::{Found, Looked, stream_id};
use crate::meter::Meter;
use crate::ops::{explain, into_place, open_stream_seekable};
use crate::stop::Unfinished;

const KEY_TRIES: usize = 500;

pub struct Vault {
    head: Head,
    pieces: Vec<Piece>,
    outsiders: Vec<PathBuf>,
}

struct Piece {
    path: PathBuf,
    place: PathBuf,
    head: Head,
    file: File,
    ends_whole: bool,
}

type Part = (usize, Vec<u8>);

struct Key {
    text: Vec<u8>,
    parts: Vec<Part>,
}

impl Key {
    fn part_for(&self, share: usize) -> Option<Vec<u8>> {
        let set: Vec<(usize, &[u8])> =
            self.parts.iter().map(|(n, part)| (*n, part.as_slice())).collect();
        secret_for(&set, share).ok()
    }
}

struct Row {
    block: Vec<u8>,
    sum: Hash,
    sums: Vec<u8>,
}

struct Stripe {
    sums: Vec<u8>,
    blocks: Vec<Option<Vec<u8>>>,
    whole: Vec<bool>,
}

#[derive(Debug)]
struct Lost {
    stripe: u64,
    whole: usize,
    need: usize,
}

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "stretch {} of the archive is whole in {} shares, and {} are needed",
            self.stripe + 1,
            self.whole,
            self.need
        )
    }
}

impl std::error::Error for Lost {}

pub enum Unlock {
    With(Vec<Box<dyn age::Identity>>),
    Shares,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareState {
    pub share: usize,
    pub path: Option<PathBuf>,
    pub damaged: u64,
    pub ends_whole: bool,
    pub key_whole: bool,
}

impl ShareState {
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.path.is_some() && self.damaged == 0 && self.ends_whole && self.key_whole
    }
}

#[derive(Clone, Debug)]
pub struct Checked {
    pub head: Head,
    pub shares: Vec<ShareState>,
    pub stretches: u64,
    pub lost_stretches: u64,
    pub can_lose: usize,
    pub outsiders: Vec<PathBuf>,
}

impl Checked {
    #[must_use]
    pub fn opens(&self) -> bool {
        self.lost_stretches == 0
            && (!self.head.key_in_shares() || self.shares.iter().any(|s| s.key_whole))
    }

    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.outsiders.is_empty()
            && self.shares.iter().all(ShareState::is_whole)
            && self.shares.len() == self.head.total
    }
}

#[derive(Clone, Debug)]
pub struct Mended {
    pub written: Vec<(usize, PathBuf)>,
    pub without_place: Vec<usize>,
    pub checked: Checked,
}

#[derive(Clone, Debug)]
pub struct Gathered {
    pub files: u64,
    pub bytes: u64,
    pub lost: Vec<(String, u64)>,
}

fn joined<T>(result: thread::Result<T>) -> io::Result<T> {
    result.map_err(|_| io::Error::other("a worker thread stopped"))
}

fn ends_whole(file: &mut File, head: &Head) -> bool {
    let expected = head.to_bytes();
    let len = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let mut copy = |at| {
        let mut bytes = vec![0; HEAD];
        file.seek(SeekFrom::Start(at)).is_ok()
            && file.read_exact(&mut bytes).is_ok()
            && bytes == expected
    };
    len == head.file_len() && copy(0) && copy(len - big(HEAD))
}

fn choices(from: usize, take: usize, visit: &mut impl FnMut(&[usize]) -> bool) {
    let mut chosen: Vec<usize> = (0..take).collect();
    if take > from {
        return;
    }
    loop {
        if visit(&chosen) {
            return;
        }
        let Some(at) = (0..take).rev().find(|&at| chosen[at] < from - take + at) else { return };
        chosen[at] += 1;
        for next in at + 1..take {
            chosen[next] = chosen[next - 1] + 1;
        }
    }
}

impl Row {
    fn fits(&self, share: usize) -> bool {
        self.sums.get(share * HASH..(share + 1) * HASH).is_some_and(|sum| *sum == self.sum)
    }
}

impl Vault {
    pub(super) fn open(found: &[Found]) -> Result<Self> {
        let most = found
            .iter()
            .max_by_key(|a| found.iter().filter(|b| a.head.same_archive(&b.head)).count())
            .context("no share of this archive")?;
        let mut pieces = Vec::new();
        let mut outsiders = Vec::new();
        for share in found {
            if !share.head.same_archive(&most.head) {
                outsiders.push(share.path.clone());
                continue;
            }
            let mut file = File::open(&share.path)
                .with_context(|| format!("cannot open {}", share.path.display()))?;
            let ends_whole = ends_whole(&mut file, &share.head);
            pieces.push(Piece {
                path: share.path.clone(),
                place: share.place.clone(),
                head: share.head.clone(),
                file,
                ends_whole,
            });
        }
        pieces.sort_by_key(|piece| piece.head.share);
        Ok(Self { head: most.head.clone(), pieces, outsiders })
    }

    #[must_use]
    pub fn head(&self) -> &Head {
        &self.head
    }

    #[must_use]
    pub fn shares_here(&self) -> usize {
        (0..self.head.total).filter(|&n| self.pieces.iter().any(|p| p.head.share == n)).count()
    }

    fn row(&self, piece: &Piece, stripe: u64) -> Option<Row> {
        let len = self.head.block_len(stripe);
        let mut block = vec![0; len];
        let mut sums = vec![0; self.head.total * HASH];
        let mut seal = [0; HASH];
        let mut file = &piece.file;
        file.seek(SeekFrom::Start(self.head.offset(stripe))).ok()?;
        file.read_exact(&mut block).ok()?;
        file.read_exact(&mut sums).ok()?;
        file.read_exact(&mut seal).ok()?;
        let sum = hash(&[&block]);
        if seal_of(&self.head, stripe, &sums) != seal {
            sums.clear();
        }
        Some(Row { block, sum, sums })
    }

    fn rows(&self, stripe: u64, wanted: &[usize]) -> io::Result<Vec<Option<Row>>> {
        thread::scope(|scope| {
            let workers: Vec<_> = wanted
                .iter()
                .map(|&at| scope.spawn(move || self.row(&self.pieces[at], stripe)))
                .collect();
            workers.into_iter().map(|w| joined(w.join())).collect()
        })
    }

    fn agreed_sums(&self, rows: &[Option<Row>]) -> Option<Vec<u8>> {
        let told: Vec<&Vec<u8>> =
            rows.iter().flatten().map(|row| &row.sums).filter(|sums| !sums.is_empty()).collect();
        let votes = |sums: &Vec<u8>| told.iter().filter(|other| **other == sums).count();
        let best = told.iter().max_by_key(|sums| votes(sums))?;
        let count = votes(best);
        (count == told.len() || count >= self.head.need).then(|| (*best).clone())
    }

    fn settle(&self, stripe: u64, rows: Vec<Option<Row>>) -> io::Result<Stripe> {
        let total = self.head.total;
        let sums = self.agreed_sums(&rows);
        let mut blocks: Vec<Option<Vec<u8>>> = vec![None; total];
        let mut whole = vec![false; rows.len()];
        if let Some(sums) = &sums {
            for (at, row) in rows.into_iter().enumerate() {
                let Some(row) = row else { continue };
                let share = self.pieces[at].head.share;
                if row.sum[..] == sums[share * HASH..(share + 1) * HASH] {
                    whole[at] = row.sums == *sums;
                    blocks[share] = Some(row.block);
                }
            }
        }
        let good = blocks.iter().flatten().count();
        match sums {
            Some(sums) if good >= self.head.need => Ok(Stripe { sums, blocks, whole }),
            _ => Err(io::Error::other(Lost { stripe, whole: good, need: self.head.need })),
        }
    }

    fn stripe(&self, stripe: u64, all: bool) -> io::Result<Stripe> {
        let everyone: Vec<usize> = (0..self.pieces.len()).collect();
        if !all {
            let mut few: Vec<usize> = Vec::new();
            for at in 0..self.pieces.len() {
                let known = |&n: &usize| self.pieces[n].head.share == self.pieces[at].head.share;
                if few.len() < self.head.need && !few.iter().any(known) {
                    few.push(at);
                }
            }
            let mut rows: Vec<Option<Row>> = everyone.iter().map(|_| None).collect();
            for (at, row) in few.iter().zip(self.rows(stripe, &few)?) {
                rows[*at] = row;
            }
            let told: Vec<&Vec<u8>> = rows.iter().flatten().map(|row| &row.sums).collect();
            let is_plain = told.len() == self.head.need
                && told.iter().all(|sums| *sums == told[0] && !sums.is_empty());
            if is_plain {
                if let Ok(found) = self.settle(stripe, rows) {
                    return Ok(found);
                }
            }
        }
        self.settle(stripe, self.rows(stripe, &everyone)?)
    }

    fn block_of(&self, found: &Stripe, share: usize) -> io::Result<Vec<u8>> {
        if let Some(block) = &found.blocks[share] {
            return Ok(block.clone());
        }
        let have: Vec<(usize, &[u8])> = found
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(n, block)| block.as_deref().map(|block| (n, block)))
            .take(self.head.need)
            .collect();
        let numbers: Vec<usize> = have.iter().map(|(n, _)| *n).collect();
        let blocks: Vec<&[u8]> = have.iter().map(|(_, block)| *block).collect();
        let mut out = vec![0; blocks.first().map_or(0, |block| block.len())];
        recipe(&numbers, share)
            .and_then(|recipe| combine(&recipe, &blocks, &mut out))
            .map_err(io::Error::other)?;
        if hash(&[&out])[..] != found.sums[share * HASH..(share + 1) * HASH] {
            return Err(io::Error::other(format!("share {} cannot be made again", share + 1)));
        }
        Ok(out)
    }

    fn data(&self, stripe: u64) -> io::Result<Vec<u8>> {
        let found = self.stripe(stripe, false)?;
        let blocks: Vec<Vec<u8>> = thread::scope(|scope| {
            let found = &found;
            let workers: Vec<_> = (0..self.head.need)
                .map(|share| scope.spawn(move || self.block_of(found, share)))
                .collect();
            workers.into_iter().map(|w| joined(w.join())?).collect::<io::Result<_>>()
        })?;
        let mut data = blocks.concat();
        let left = self.head.sealed - stripe * self.head.stripe_bytes();
        data.truncate(usize::try_from(left).unwrap_or(usize::MAX));
        Ok(data)
    }

    fn key(&self) -> Option<Key> {
        let mut parts: Vec<Part> = Vec::new();
        for piece in &self.pieces {
            let part = (piece.head.share, piece.head.key_part.clone());
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
        let mut found = None;
        let mut tries = 0;
        choices(parts.len(), self.head.need, &mut |chosen| {
            tries += 1;
            let set: Vec<(usize, &[u8])> =
                chosen.iter().map(|&at| (parts[at].0, parts[at].1.as_slice())).collect();
            let text = join_secret(&set)
                .ok()
                .filter(|text| crate::keys::keys_in(text).is_ok_and(|keys| !keys.is_empty()));
            if let Some(text) = text {
                let parts = chosen.iter().map(|&at| parts[at].clone()).collect();
                found = Some(Key { text, parts });
            }
            found.is_some() || tries >= KEY_TRIES
        });
        found
    }

    fn identities(&self, unlock: Unlock) -> Result<Vec<Box<dyn age::Identity>>> {
        match unlock {
            Unlock::With(identities) => Ok(identities),
            Unlock::Shares => {
                ensure!(self.head.key_in_shares(), "this archive needs its password or key file");
                ensure!(
                    self.shares_here() >= self.head.need,
                    "{} of the {} parts needed are here",
                    self.shares_here(),
                    self.head.need
                );
                let key = self.key().context(
                    "the key cannot be put together: one of these shares was changed by somebody",
                )?;
                crate::keys::keys_in(&key.text).context("the key in the shares is not a key")
            }
        }
    }

    fn stream<'a>(&'a self, unlock: Unlock, meter: &'a Meter) -> Result<impl Read + Seek + 'a> {
        ensure!(
            self.shares_here() >= self.head.need,
            "{} of the {} parts needed are here; add the folder of another part",
            self.shares_here(),
            self.head.need
        );
        let identities = self.identities(unlock)?;
        open_stream_seekable(Sealed { vault: self, at: 0, held: None, meter }, &identities)
    }

    fn table<R: Read + Seek>(&self, stream: &mut R) -> Result<(Index, Vec<Entry>)> {
        let total = stream.seek(SeekFrom::End(0))?;
        let index = Index::open(stream, total, Some(stream_id(&self.head.id))).map_err(explain)?;
        let mut entries = Vec::new();
        index
            .entries(stream, |entry| {
                entries.push(entry);
                Ok(())
            })
            .map_err(explain)?;
        Ok((index, entries))
    }

    pub fn list(
        &self,
        unlock: Unlock,
        meter: &Meter,
        mut visit: impl FnMut(&str, Option<u64>),
    ) -> Result<(u64, u64)> {
        let mut stream = self.stream(unlock, meter)?;
        let (_, entries) = self.table(&mut stream)?;
        let mut sum = (0, 0_u64);
        for entry in &entries {
            visit(&entry.path, (!entry.dir).then_some(entry.size));
            if !entry.dir {
                sum = (sum.0 + 1, sum.1.saturating_add(entry.size));
            }
        }
        Ok(sum)
    }

    pub fn gather(
        &self,
        unlock: Unlock,
        output: &Path,
        only: &[String],
        max_bytes: u64,
        meter: &Meter,
    ) -> Result<Gathered> {
        ensure!(!output.exists(), "{} already exists", output.display());
        let mut stream = self.stream(unlock, meter)?;
        let (index, entries) = self.table(&mut stream)?;
        let picked: Vec<&Entry> = if only.is_empty() {
            entries.iter().collect()
        } else {
            crate::f2::select(&entries, only)?
        };
        let bytes: u64 = picked.iter().fold(0, |sum, e| sum.saturating_add(e.size));
        ensure!(
            bytes <= max_bytes,
            "the files need {} MB, more than the {} MB that may be written",
            bytes >> 20,
            max_bytes >> 20
        );
        meter.set_total(picked.iter().fold(0, |sum, e| sum.saturating_add(e.stored)));
        let mut gathered = Gathered { files: 0, bytes: 0, lost: Vec::new() };
        into_place(output, |partial| {
            fs::create_dir(partial)
                .with_context(|| format!("cannot create {}", partial.display()))?;
            let scratch = Scratch::beside(partial).map_err(explain)?;
            let spot =
                |e: &Entry| e.path.split('/').fold(partial.to_owned(), |p, part| p.join(part));
            for (n, entry) in picked.iter().enumerate().filter(|(_, e)| !e.dir) {
                meter.check()?;
                let target = spot(entry);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .with_context(|| format!("cannot create {}", parent.display()))?;
                }
                let part = scratch.path().join(n.to_string());
                match index.extract(&mut stream, entry, &part).map_err(explain) {
                    Ok(()) => {
                        fs::rename(&part, &target)
                            .with_context(|| format!("cannot create {}", target.display()))?;
                        gathered.files += 1;
                        gathered.bytes += entry.size;
                    }
                    Err(e) if is_lost(&e) => {
                        crate::ops::remove(&part);
                        gathered.lost.push((entry.path.clone(), entry.size));
                    }
                    Err(e) => return Err(e),
                }
            }
            ensure!(
                gathered.files > 0 || gathered.lost.is_empty(),
                "no file could be given back whole: too many of the shares are damaged"
            );
            for entry in picked.iter().rev().filter(|e| e.dir) {
                index.extract(&mut stream, entry, &spot(entry)).map_err(explain)?;
            }
            Ok(())
        })?;
        Ok(gathered)
    }

    pub fn check(&self, meter: &Meter) -> Result<Checked> {
        let stretches = self.head.stripes();
        meter.set_total(self.head.sealed);
        let everyone: Vec<usize> = (0..self.pieces.len()).collect();
        let mut damaged = vec![0_u64; self.pieces.len()];
        let mut lost_stretches = 0;
        let mut least = usize::MAX;
        for stripe in 0..stretches {
            meter.check()?;
            let rows = self.rows(stripe, &everyone)?;
            let alone: Vec<bool> = self
                .pieces
                .iter()
                .zip(&rows)
                .map(|(piece, row)| row.as_ref().is_some_and(|row| row.fits(piece.head.share)))
                .collect();
            let whole = if let Ok(found) = self.settle(stripe, rows) {
                least = least.min(found.blocks.iter().flatten().count());
                found.whole
            } else {
                lost_stretches += 1;
                least = 0;
                alone
            };
            for (count, whole) in damaged.iter_mut().zip(whole) {
                *count += u64::from(!whole);
            }
            meter.add(big(self.head.block_len(stripe)) * big(self.head.need));
        }
        let key = if self.head.key_in_shares() { self.key() } else { None };
        let key_whole = |piece: &Piece| match &key {
            None => !self.head.key_in_shares(),
            Some(key) => key.part_for(piece.head.share).as_ref() == Some(&piece.head.key_part),
        };
        let mut shares: Vec<ShareState> = self
            .pieces
            .iter()
            .zip(&damaged)
            .map(|(piece, &damaged)| ShareState {
                share: piece.head.share,
                path: Some(piece.path.clone()),
                damaged,
                ends_whole: piece.ends_whole,
                key_whole: key_whole(piece),
            })
            .collect();
        let missing: Vec<usize> =
            (0..self.head.total).filter(|n| shares.iter().all(|s| s.share != *n)).collect();
        shares.extend(missing.into_iter().map(|share| ShareState {
            share,
            path: None,
            damaged: stretches,
            ends_whole: false,
            key_whole: false,
        }));
        shares.sort_by_key(|state| state.share);
        if self.head.key_in_shares() {
            let good = (0..self.head.total)
                .filter(|n| shares.iter().any(|s| s.share == *n && s.key_whole))
                .count();
            least = least.min(good);
        }
        Ok(Checked {
            head: self.head.clone(),
            shares,
            stretches,
            lost_stretches,
            can_lose: least.saturating_sub(self.head.need),
            outsiders: self.outsiders.clone(),
        })
    }

    pub fn mend(self, looked: &Looked, meter: &Meter) -> Result<Mended> {
        let checked = self.check(meter)?;
        ensure!(
            checked.opens(),
            "{} of {} stretches are whole in fewer than {} shares: these places cannot make the \
             missing parts again. Bring one more place",
            checked.lost_stretches,
            checked.stretches,
            self.head.need
        );
        let mut targets: Vec<(usize, PathBuf)> = Vec::new();
        let whole = |n: usize| checked.shares.iter().any(|s| s.share == n && s.is_whole());
        for state in &checked.shares {
            if let Some(path) = state.path.as_ref().filter(|_| !state.is_whole()) {
                targets.push((state.share, path.clone()));
            }
        }
        let mut empty = looked
            .places
            .iter()
            .filter(|place| self.pieces.iter().all(|piece| piece.place != **place));
        let mut without_place = Vec::new();
        for share in 0..self.head.total {
            if whole(share) || targets.iter().any(|(n, _)| *n == share) {
                continue;
            }
            match empty.next() {
                Some(place) => {
                    let head = Head { share, ..self.head.clone() };
                    targets.push((share, place.join(head.file_name())));
                }
                None => without_place.push(share),
            }
        }
        if targets.is_empty() {
            return Ok(Mended { written: Vec::new(), without_place, checked });
        }
        let written = targets.clone();
        self.write_again(targets, meter)?;
        Ok(Mended { written, without_place, checked })
    }

    fn write_again(self, targets: Vec<(usize, PathBuf)>, meter: &Meter) -> Result<()> {
        let key = if self.head.key_in_shares() {
            Some(self.key().context("the key cannot be put together")?)
        } else {
            None
        };
        let _unfinished = Unfinished::begin();
        let mut sheets = Vec::new();
        for (share, path) in targets {
            let key_part = match &key {
                None => Vec::new(),
                Some(key) => key.part_for(share).context("the key part cannot be made again")?,
            };
            sheets.push(Sheet::create(path, Head { share, key_part, ..self.head.clone() })?);
        }
        let sealed = self.head.sealed;
        meter.set_total(sealed.saturating_mul(2));
        for stripe in 0..self.head.stripes() {
            meter.check()?;
            let found = self.stripe(stripe, false)?;
            let seal = seal_of(&self.head, stripe, &found.sums);
            thread::scope(|scope| {
                let (vault, found, seal) = (&self, &found, &seal);
                let workers: Vec<_> = sheets
                    .iter_mut()
                    .map(|sheet| {
                        scope.spawn(move || -> Result<()> {
                            let block = vault.block_of(found, sheet.share())?;
                            sheet.record(&block, &found.sums, seal)
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .try_for_each(|w| w.join().map_err(|_| anyhow!("a worker thread stopped"))?)
            })?;
            meter.add(big(self.head.block_len(stripe)) * big(self.head.need));
        }
        for sheet in &mut sheets {
            sheet.close(sealed)?;
        }
        drop(self);
        sheets.iter_mut().try_for_each(Sheet::settle)
    }
}

fn is_lost(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<Lost>()
            || cause
                .downcast_ref::<io::Error>()
                .and_then(io::Error::get_ref)
                .is_some_and(<dyn std::error::Error + Send + Sync>::is::<Lost>)
    })
}

struct Sealed<'a> {
    vault: &'a Vault,
    at: u64,
    held: Option<(u64, Vec<u8>)>,
    meter: &'a Meter,
}

impl Read for Sealed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let head = &self.vault.head;
        if self.at >= head.sealed || buf.is_empty() {
            return Ok(0);
        }
        let stripe = self.at / head.stripe_bytes();
        if self.held.as_ref().is_none_or(|(held, _)| *held != stripe) {
            self.meter.check()?;
            let data = self.vault.data(stripe)?;
            self.meter.add(big(data.len()));
            self.held = Some((stripe, data));
        }
        let Some((_, data)) = &self.held else { return Ok(0) };
        let from = usize::try_from(self.at % head.stripe_bytes()).map_err(io::Error::other)?;
        let part = data.get(from..).unwrap_or_default();
        let n = part.len().min(buf.len());
        buf[..n].copy_from_slice(&part[..n]);
        self.at += big(n);
        Ok(n)
    }
}

impl Seek for Sealed<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let from = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.vault.head.sealed.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = from.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::choices;

    #[test]
    fn every_choice_is_visited_once() {
        let mut seen = Vec::new();
        choices(5, 3, &mut |chosen| {
            seen.push(chosen.to_vec());
            false
        });
        assert_eq!(seen.len(), 10);
        seen.dedup();
        assert_eq!(seen.len(), 10);
        choices(2, 3, &mut |_| panic!("too few to choose from"));
        let mut once = 0;
        choices(2, 2, &mut |_| {
            once += 1;
            false
        });
        assert_eq!(once, 1);
    }
}
