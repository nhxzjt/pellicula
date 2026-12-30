use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{Context as _, Result};
use eframe::egui::Context;
use pellicula::film::{Cells, Film};
use pellicula::forecast::{self, Contents};
use pellicula::keys::{self, KeyKind, SecretString};
use pellicula::meter::{Meter, is_cancelled};
use pellicula::ops::{self, EncodeJob, Encoded, Health, LossReport, Recovered};
use pellicula::places::{self, Checked, Gathered, Mended, ScatterJob, Scattered, Unlock};
use pellicula::reason::{Reason, reason};

use crate::gate::{Bytes, read_start};

const HEIGHT: u16 = 1080;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Task {
    Make,
    Back,
    Check,
    Places,
    Download,
    Keys,
}

pub(crate) const TASKS: [Task; 6] =
    [Task::Make, Task::Back, Task::Check, Task::Places, Task::Download, Task::Keys];

#[derive(Clone, Debug, Default)]
pub(crate) struct Tools {
    pub(crate) ffmpeg: Option<PathBuf>,
    pub(crate) yt_dlp: Option<PathBuf>,
}

impl Tools {
    fn ffmpeg(&self) -> OsString {
        self.ffmpeg.clone().map_or_else(|| "ffmpeg".into(), PathBuf::into_os_string)
    }

    fn yt_dlp(&self) -> OsString {
        self.yt_dlp.clone().map_or_else(|| "yt-dlp".into(), PathBuf::into_os_string)
    }
}

#[derive(Clone)]
pub(crate) enum Secret {
    Password(SecretString),
    Key { path: PathBuf, password: Option<SecretString> },
}

impl Secret {
    pub(crate) fn is_key(&self) -> bool {
        matches!(self, Self::Key { .. })
    }

    fn opens(&self) -> Result<Vec<Box<dyn keys::Identity>>> {
        match self {
            Self::Password(password) => Ok(keys::passphrase_identities(password.clone())),
            Self::Key { path, password } => {
                keys::read_identities_asking(std::slice::from_ref(path), &mut |_| {
                    password.clone().context("the key is locked with a password")
                })
            }
        }
    }

    fn locks(&self) -> Result<keys::Encryptor> {
        match self {
            Self::Password(password) => Ok(keys::passphrase_encryptor(password.clone())),
            Self::Key { path, .. } => keys::recipients_encryptor(&keys::read_recipients(path)?),
        }
    }
}

pub(crate) enum Work {
    Make { job: EncodeJob, lock: Secret },
    Show { videos: Vec<PathBuf>, secret: Secret },
    Take { videos: Vec<PathBuf>, secret: Secret, to: PathBuf, choice: Choice },
    Check { videos: Vec<PathBuf>, secret: Option<Secret>, format: Option<u8> },
    Download { address: String, to: PathBuf },
    NewKey { path: PathBuf, password: Option<SecretString> },
    Scatter { job: ScatterJob, secret: Option<Secret> },
    Gather { places: Vec<PathBuf>, which: Option<String>, secret: Option<Secret>, to: PathBuf },
    Care { places: Vec<PathBuf>, which: Option<String> },
    Mend { places: Vec<PathBuf>, which: Option<String> },
}

#[derive(Clone, Debug)]
pub(crate) enum Choice {
    All,
    Direct(Vec<String>),
    AfterReading { drop: Vec<String> },
}

impl Work {
    pub(crate) fn task(&self) -> Task {
        match self {
            Self::Make { .. } => Task::Make,
            Self::Show { .. } | Self::Take { .. } => Task::Back,
            Self::Check { .. } => Task::Check,
            Self::Download { .. } => Task::Download,
            Self::NewKey { .. } => Task::Keys,
            Self::Scatter { .. } | Self::Gather { .. } | Self::Care { .. } | Self::Mend { .. } => {
                Task::Places
            }
        }
    }

