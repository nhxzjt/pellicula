//! Confining FFmpeg with what the operating system offers.
//!
//! FFmpeg parses untrusted video. Restricted to a few formats it is still
//! a large parser, so where possible it also runs without access to the
//! user's files or the network:
//!
//! - Linux: Landlock. The program may read system directories and the one
//!   video it is given, write the one file it is asked to create, and (from
//!   Linux 6.7) open no TCP connections.
//! - macOS: `sandbox-exec`, denying network use, all writes but the one
//!   output file, and reading file contents under `/Users` except the input.
//! - Windows: an AppContainer (`pellicula-winbox`). The program gets the
//!   file it is given and its own folder, no network, and cannot start
//!   another program.
//! - Elsewhere there is no confinement.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use anyhow::Context;
use anyhow::Result;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use anyhow::bail;
use clap::ValueEnum;

/// Whether to confine FFmpeg.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Mode {
    /// Confine where the system supports it.
    Auto,
    /// Fail rather than run unconfined.
    Require,
    /// Do not confine.
    Off,
}

static MODE: OnceLock<Mode> = OnceLock::new();

/// Choose the mode for this run. Only the first call counts.
pub fn set_mode(mode: Mode) {
    let _ = MODE.set(mode);
}

fn mode() -> Mode {
    MODE.get().copied().unwrap_or(Mode::Auto)
}

