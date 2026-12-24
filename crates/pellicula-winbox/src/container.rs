//! The identity a confined program runs as.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::sys;

/// A fresh AppContainer, removed again when this is dropped.
pub(crate) struct Container {
    in_use: Option<File>,
    inner: sys::Profile,
}

const PREFIX: &str = "pellicula.";
const IN_USE: &str = "pellicula.in-use";
const SHARING_VIOLATION: i32 = 32;
const LONGEST_TURN: Duration = Duration::from_secs(20);
const SURELY_STARTED: Duration = Duration::from_secs(600);
const FOLDER_TO_RUN_FROM: &str = "(OI)(CI)(RX)";

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

fn home_of(name: &str) -> Option<PathBuf> {
    local_app_data().map(|root| root.join("Packages").join(name))
}

fn only_mine(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(path)
}

fn in_turn<T>(work: impl FnOnce() -> T) -> T {
    let folder = local_app_data().map(|root| root.join("Temp")).filter(|temp| temp.is_dir());
    let lock = folder.unwrap_or_else(std::env::temp_dir).join("pellicula-rights.lock");
    let started = Instant::now();
    let held = loop {
        match only_mine(&lock) {
            Err(error)
                if error.raw_os_error() == Some(SHARING_VIOLATION)
                    && started.elapsed() < LONGEST_TURN =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            opened => break opened.ok(),
        }
    };
    let done = work();
    drop(held);
    done
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    ReadWrite,
}

#[allow(missing_docs)]
pub struct Session {
    grants: Vec<Grant>,
    container: Container,
    name: String,
}

#[allow(missing_docs, clippy::missing_errors_doc)]
impl Session {
    pub fn create() -> io::Result<Self> {
        let name = Container::new_name()?;
        Ok(Self { grants: Vec::new(), container: Container::create_as(&name)?, name })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn allow_program_folder(&mut self, folder: &Path) {
        self.grants.extend(self.container.grant(folder, FOLDER_TO_RUN_FROM));
    }

    pub fn allow_file(&mut self, file: &Path, access: Access) -> io::Result<()> {
        let rights = if access == Access::Read { "(R)" } else { "(R,W)" };
        self.grants.push(self.container.grant(file, rights)?);
        Ok(())
    }

    pub fn take_back(&mut self, path: &Path) {
        self.grants.retain(|grant| grant.path != path);
    }

    pub fn end(self, leftovers: usize) {
        let folders: Vec<PathBuf> =
            self.grants.iter().filter(|g| g.path.is_dir()).map(|g| g.path.clone()).collect();
        drop(self);
        sweep(leftovers, &folders);
    }
}

fn is_ours(name: &str) -> bool {
    name.strip_prefix(PREFIX).and_then(|rest| rest.split_once('.')).is_some_and(|(id, random)| {
        id.bytes().all(|b| b.is_ascii_digit())
            && random.len() == 12
            && random.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn is_left_over(home: &Path) -> bool {
    let old = home
        .metadata()
        .and_then(|about| about.created())
        .is_ok_and(|made| made.elapsed().is_ok_and(|age| age > SURELY_STARTED));
    old && OpenOptions::new()
        .write(true)
        .share_mode(0)
        .open(home.join(IN_USE))
        .map_or_else(|error| error.kind() == io::ErrorKind::NotFound, |_| true)
}

fn sweep(limit: usize, folders: &[PathBuf]) {
    let Some(homes) = home_of("").and_then(|root| std::fs::read_dir(root).ok()) else { return };
    let names = homes.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    let left = names.filter(|n| is_ours(n) && home_of(n).is_some_and(|home| is_left_over(&home)));
    for name in left.take(limit) {
        let Ok(profile) = sys::Profile::existing(&name, true) else { continue };
        for folder in folders {
            let _ = take_away(folder, profile.sid_text());
        }
    }
}

impl Container {
    /// Make an AppContainer named for this process and moment, so that runs
    /// side by side never share rights.
    pub(crate) fn create() -> io::Result<Self> {
        Self::create_as(&Self::new_name()?)
    }

    pub(crate) fn named(name: &str) -> io::Result<Self> {
        Ok(Self { in_use: None, inner: sys::Profile::existing(name, false)? })
    }

    fn create_as(name: &str) -> io::Result<Self> {
        let inner = sys::Profile::create(name)?;
        let in_use = home_of(name).and_then(|home| only_mine(&home.join(IN_USE)).ok());
        Ok(Self { in_use, inner })
    }

    fn new_name() -> io::Result<String> {
        let mut random = [0u8; 6];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let mut suffix = String::new();
        for byte in random {
            let _ = write!(suffix, "{byte:02x}");
        }
        Ok(format!("{PREFIX}{}.{suffix}", std::process::id()))
    }

    pub(crate) fn profile(&self) -> &sys::Profile {
        &self.inner
    }

    /// The identity as text (`S-1-15-2-...`), as `icacls` writes it.
    pub(crate) fn sid(&self) -> &str {
        self.inner.sid_text()
    }

    /// Let the container use `path`. `rights` is what `icacls` accepts, such
    /// as `(R)` or `(OI)(CI)(RX)`. Returns a guard that takes the right away
    /// again.
    pub(crate) fn grant(&self, path: &Path, rights: &'static str) -> io::Result<Grant> {
        let entry = format!("*{}:{rights}", self.sid());
        in_turn(|| icacls(path, &["/grant", &entry]))?;
        Ok(Grant { path: path.to_owned(), sid: self.sid().to_owned() })
    }
}

/// A right given to a container, taken away on drop.
pub(crate) struct Grant {
    path: std::path::PathBuf,
    sid: String,
}

impl Drop for Grant {
    fn drop(&mut self) {
        let _ = take_away(&self.path, &self.sid);
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        self.in_use = None;
    }
}

fn take_away(path: &Path, sid: &str) -> io::Result<()> {
    in_turn(|| icacls(path, &["/remove", &format!("*{sid}")]))
}

fn icacls(path: &Path, args: &[&str]) -> io::Result<()> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut cmd = Command::new(Path::new(&root).join("System32").join("icacls.exe"));
    cmd.arg(path).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let status = cmd.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("icacls failed on {} ({status})", path.display())))
    }
}