    fn with_key(&self) -> bool {
        match self {
            Self::Show { secret, .. }
            | Self::Take { secret, .. }
            | Self::Gather { secret: Some(secret), .. }
            | Self::Check { secret: Some(secret), .. } => secret.is_key(),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Making,
    Listing,
    Taking,
    Checking,
    Fetching,
    Keying,
    Cutting,
    Reading,
    Mending,
}

#[derive(Debug)]
pub(crate) struct Listed {
    pub(crate) entries: Vec<(String, Option<u64>)>,
    pub(crate) found: Recovered,
}

#[derive(Debug)]
pub(crate) enum Outcome {
    Made(Encoded),
    Listed(Listed),
    Taken { found: Recovered, to: PathBuf },
    Checked { health: Health, report: Option<LossReport>, video: Option<PathBuf> },
    KeyMade { path: PathBuf },
    Scattered(Scattered),
    Gathered { got: Gathered, to: PathBuf },
    Cared(Checked),
    Mended(Mended),
    Stopped,
    Failed { reason: Reason, text: String, with_key: bool, left: Option<PathBuf> },
}

pub(crate) struct Job {
    pub(crate) task: Task,
    pub(crate) doing: Doing,
    pub(crate) meters: Vec<Arc<Meter>>,
    pub(crate) started: Instant,
    pub(crate) is_stopping: bool,
    pub(crate) cells: Option<Arc<Cells>>,
    pub(crate) film: Film,
    pub(crate) expected: f64,
    pub(crate) result: Receiver<Outcome>,
    pub(crate) thread: Option<JoinHandle<()>>,
}

impl Job {
    pub(crate) fn start(ctx: &Context, tools: &Tools, work: Work, expected: f64) -> Self {
        let task = work.task();
        let doing = match &work {
            Work::Make { .. } => Doing::Making,
            Work::Show { .. } => Doing::Listing,
            Work::NewKey { .. } => Doing::Keying,
            Work::Take { .. } | Work::Gather { .. } => Doing::Taking,
            Work::Scatter { .. } => Doing::Cutting,
            Work::Care { .. } => Doing::Reading,
            Work::Mend { .. } => Doing::Mending,
            Work::Check { .. } => Doing::Checking,
            Work::Download { .. } => Doing::Fetching,
        };
        let count = if doing == Doing::Fetching { 2 } else { 1 };
        let meters: Vec<_> = (0..count).map(|_| Arc::new(Meter::with_window())).collect();
        let (send, result) = channel();
        let (own_meters, own_tools, own_ctx) = (meters.clone(), tools.clone(), ctx.clone());
        let thread = thread::Builder::new().name("job".to_owned()).spawn(move || {
            let _ = send.send(run(&own_tools, &work, &own_meters));
            own_ctx.request_repaint();
        });
        Self {
            task,
            doing,
            meters,
            started: Instant::now(),
            is_stopping: false,
            cells: None,
            film: Film::default(),
            expected,
            result,
            thread: thread.ok(),
        }
    }

    pub(crate) fn stop(&mut self) {
        self.is_stopping = true;
        for meter in &self.meters {
            meter.cancel();
        }
    }

    pub(crate) fn poll(&mut self) -> Option<Outcome> {
        if let Some(meter) = self.meter().cloned() {
            if let Some(cells) = meter.cells() {
                self.cells = Some(cells);
            }
            let film = meter.film();
            if !film.reels.is_empty() {
                self.film = film;
            }
        }
        let outcome = match self.result.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Outcome::Failed {
                reason: Reason::Other,
                text: "the job ended without a result".to_owned(),
                with_key: false,
                left: None,
            },
        };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        Some(outcome)
    }

    pub(crate) fn meter(&self) -> Option<&Arc<Meter>> {
        self.meters
            .iter()
            .rev()
            .find(|m| m.done() > 0 || m.cells().is_some())
            .or(self.meters.first())
    }

    pub(crate) fn doing(&self) -> Doing {
        let is_second = self.meters.get(1).is_some_and(|m| m.done() > 0 || m.cells().is_some());
        if is_second { Doing::Checking } else { self.doing }
    }
}

fn run(tools: &Tools, work: &Work, meters: &[Arc<Meter>]) -> Outcome {
    let left = match work {
        Work::Take { to, .. } | Work::Gather { to, .. } => Some(to),
        _ => None,
    };
    attempt(tools, work, meters).unwrap_or_else(|error| {
        if is_cancelled(&error) {
            return Outcome::Stopped;
        }
        Outcome::Failed {
            reason: reason(&error),
            text: format!("{error:#}"),
            with_key: work.with_key(),
            left: left.filter(|to| to.exists()).cloned(),
        }
    })
}

fn attempt(tools: &Tools, work: &Work, meters: &[Arc<Meter>]) -> Result<Outcome> {
    let ffmpeg = tools.ffmpeg();
    let meter = meters.first().context("no meter")?;
    Ok(match work {
        Work::Make { job, lock } => Outcome::Made(ops::encode(&ffmpeg, job, lock.locks()?, meter)?),
        Work::Show { videos, secret } => {
            let mut entries = Vec::new();
            let found = ops::list(&ffmpeg, videos, &secret.opens()?, meter, |path, size| {
                entries.push((path.to_owned(), size));
            })?;
            Outcome::Listed(Listed { entries, found })
        }
        Work::Take { videos, secret, to, choice } => {
            let limit = ops::default_limit(to).unwrap_or(u64::MAX);
            let opens = secret.opens()?;
            let found = match choice {
                Choice::All => ops::decode(&ffmpeg, videos, to, &opens, limit, meter)?,
                Choice::Direct(only) => {
                    ops::decode_only(&ffmpeg, videos, to, only, &opens, limit, meter)?
                }
                Choice::AfterReading { drop } => {
                    let mut found = None;
                    ops::into_place(to, |partial| {
                        let mut all = ops::decode(&ffmpeg, videos, partial, &opens, limit, meter)?;
                        leave_out(partial, drop, &mut all)?;
                        found = Some(all);
                        Ok(())
                    })?;
                    found.context("nothing was read")?
                }
            };
            Outcome::Taken { found, to: to.clone() }
        }
        Work::Check { videos, secret, format } => {
            let opens = secret.as_ref().map_or_else(|| Ok(Vec::new()), Secret::opens)?;
            let (health, report) = check(&ffmpeg, videos, &opens, *format, meter)?;
            Outcome::Checked { health, report, video: None }
        }
        Work::Download { address, to } => {
            let mut checked = None;
            ops::into_place(to, |partial| {
                ops::fetch_watched(&ffmpeg, &tools.yt_dlp(), address, partial, HEIGHT, meter)?;
                let checking = meters.get(1).unwrap_or(meter);
                let videos = [partial.to_owned()];
                let format = ops::look(&ffmpeg, &videos, checking).ok().flatten();
                match check(&ffmpeg, &videos, &[], format, checking) {
                    Err(error) if is_cancelled(&error) => Err(error),
                    result => {
                        checked = Some(result);
                        Ok(())
                    }
                }
            })?;
            let (health, report) = checked.context("nothing was checked")??;
            Outcome::Checked { health, report, video: Some(to.clone()) }
        }
        Work::NewKey { path, password } => {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)
                    .with_context(|| format!("cannot make {}", folder.display()))?;
            }
            keys::generate(path, password.clone(), KeyKind::Hybrid)?;
            Outcome::KeyMade { path: path.clone() }
        }
        Work::Scatter { job, secret } => {
            let lock = match secret {
                Some(secret) => places::Lock::With(secret.locks()?),
                None => places::Lock::Shares,
            };
            Outcome::Scattered(places::scatter(job, lock, meter)?)
        }
        Work::Gather { places, which, secret, to } => {
            let unlock = match secret {
                Some(secret) => Unlock::With(secret.opens()?),
                None => Unlock::Shares,
            };
            let limit = ops::default_limit(to).unwrap_or(u64::MAX);
            let vault = places::look(places)?.choose(which.as_deref())?;
            let got = vault.gather(unlock, to, &[], limit, meter)?;
            Outcome::Gathered { got, to: to.clone() }
        }
        Work::Care { places, which } => {
            Outcome::Cared(places::look(places)?.choose(which.as_deref())?.check(meter)?)
        }
        Work::Mend { places, which } => {
            let looked = places::look(places)?;
            Outcome::Mended(looked.choose(which.as_deref())?.mend(&looked, meter)?)
        }
    })
}