/// The one file a confined program may use besides its pipes.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos", windows)), allow(dead_code))]
pub(crate) enum Grant<'a> {
    /// An existing file to read.
    Read(&'a Path),
    /// An existing file to overwrite and read back.
    Write(&'a Path),
}

static HIDE_WINDOWS: AtomicBool = AtomicBool::new(false);

/// Start helper programs without a console window of their own. For a
/// program that has no console, such as the desktop app on Windows.
pub fn hide_windows() {
    HIDE_WINDOWS.store(true, Ordering::Relaxed);
}

/// Whether helper programs should run without a window.
pub(crate) fn windows_hidden() -> bool {
    HIDE_WINDOWS.load(Ordering::Relaxed)
}

/// Keep `cmd` from opening a console window when [`hide_windows`] was called.
pub(crate) fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    if windows_hidden() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// A command that runs `program`, confined according to the current mode.
pub(crate) fn command(program: &OsStr, grant: &Grant<'_>) -> Result<(Command, Hold)> {
    let (mut cmd, hold) = match mode() {
        Mode::Off => (Command::new(program), Hold::default()),
        mode => confined(program, grant, mode == Mode::Require)?,
    };
    quiet(&mut cmd);
    Ok((cmd, hold))
}

#[cfg(windows)]
pub(crate) use crate::keeper::Hold;

#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct Hold {}

/// A command that runs the downloader `program` (yt-dlp, and the Deno it
/// starts) confined: it may use the network, write only inside `folder`,
/// read the system and `read_dirs` (where Deno lives), and start the few
/// processes it needs. It cannot read the user's other files.
pub(crate) fn download_command(
    program: &OsStr,
    folder: &Path,
    read_dirs: &[PathBuf],
) -> Result<Command> {
    let mut cmd = match mode() {
        Mode::Off => Command::new(program),
        mode => confined_download(program, folder, read_dirs, mode == Mode::Require)?,
    };
    quiet(&mut cmd);
    Ok(cmd)
}

#[cfg(any(target_os = "linux", windows))]
fn confined_download(
    program: &OsStr,
    folder: &Path,
    read_dirs: &[PathBuf],
    require: bool,
) -> Result<Command> {
    let me = std::env::current_exe().context("cannot find this program to confine yt-dlp")?;
    let mut cmd = Command::new(me);
    cmd.arg("sandbox-exec");
    if require {
        cmd.arg("--require");
    }
    cmd.args(["--net", "--processes", "8", "--write-dir"]).arg(folder);
    for dir in read_dirs {
        cmd.arg("--read-dir").arg(dir);
    }
    cmd.arg("--").arg(program);
    Ok(cmd)
}

#[cfg(target_os = "macos")]
fn confined_download(
    program: &OsStr,
    folder: &Path,
    read_dirs: &[PathBuf],
    require: bool,
) -> Result<Command> {
    use std::fmt::Write as _;

    const TOOL: &str = "/usr/bin/sandbox-exec";
    if !Path::new(TOOL).is_file() {
        anyhow::ensure!(!require, "{TOOL} is missing, so yt-dlp cannot be confined");
        return Ok(Command::new(program));
    }
    let quoted = |path: &Path| -> Result<String> {
        let real = std::fs::canonicalize(path)
            .with_context(|| format!("cannot find {}", path.display()))?;
        let text = real.to_str().context("path is not valid Unicode")?;
        Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
    };
    // The network stays open; files outside the folder cannot be written and
    // the user's folders cannot be read except what the program is made of.
    let mut profile = format!(
        "(version 1)(allow default)(deny file-write*)\
         (allow file-write* (literal \"/dev/null\") (subpath {}))\
         (deny file-read-data (subpath \"/Users\"))(allow file-read-data (subpath {}))",
        quoted(folder)?,
        quoted(folder)?
    );
    let own = Path::new(program).parent().filter(|p| !p.as_os_str().is_empty());
    for dir in read_dirs.iter().map(PathBuf::as_path).chain(own) {
        if let Ok(path) = quoted(dir) {
            let _ = write!(profile, "(allow file-read-data (subpath {path}))");
        }
    }
    let mut cmd = Command::new(TOOL);
    cmd.arg("-p").arg(profile).arg(program);
    Ok(cmd)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn confined_download(
    program: &OsStr,
    _folder: &Path,
    _read_dirs: &[PathBuf],
    require: bool,
) -> Result<Command> {
    if require {
        bail!("this system offers no way to confine yt-dlp; run without --sandbox require");
    }
    Ok(Command::new(program))
}

/// Whether FFmpeg can be confined here. False if it cannot even be started.
pub(crate) fn works(ffmpeg: &OsStr) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let Ok((mut cmd, _hold)) = confined(ffmpeg, &Grant::Read(&me), true) else { return false };
    cmd.arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    quiet(&mut cmd).status().is_ok_and(|status| status.success())
}

/// Arguments of the hidden `sandbox-exec` helper.
#[derive(clap::Parser)]
#[command(name = "sandbox-exec")]
struct Helper {
    /// Fail if the rules cannot be enforced.
    #[arg(long)]
    require: bool,
    /// File the program may read.
    #[arg(long)]
    read: Vec<PathBuf>,
    /// Existing file the program may overwrite.
    #[arg(long)]
    write: Vec<PathBuf>,
    /// Folder the program may read, with everything below it.
    #[arg(long)]
    read_dir: Vec<PathBuf>,
    /// Folder the program may read and write, with everything below it.
    #[arg(long)]
    write_dir: Vec<PathBuf>,
    /// The program may use the network.
    #[arg(long)]
    net: bool,
    /// Most processes the program may have at once (Windows).
    #[arg(long, default_value_t = 1)]
    processes: u32,
    #[arg(long)]
    container: Option<String>,
    /// Program and its arguments.
    #[arg(last = true, required = true)]
    command: Vec<OsString>,
}

/// What a confined program may do, as the helper applies it.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
struct Rules {
    require: bool,
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
    read_dirs: Vec<PathBuf>,
    write_dirs: Vec<PathBuf>,
    net: bool,
    /// Only Windows limits the number of processes; Landlock does not.
    #[cfg_attr(not(windows), allow(dead_code))]
    processes: u32,
    #[cfg_attr(not(windows), allow(dead_code))]
    container: Option<String>,
}

/// Every program that runs jobs must call this first thing in `main`: when
/// this process was started as the confining helper (`sandbox-exec`), it
/// confines itself, becomes FFmpeg and returns the exit code to use.
/// Otherwise it returns `None` and does nothing.
#[must_use]
pub fn helper() -> Option<std::process::ExitCode> {
    let mut args = std::env::args_os();
    let me = args.next()?;
    let word = args.next()?;
    #[cfg(windows)]
    if word == crate::keeper::WORD {
        return Some(crate::keeper::serve());
    }
    if word != "sandbox-exec" {
        return None;
    }
    let report = |error: &dyn std::fmt::Display| {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "error: {error:#}");
        std::process::ExitCode::from(127)
    };
    Some(match <Helper as clap::Parser>::try_parse_from(std::iter::once(me).chain(args)) {
        Ok(h) => {
            let rules = Rules {
                require: h.require,
                read: h.read,
                write: h.write,
                read_dirs: h.read_dir,
                write_dirs: h.write_dir,
                net: h.net,
                processes: h.processes,
                container: h.container,
            };
            enter(&rules, &h.command).unwrap_or_else(|e| report(&e))
        }
        Err(e) => report(&e),
    })
}

