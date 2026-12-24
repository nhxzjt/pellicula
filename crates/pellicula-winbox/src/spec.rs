//! What to run and what it may touch.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use std::path::{Path, PathBuf};

use crate::container::Container;
use crate::sys;

/// A program to run in an AppContainer.
pub struct Spec<'a> {
    /// The program, by its full path. The folder it is in is readable and
    /// runnable for it, because it must load its own libraries.
    pub program: &'a Path,
    /// Its arguments.
    pub args: &'a [OsString],
    /// Existing files it may read.
    pub read: &'a [PathBuf],
    /// Existing files it may read and overwrite.
    pub write: &'a [PathBuf],
    /// Folders it may read, with everything below them.
    pub read_dirs: &'a [PathBuf],
    /// Folders it may read and write, with everything below them.
    pub write_dirs: &'a [PathBuf],
    /// Whether it may use the network (the `internetClient` capability). It
    /// still cannot reach other programs on this computer, and the folders
    /// above are the only ones it can open.
    pub network: bool,
    /// How many processes it may have at once, itself included; one means
    /// it may not start another program.
    pub processes: u32,
    #[allow(missing_docs)]
    pub container: Option<&'a str>,
    /// What it gets as standard input.
    pub stdin: BorrowedHandle<'a>,
    /// What it gets as standard output.
    pub stdout: BorrowedHandle<'a>,
    /// What it gets as standard error.
    pub stderr: BorrowedHandle<'a>,
}

/// Run the program to its end and return its exit code.
///
/// # Errors
///
/// When the container cannot be made, a right cannot be given, or the
/// program cannot be started. Nothing runs unconfined in that case.
pub fn run(spec: &Spec<'_>) -> io::Result<u32> {
    let container = spec.container.map_or_else(Container::create, Container::named)?;
    let mut grants = Vec::new();
    // Often the folder is readable by every container already (Program
    // Files), and changing it then needs rights nobody has; the program then
    // starts or fails to start, and either is honest.
    if let (None, Some(folder)) = (spec.container, spec.program.parent()) {
        grants.extend(container.grant(folder, "(OI)(CI)(RX)"));
    }
    for path in spec.read {
        grants.push(container.grant(path, "(R)")?);
    }
    for path in spec.write {
        grants.push(container.grant(path, "(R,W)")?);
    }
    for path in spec.read_dirs {
        grants.push(container.grant(path, "(OI)(CI)(RX)")?);
    }
    for path in spec.write_dirs {
        grants.push(container.grant(path, "(OI)(CI)(F)")?);
    }
    let handles =
        [spec.stdin.as_raw_handle(), spec.stdout.as_raw_handle(), spec.stderr.as_raw_handle()];
    let own_folder = spec.program.parent().unwrap_or(spec.program);
    let folder = spec.write_dirs.first().map_or(own_folder, PathBuf::as_path);
    let limits = sys::Limits { network: spec.network, processes: spec.processes.max(1) };
    let code = sys::launch(
        container.profile(),
        spec.program,
        &command_line(spec),
        folder,
        handles,
        &limits,
    );
    drop(grants);
    code
}

/// The command line in the form Windows programs parse it, with the program
/// name first.
fn command_line(spec: &Spec<'_>) -> Vec<u16> {
    let mut line: Vec<u16> = Vec::new();
    for (i, arg) in std::iter::once(spec.program.as_os_str())
        .chain(spec.args.iter().map(OsString::as_os_str))
        .enumerate()
    {
        if i > 0 {
            line.push(u16::from(b' '));
        }
        quote(arg, &mut line);
    }
    line.push(0);
    line
}

/// Append `arg` quoted the way the C runtime reads it back.
fn quote(arg: &OsStr, out: &mut Vec<u16>) {
    let wide: Vec<u16> = arg.encode_wide().collect();
    let plain = !wide.is_empty()
        && !wide
            .iter()
            .any(|&c| c == u16::from(b' ') || c == u16::from(b'\t') || c == u16::from(b'"'));
    if plain {
        out.extend(wide);
        return;
    }
    out.push(u16::from(b'"'));
    let mut slashes = 0usize;
    for c in wide {
        if c == u16::from(b'\\') {
            slashes += 1;
            continue;
        }
        if c == u16::from(b'"') {
            // Backslashes before a quote are doubled, then the quote escaped.
            out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes * 2 + 1));
        } else {
            out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
        }
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes * 2));
    out.push(u16::from(b'"'));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(text: &str) -> String {
        let mut out = Vec::new();
        quote(OsStr::new(text), &mut out);
        String::from_utf16(&out).unwrap_or_default()
    }

    #[test]
    fn arguments_survive_the_trip_through_one_command_line() {
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted("a b"), "\"a b\"");
        assert_eq!(quoted("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quoted("C:\\dir with space\\"), "\"C:\\dir with space\\\\\"");
        assert_eq!(quoted("C:\\plain\\dir"), "C:\\plain\\dir");
    }
}
