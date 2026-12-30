use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use age::secrecy::ExposeSecret;
use anyhow::{Context, Result, anyhow, ensure};
use pellicula_archive::container2;
use pellicula_fec::shares::{combine, recipe, split_secret};

use super::head::{BLOCK, Hash, Head, MAX_SHARES, big, hash};
use crate::keys::{Recipient, recipients_encryptor};
use crate::meter::Meter;
use crate::ops::{Metered, explain, input_size};
use crate::pipe;
use crate::stop::Unfinished;

#[derive(Clone, Debug)]
pub struct ScatterJob {
    pub input: PathBuf,
    pub places: Vec<PathBuf>,
    pub need: usize,
    pub times: bool,
}

#[allow(clippy::large_enum_variant)]
pub enum Lock {
    With(age::Encryptor),
    Shares,
}

#[derive(Clone, Debug)]
pub struct Scattered {
    pub head: Head,
    pub files: u64,
    pub bytes: u64,
    pub paths: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
    pub together: Vec<(PathBuf, PathBuf)>,
}

pub(super) struct Sheet {
    file: Option<File>,
    partial: PathBuf,
    path: PathBuf,
    head: Head,
    settled: bool,
}

impl Sheet {
    pub(super) fn create(path: PathBuf, head: Head) -> Result<Self> {
        let mut name = path.file_name().context("a share needs a name")?.to_os_string();
        name.push(".partial");
        let partial = path.with_file_name(name);
        crate::ops::remove(&partial);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
            .with_context(|| format!("cannot write to {}", path.display()))?;
        file.write_all(&head.to_bytes())
            .with_context(|| format!("cannot write to {}", path.display()))?;
        Ok(Self { file: Some(file), partial, path, head, settled: false })
    }

    pub(super) fn share(&self) -> usize {
        self.head.share
    }

    pub(super) fn record(&mut self, block: &[u8], sums: &[u8], seal: &Hash) -> Result<()> {
        let file = self.file.as_mut().context("the share is closed")?;
        file.write_all(block)
            .and_then(|()| file.write_all(sums))
            .and_then(|()| file.write_all(seal))
            .with_context(|| format!("cannot write to {}", self.path.display()))
    }

    pub(super) fn close(&mut self, sealed: u64) -> Result<()> {
        self.head.sealed = sealed;
        let head = self.head.to_bytes();
        let mut file = self.file.take().context("the share is closed")?;
        file.write_all(&head)
            .and_then(|()| file.seek(SeekFrom::Start(0)))
            .and_then(|_| file.write_all(&head))
            .and_then(|()| file.sync_all())
            .with_context(|| format!("cannot write to {}", self.path.display()))
    }

    pub(super) fn settle(&mut self) -> Result<()> {
        fs::rename(&self.partial, &self.path)
            .with_context(|| format!("cannot write {}", self.path.display()))?;
        self.settled = true;
        Ok(())
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        self.file = None;
        if !self.settled {
            crate::ops::remove(&self.partial);
        }
    }
}

pub(super) fn seal_of(head: &Head, stripe: u64, sums: &[u8]) -> Hash {
    hash(&[&head.id, &stripe.to_be_bytes(), sums])
}