#[cfg(any(target_os = "linux", windows))]
fn confined(program: &OsStr, grant: &Grant<'_>, require: bool) -> Result<(Command, Hold)> {
    // The rules are applied by this same program, started again, just
    // before it turns into `program`.
    let me = std::env::current_exe().context("cannot find this program to confine FFmpeg")?;
    let mut cmd = Command::new(me);
    cmd.arg("sandbox-exec");
    if require {
        cmd.arg("--require");
    }
    #[cfg(windows)]
    if let Some((real, container, hold)) = held(program, grant) {
        cmd.arg("--container").arg(container).arg("--").arg(real);
        return Ok((cmd, hold));
    }
    match grant {
        Grant::Read(path) => cmd.arg("--read").arg(path),
        Grant::Write(path) => cmd.arg("--write").arg(path),
    };
    cmd.arg("--").arg(program);
    Ok((cmd, Hold::default()))
}

#[cfg(windows)]
fn held(program: &OsStr, grant: &Grant<'_>) -> Option<(PathBuf, String, Hold)> {
    use pellicula_winbox::Access;
    let real = locate(program).ok()?;
    let (file, access) = match grant {
        Grant::Read(path) => (path, Access::Read),
        Grant::Write(path) => (path, Access::ReadWrite),
    };
    let (container, hold) = crate::keeper::hold(&real, file, access)?;
    Some((real, container, hold))
}