fn check(
    ffmpeg: &std::ffi::OsStr,
    videos: &[PathBuf],
    opens: &[Box<dyn keys::Identity>],
    format: Option<u8>,
    meter: &Meter,
) -> Result<(Health, Option<LossReport>)> {
    if format == Some(2) {
        let (health, report) = ops::verify_map(ffmpeg, videos, opens, meter)?;
        Ok((health, Some(report)))
    } else {
        ops::verify(ffmpeg, videos, meter).map(|health| (health, None))
    }
}

fn leave_out(folder: &Path, unwanted: &[String], found: &mut Recovered) -> Result<()> {
    let root = folder.canonicalize()?;
    for name in unwanted {
        let Ok(path) = root.join(name).canonicalize() else { continue };
        if !path.starts_with(&root) || !path.is_file() {
            continue;
        }
        let length = path.metadata().map_or(0, |meta| meta.len());
        std::fs::remove_file(&path)
            .with_context(|| format!("cannot leave out {}", path.display()))?;
        found.files = found.files.saturating_sub(1);
        found.bytes = found.bytes.saturating_sub(length);
        for above in path.ancestors().skip(1).take_while(|dir| *dir != root) {
            if std::fs::remove_dir(above).is_err() {
                break;
            }
        }
    }
    found.damaged.retain(|file| !unwanted.contains(&file.path));
    Ok(())
}

