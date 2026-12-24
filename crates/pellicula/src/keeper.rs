use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::{Mutex, OnceLock, PoisonError};

use pellicula_winbox::{Access, Session};

pub(crate) const WORD: &str = "sandbox-keep";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LEFTOVERS_PER_RUN: usize = 8;

static KEEPER: OnceLock<Option<Mutex<Keeper>>> = OnceLock::new();

struct Keeper {
    container: String,
    requests: ChildStdin,
    answers: BufReader<ChildStdout>,
    programs: HashSet<PathBuf>,
    files: HashMap<PathBuf, Uses>,
}

#[derive(Default)]
struct Uses {
    count: usize,
    writable: bool,
}

#[derive(Default)]
pub(crate) struct Hold(Option<PathBuf>);

impl Drop for Hold {
    fn drop(&mut self) {
        let Some(path) = self.0.take() else { return };
        if let Some(keeper) = KEEPER.get().and_then(Option::as_ref) {
            keeper.lock().unwrap_or_else(PoisonError::into_inner).release(&path);
        }
    }
}

pub(crate) fn hold(program: &Path, file: &Path, access: Access) -> Option<(String, Hold)> {
    let keeper = KEEPER.get_or_init(|| Keeper::start().ok().map(Mutex::new)).as_ref()?;
    let file = std::path::absolute(file).ok()?;
    let mut keeper = keeper.lock().unwrap_or_else(PoisonError::into_inner);
    keeper.allow(program, &file, access).ok()?;
    Some((keeper.container.clone(), Hold(Some(file))))
}

impl Keeper {
    fn start() -> io::Result<Self> {
        let this = std::env::current_exe()?;
        pellicula_winbox::keep_streams_from_children();
        let mut child = Command::new(&this)
            .arg(WORD)
            .current_dir(this.parent().unwrap_or(&this))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        let closed = || io::Error::other("the keeper has no pipe");
        let requests = child.stdin.take().ok_or_else(closed)?;
        let mut answers = BufReader::new(child.stdout.take().ok_or_else(closed)?);
        let mut container = String::new();
        answers.read_line(&mut container)?;
        let container = container.trim_end().to_owned();
        if container.is_empty() {
            return Err(io::Error::other("the keeper made no container"));
        }
        let (programs, files) = (HashSet::new(), HashMap::new());
        Ok(Self { container, requests, answers, programs, files })
    }

    fn ask(&mut self, what: &str, path: &Path) -> io::Result<()> {
        writeln!(self.requests, "{what} {}", to_hex(path.as_os_str()))?;
        self.requests.flush()?;
        let mut answer = String::new();
        self.answers.read_line(&mut answer)?;
        if answer.trim_end() == "ok" { Ok(()) } else { Err(io::Error::other(answer)) }
    }

    fn allow(&mut self, program: &Path, file: &Path, access: Access) -> io::Result<()> {
        let folder = program.parent().unwrap_or(program);
        if !self.programs.contains(folder) {
            self.ask("program", folder)?;
            self.programs.insert(folder.to_owned());
        }
        let writable = matches!(access, Access::ReadWrite);
        let granted =
            self.files.get(file).is_some_and(|uses| uses.count > 0 && (uses.writable || !writable));
        if !granted {
            self.ask(if writable { "write" } else { "read" }, file)?;
        }
        let uses = self.files.entry(file.to_owned()).or_default();
        uses.count += 1;
        uses.writable |= writable;
        Ok(())
    }

    fn release(&mut self, file: &Path) {
        let Some(uses) = self.files.get_mut(file) else { return };
        uses.count -= 1;
        if uses.count == 0 {
            self.files.remove(file);
            let _ = self.ask("release", file);
        }
    }
}

pub(crate) fn serve() -> ExitCode {
    let Ok(mut session) = Session::create() else { return ExitCode::FAILURE };
    let mut out = io::stdout();
    if writeln!(out, "{}", session.name()).and_then(|()| out.flush()).is_err() {
        return ExitCode::FAILURE;
    }
    for line in io::stdin().lines() {
        let Ok(line) = line else { break };
        let done = answer(&mut session, &line);
        let said =
            done.map_or_else(|e| format!("no: {e}").replace(['\r', '\n'], " "), |()| "ok".into());
        if writeln!(out, "{said}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    session.end(LEFTOVERS_PER_RUN);
    ExitCode::SUCCESS
}

fn answer(session: &mut Session, line: &str) -> io::Result<()> {
    let (what, path) = line.split_once(' ').ok_or(io::ErrorKind::InvalidInput)?;
    let path = PathBuf::from(from_hex(path).ok_or(io::ErrorKind::InvalidInput)?);
    match what {
        "program" => session.allow_program_folder(&path),
        "read" => session.allow_file(&path, Access::Read)?,
        "write" => session.allow_file(&path, Access::ReadWrite)?,
        "release" => session.take_back(&path),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    Ok(())
}

fn to_hex(text: &OsStr) -> String {
    text.encode_wide().fold(String::new(), |mut hex, unit| {
        let _ = write!(hex, "{unit:04x}");
        hex
    })
}

fn from_hex(text: &str) -> Option<OsString> {
    let units: Option<Vec<u16>> = text
        .as_bytes()
        .chunks(4)
        .map(|digits| u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok())
        .collect();
    units.map(|units| OsString::from_wide(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_path_survives_the_pipe() {
        for path in [r"C:\a b\phim số 1.mp4", "D:\\line\nbreak", ""] {
            assert_eq!(from_hex(&to_hex(OsStr::new(path))).unwrap(), OsStr::new(path));
        }
        let lone = OsString::from_wide(&[0xd800, 0x41]);
        assert_eq!(from_hex(&to_hex(&lone)).unwrap(), lone);
        assert!(from_hex("zz").is_none());
    }
}