#[cfg(target_os = "macos")]
fn confined(program: &OsStr, grant: &Grant<'_>, require: bool) -> Result<(Command, Hold)> {
    const TOOL: &str = "/usr/bin/sandbox-exec";
    if !Path::new(TOOL).is_file() {
        anyhow::ensure!(!require, "{TOOL} is missing, so FFmpeg cannot be confined");
        return Ok((Command::new(program), Hold::default()));
    }
    let quoted = |path: &Path| -> Result<String> {
        let real = std::fs::canonicalize(path)
            .with_context(|| format!("cannot find {}", path.display()))?;
        let text = real.to_str().context("path is not valid Unicode")?;
        Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
    };
    let mut profile = String::from(
        "(version 1)(allow default)(deny network*)\
         (deny file-write*)(allow file-write* (literal \"/dev/null\"))\
         (deny file-read-data (subpath \"/Users\"))",
    );
    let rule = match grant {
        Grant::Read(path) => format!("(allow file-read-data (literal {}))", quoted(path)?),
        Grant::Write(path) => {
            let path = quoted(path)?;
            format!("(allow file-read-data (literal {path}))(allow file-write* (literal {path}))")
        }
    };
    profile.push_str(&rule);
    let mut cmd = Command::new(TOOL);
    cmd.arg("-p").arg(profile).arg(program);
    Ok((cmd, Hold::default()))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn confined(program: &OsStr, _grant: &Grant<'_>, require: bool) -> Result<(Command, Hold)> {
    if require {
        bail!("this system offers no way to confine FFmpeg; run without --sandbox require");
    }
    Ok((Command::new(program), Hold::default()))
}

/// Run `command` confined and exit with its status. This is what the hidden
/// `sandbox-exec` subcommand does; on Linux it never returns on success.
fn enter(rules: &Rules, command: &[OsString]) -> Result<std::process::ExitCode> {
    enter_here(rules, command)
}

#[cfg(target_os = "linux")]
#[allow(clippy::items_after_statements)]
fn enter_here(rules: &Rules, command: &[OsString]) -> Result<std::process::ExitCode> {
    let Rules { require, read, write, .. } = rules;
    let require = *require;
    use std::os::unix::process::CommandExt;

    use landlock::{
        ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus,
        Scope, path_beneath_rules,
    };

    /// What any dynamically linked program needs to start and run.
    const SYSTEM: [&str; 17] = [
        "/usr",
        "/lib",
        "/lib32",
        "/lib64",
        "/bin",
        "/sbin",
        "/opt",
        "/nix",
        "/gnu",
        "/snap",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/ld.so.conf.d",
        "/etc/alternatives",
        "/proc/self",
        "/proc/cpuinfo",
        "/sys/devices/system/cpu",
    ];
    const DEVICES: [&str; 4] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];

    let (program, args) = command.split_first().context("no program to run")?;
    let program = locate(program);
    let mut places: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
    places.extend(rules.read_dirs.iter().cloned());
    if rules.net {
        // Names and certificates: resolv.conf, hosts, nsswitch.conf, ssl.
        places.push(PathBuf::from("/etc"));
        places.extend(std::fs::canonicalize("/etc/resolv.conf"));
    }
    places.extend(program.parent().map(Path::to_owned));
    places
        .extend(std::fs::canonicalize(&program).ok().and_then(|p| p.parent().map(Path::to_owned)));

    let abi = ABI::V6;
    let file = AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::Truncate;
    let mut ruleset = Ruleset::default().handle_access(AccessFs::from_all(abi))?;
    if !rules.net {
        ruleset = ruleset.handle_access(AccessNet::from_all(abi))?;
    }
    let status = ruleset
        .scope(Scope::from_all(abi))?
        .create()?
        .add_rules(path_beneath_rules(&places, AccessFs::from_read(abi)))?
        .add_rules(path_beneath_rules(DEVICES, AccessFs::ReadFile | AccessFs::WriteFile))?
        .add_rules(path_beneath_rules(read, AccessFs::ReadFile))?
        .add_rules(path_beneath_rules(write, file))?
        .add_rules(path_beneath_rules(&rules.write_dirs, AccessFs::from_all(abi)))?
        .restrict_self()
        .context("cannot apply Landlock rules")?;
    anyhow::ensure!(
        !require || status.ruleset != RulesetStatus::NotEnforced,
        "this kernel does not support Landlock, so FFmpeg cannot be confined"
    );
    let error = Command::new(&program).args(args).exec();
    Err(error).with_context(|| format!("cannot run {}", program.display()))
}

/// Find a program the way a shell would, to know which directory it needs.
#[cfg(target_os = "linux")]
fn locate(program: &OsStr) -> PathBuf {
    let direct = PathBuf::from(program);
    if direct.components().count() > 1 {
        return direct;
    }
    std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path).map(|dir| dir.join(program)).find(|p| p.is_file())
        })
        .unwrap_or(direct)
}

/// Run `command` in an AppContainer and return its exit code.
#[cfg(windows)]
#[allow(clippy::items_after_statements)]
fn enter_here(rules: &Rules, command: &[OsString]) -> Result<std::process::ExitCode> {
    let Rules { require, read, write, .. } = rules;
    let require = *require;
    use std::os::windows::io::AsHandle;

    let (program, args) = command.split_first().context("no program to run")?;
    let program = locate(program)?;
    let (stdin, stdout, stderr) = (std::io::stdin(), std::io::stdout(), std::io::stderr());
    let run = pellicula_winbox::run(&pellicula_winbox::Spec {
        program: &program,
        args,
        read,
        write,
        read_dirs: &rules.read_dirs,
        write_dirs: &rules.write_dirs,
        network: rules.net,
        processes: rules.processes,
        container: rules.container.as_deref(),
        stdin: stdin.as_handle(),
        stdout: stdout.as_handle(),
        stderr: stderr.as_handle(),
    });
    match run {
        Ok(code) => Ok(u8::try_from(code).map_or(std::process::ExitCode::FAILURE, Into::into)),
        Err(error) if !require => {
            // The same best effort as Landlock on a kernel without it.
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "note: FFmpeg runs unconfined: {error}");
            let status = Command::new(&program).args(args).status()?;
            Ok(status
                .code()
                .and_then(|c| u8::try_from(c).ok())
                .map_or(std::process::ExitCode::FAILURE, std::process::ExitCode::from))
        }
        Err(error) => Err(error).context("cannot confine FFmpeg in an AppContainer"),
    }
}