pub(crate) struct Later<T> {
    result: Receiver<T>,
    meter: Arc<Meter>,
}

impl<T: Send + 'static> Later<T> {
    pub(crate) fn start(ctx: &Context, work: impl FnOnce(&Meter) -> T + Send + 'static) -> Self {
        let (send, result) = channel();
        let meter = Arc::new(Meter::with_window());
        let (own, ctx) = (Arc::clone(&meter), ctx.clone());
        let _ = thread::Builder::new().name("look".to_owned()).spawn(move || {
            let _ = send.send(work(&own));
            ctx.request_repaint();
        });
        Self { result, meter }
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.result.try_recv().ok()
    }
}

impl<T> Drop for Later<T> {
    fn drop(&mut self) {
        self.meter.cancel();
    }
}

#[derive(Debug, Default)]
pub(crate) struct Peek {
    pub(crate) format: Option<u8>,
    pub(crate) trouble: Option<(Reason, String)>,
    pub(crate) cells: Option<Arc<Cells>>,
    pub(crate) film: Film,
}

pub(crate) fn look(tools: &Tools, videos: &[PathBuf], meter: &Meter) -> Peek {
    let seen = ops::look(&tools.ffmpeg(), videos, meter);
    let (format, trouble) = match seen {
        Ok(format) => (format, None),
        Err(error) => (None, Some((reason(&error), format!("{error:#}")))),
    };
    Peek { format, trouble, cells: meter.cells(), film: meter.film() }
}

pub(crate) fn weigh(input: &Path) -> (Contents, Bytes) {
    (forecast::weigh(input), read_start(input))
}

#[cfg(test)]
mod tests {
    use pellicula::ops::{Damaged, DecodeStats};

    use super::*;

    #[test]
    fn only_the_unwanted_files_are_left_out_and_never_one_outside_the_folder() {
        let dir = std::env::temp_dir().join(format!("pellicula-leave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out/a/deep")).unwrap();
        for name in ["outside", "out/a/one", "out/a/deep/two", "out/three"] {
            std::fs::write(dir.join(name), b"12345").unwrap();
        }
        let mut found = Recovered {
            files: 3,
            bytes: 15,
            stats: DecodeStats::default(),
            listed_frames: None,
            damaged: vec![Damaged { path: "a/gone".to_owned(), size: 1, at: None }],
            names_lost: false,
        };
        let unwanted = ["a/deep/two", "three", "../outside", "a/gone"].map(str::to_owned);
        leave_out(&dir.join("out"), &unwanted, &mut found).unwrap();
        assert_eq!((found.files, found.bytes, found.damaged.len()), (1, 5, 0));
        assert!(dir.join("outside").exists() && dir.join("out/a/one").exists());
        assert!(!dir.join("out/a/deep").exists() && !dir.join("out/three").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