fn fill(source: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buffer.len() {
        match source.read(&mut buffer[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

fn joined<T>(result: thread::Result<T>) -> Result<T> {
    result.map_err(|_| anyhow!("a worker thread stopped"))
}

fn write_stripe(
    sheets: &mut [Sheet],
    recipes: &[Vec<u8>],
    head: &Head,
    stripe: u64,
    data: &[&[u8]],
) -> Result<()> {
    let len = data.first().map_or(0, |block| block.len());
    let made = thread::scope(|scope| {
        let workers: Vec<_> = recipes
            .iter()
            .enumerate()
            .map(|(share, recipe)| {
                scope.spawn(move || -> Result<(Vec<u8>, Hash)> {
                    if let Some(block) = data.get(share) {
                        return Ok((Vec::new(), hash(&[block])));
                    }
                    let mut block = vec![0; len];
                    combine(recipe, data, &mut block)?;
                    let sum = hash(&[&block]);
                    Ok((block, sum))
                })
            })
            .collect();
        workers.into_iter().map(|w| joined(w.join())?).collect::<Result<Vec<_>>>()
    })?;
    let sums: Vec<u8> = made.iter().flat_map(|(_, sum)| *sum).collect();
    let seal = seal_of(head, stripe, &sums);
    thread::scope(|scope| {
        let workers: Vec<_> = sheets
            .iter_mut()
            .zip(&made)
            .enumerate()
            .map(|(share, (sheet, (block, _)))| {
                let block = data.get(share).copied().unwrap_or(block);
                let (sums, seal) = (&sums, &seal);
                scope.spawn(move || sheet.record(block, sums, seal))
            })
            .collect();
        workers.into_iter().try_for_each(|w| joined(w.join())?)
    })
}

#[cfg(windows)]
fn drive_of(place: &Path) -> Option<std::ffi::OsString> {
    use std::path::Component;
    match fs::canonicalize(place).ok()?.components().next()? {
        Component::Prefix(prefix) => Some(prefix.as_os_str().to_ascii_uppercase()),
        _ => None,
    }
}

#[cfg(unix)]
fn drive_of(place: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(place).ok().map(|meta| meta.dev())
}

#[must_use]
pub fn on_one_drive(places: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    let drives: Vec<_> = places.iter().map(|place| drive_of(place)).collect();
    let mut pairs = Vec::new();
    for (at, drive) in drives.iter().enumerate() {
        let first = drives[..at].iter().position(|other| other.is_some() && other == drive);
        if let Some(first) = first {
            pairs.push((places[first].clone(), places[at].clone()));
        }
    }
    pairs
}

fn check_places(places: &[PathBuf], need: usize) -> Result<()> {
    ensure!(
        (2..=MAX_SHARES).contains(&places.len()),
        "give between 2 and {MAX_SHARES} places, each a folder of its own"
    );
    ensure!(
        need >= 1 && need < places.len(),
        "with {} places, the number needed must be between 1 and {}, so that at least one place can \
         be lost",
        places.len(),
        places.len() - 1
    );
    let mut seen = Vec::new();
    for place in places {
        ensure!(place.is_dir(), "{} is not a folder that can be reached", place.display());
        let real = fs::canonicalize(place)
            .with_context(|| format!("cannot look into {}", place.display()))?;
        ensure!(!seen.contains(&real), "{} is given twice", place.display());
        seen.push(real);
    }
    Ok(())
}

fn key_parts(lock: Lock, need: usize, total: usize) -> Result<(age::Encryptor, Vec<Vec<u8>>)> {
    match lock {
        Lock::With(encryptor) => Ok((encryptor, vec![Vec::new(); total])),
        Lock::Shares => {
            let identity = age::pq::Identity::generate();
            let encryptor = recipients_encryptor(&[Recipient::Hybrid(identity.to_public())])?;
            let text = identity.to_string();
            let secret = text.expose_secret().as_bytes();
            let mut random = vec![0; secret.len() * (need - 1)];
            getrandom::fill(&mut random).context("no random numbers from the system")?;
            Ok((encryptor, split_secret(secret, need, total, &random)?))
        }
    }
}

pub fn scatter(job: &ScatterJob, lock: Lock, meter: &Meter) -> Result<Scattered> {
    ensure!(job.input.exists(), "{} does not exist", job.input.display());
    check_places(&job.places, job.need)?;
    let total = job.places.len();
    let (encryptor, parts) = key_parts(lock, job.need, total)?;
    let mut id = [0; 16];
    getrandom::fill(&mut id).context("no random numbers from the system")?;
    let made = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
    let mut head = Head {
        id,
        share: 0,
        need: job.need,
        total,
        block: BLOCK,
        sealed: 1,
        made,
        key_part: Vec::new(),
    };

    meter.set_total(input_size(&job.input));
    let plan = container2::plan(&job.input, job.times).map_err(explain)?;
    let _unfinished = Unfinished::begin();
    let mut sheets = Vec::with_capacity(total);
    for (share, (place, key_part)) in job.places.iter().zip(parts).enumerate() {
        let head = Head { share, key_part, ..head.clone() };
        sheets.push(Sheet::create(place.join(head.file_name()), head)?);
    }
    let data_shares: Vec<usize> = (0..job.need).collect();
    let recipes =
        (0..total).map(|share| recipe(&data_shares, share)).collect::<Result<Vec<_>, _>>()?;

    let (sealed_out, mut sealed_in) = pipe::pipe();
    let sealed = thread::scope(|scope| -> Result<u64> {
        let plan = &plan;
        let sealing = scope.spawn(move || -> Result<()> {
            let mut sealed = encryptor.wrap_output(sealed_out)?;
            container2::write(plan, super::stream_id(&id), Metered::new(&mut sealed, meter))
                .map_err(explain)?;
            sealed.finish()?.close();
            Ok(())
        });
        let cut = (|| -> Result<u64> {
            let mut buffer =
                vec![0; usize::try_from(head.stripe_bytes()).context("too many places")?];
            let mut sealed = 0;
            for stripe in 0.. {
                let got = fill(&mut sealed_in, &mut buffer)?;
                if got == 0 {
                    break;
                }
                meter.check()?;
                let len = got.div_ceil(job.need);
                buffer[got..len * job.need].fill(0);
                let data: Vec<&[u8]> = buffer[..len * job.need].chunks(len).collect();
                write_stripe(&mut sheets, &recipes, &head, stripe, &data)?;
                sealed += big(got);
                if got < buffer.len() {
                    break;
                }
            }
            Ok(sealed)
        })();
        drop(sealed_in);
        let packed = joined(sealing.join())?;
        match (cut, packed) {
            (Ok(sealed), Ok(())) => Ok(sealed),
            (Err(e), Err(packing)) if crate::ops::was_cut_off(&e) => Err(packing),
            (Err(e), _) | (Ok(_), Err(e)) => Err(e),
        }
    })?;

    thread::scope(|scope| {
        let workers: Vec<_> =
            sheets.iter_mut().map(|sheet| scope.spawn(move || sheet.close(sealed))).collect();
        workers.into_iter().try_for_each(|w| joined(w.join())?)
    })?;
    let mut settled: Vec<PathBuf> = Vec::new();
    for sheet in &mut sheets {
        if let Err(e) = sheet.settle() {
            for path in &settled {
                crate::ops::remove(path);
            }
            return Err(e);
        }
        settled.push(sheet.path.clone());
    }
    head.sealed = sealed;
    Ok(Scattered {
        head,
        files: plan.summary.files,
        bytes: plan.summary.bytes,
        paths: settled,
        skipped: plan.skipped.clone(),
        together: on_one_drive(&job.places),
    })
}