/// The full path of `program`, found the way a shell would, with links
/// resolved: the folder that holds the real file is what must be readable.
#[cfg(windows)]
fn locate(program: &OsStr) -> Result<PathBuf> {
    let direct = PathBuf::from(program);
    let found = if direct.components().count() > 1 {
        direct
    } else {
        let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE".to_owned());
        let names: Vec<PathBuf> = std::iter::once(direct.clone())
            .chain(extensions.split(';').filter(|e| !e.is_empty()).map(|e| {
                let mut name = program.to_owned();
                name.push(e);
                PathBuf::from(name)
            }))
            .collect();
        std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
                    .find(|p| p.is_file())
            })
            .with_context(|| format!("cannot find {}", Path::new(program).display()))?
    };
    let real = std::fs::canonicalize(crate::launcher::real_program(&found))
        .with_context(|| format!("cannot find {}", found.display()))?;
    // `icacls` does not take the `\\?\` form canonicalize returns.
    let text = real.to_string_lossy();
    Ok(text.strip_prefix(r"\\?\").map_or(real.clone(), PathBuf::from))
}

#[cfg(not(any(target_os = "linux", windows)))]
#[allow(clippy::items_after_statements)]
fn enter_here(rules: &Rules, command: &[OsString]) -> Result<std::process::ExitCode> {
    let Rules { require, read, write, .. } = rules;
    let require = *require;
    use anyhow::Context as _;
    let (program, args) = command.split_first().context("no program to run")?;
    let grant = match (read.first(), write.first()) {
        (_, Some(path)) => Grant::Write(path),
        (Some(path), None) => Grant::Read(path),
        (None, None) => anyhow::bail!("name a file with --read or --write"),
    };
    let status = confined(program, &grant, require)?.0.args(args).status()?;
    Ok(if status.success() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}

/// What the downloader's macOS profile allows, tried on `sh`: it writes in
/// its own folder and nowhere else, and cannot read the user's other files.
/// The test folder is made under the checkout, which is under `/Users` on
/// the macOS runners and on a Mac.
#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;

    #[test]
    fn the_downloader_writes_in_its_folder_only_and_cannot_read_other_files() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/macos-sandbox-test");
        let _ = std::fs::remove_dir_all(&base);
        let (room, other) = (base.join("room"), base.join("other"));
        std::fs::create_dir_all(&room).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("secret.txt"), "secret\n").unwrap();
        // What was run and what came of it goes into the message of a failed check, so that a
        // runner where the profile does not hold shows how (the command line, the exit code, stderr).
        let run = |script: String| {
            // Not through `download_command`: other tests of this program set the process-wide mode
            // to off, and then the command comes back unconfined (what CI showed).
            let mut cmd = confined_download(OsStr::new("/bin/sh"), &room, &[], true).unwrap();
            cmd.args(["-c", &script]);
            let out = cmd.output().unwrap();
            let told = format!(
                "{cmd:?}: {:?}, stderr: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            (out.status.success(), told)
        };
        let check = |script: String, allowed: bool| {
            let (ok, told) = run(script.clone());
            assert_eq!(ok, allowed, "{script}: {told}");
        };
        let (room_s, other_s) = (room.display(), other.display());
        check(format!("echo hi > '{room_s}/a'"), true);
        assert!(room.join("a").is_file());
        check(format!("echo hi > '{other_s}/b'"), false);
        assert!(!other.join("b").exists());
        check(format!("cat '{other_s}/secret.txt'"), false);
        check(format!("rm '{other_s}/secret.txt'"), false);
        assert!(other.join("secret.txt").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
