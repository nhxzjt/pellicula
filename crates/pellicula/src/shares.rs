use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail, ensure};
use pellicula::places::{self, Checked, Lock, Looked, ScatterJob, ShareState, Unlock};
use pellicula::{Meter, ops};

use crate::secrets::OpenArgs;

const TICK: Duration = Duration::from_millis(500);

pub(crate) struct Wish {
    pub(crate) list: bool,
    pub(crate) only: Vec<String>,
    pub(crate) which: Option<String>,
    pub(crate) max_size: Option<u64>,
}

fn watched<T>(meter: &Meter, doing: &str, work: impl FnOnce() -> T) -> T {
    if !io::stderr().is_terminal() {
        return work();
    }
    let (finished, wait) = channel::<()>();
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut shown = false;
            while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(TICK) {
                if let Some(done) = meter.per_mille() {
                    let _ = write!(io::stderr(), "\r{doing} {}% ", done / 10);
                    shown = true;
                }
            }
            if shown {
                let _ = write!(io::stderr(), "\r{:width$}\r", "", width = doing.len() + 8);
            }
        });
        let result = work();
        drop(finished);
        result
    })
}

pub(crate) fn size(bytes: u64) -> String {
    let units = [(30, "GB"), (20, "MB"), (10, "KB")];
    match units.iter().find(|(shift, _)| bytes >> shift > 0) {
        Some((shift, unit)) => {
            let tenths = ((bytes >> (shift - 10)) * 10) >> 10;
            format!("{}.{} {unit}", tenths / 10, tenths % 10)
        }
        None => format!("{bytes} bytes"),
    }
}

fn warn_of_absent(looked: &Looked) -> Result<()> {
    let mut err = io::stderr();
    for place in &looked.absent {
        writeln!(err, "note: {} cannot be reached", place.display())?;
    }
    for path in &looked.unreadable {
        writeln!(err, "note: {} is not a readable share", path.display())?;
    }
    Ok(())
}

pub(crate) fn scatter(
    out: &mut impl Write,
    job: &ScatterJob,
    lock: Lock,
    meter: &Meter,
) -> Result<()> {
    for (a, b) in places::on_one_drive(&job.places) {
        writeln!(
            io::stderr(),
            "note: {} and {} are on the same drive; if it fails, both shares are gone (this does \
             not count for a folder that a cloud program copies elsewhere)",
            a.display(),
            b.display()
        )?;
    }
    let without_password = matches!(lock, Lock::Shares);
    let made = watched(meter, "cutting", || places::scatter(job, lock, meter))?;
    for path in &made.skipped {
        writeln!(io::stderr(), "note: skipped {} (not a regular file)", path.display())?;
    }
    for path in &made.paths {
        writeln!(out, "{}", path.display())?;
    }
    writeln!(
        out,
        "{} files, {} -> archive {}: {} shares of {}; any {} of them bring everything back",
        made.files,
        size(made.bytes),
        made.head.name(),
        made.head.total,
        size(made.head.file_len()),
        made.head.need
    )?;
    if without_password {
        writeln!(out, "no password: whoever holds {} of the shares can open it", job.need)?;
    }
    writeln!(out, "look after them now and then with `pellicula check` and all the places")?;
    Ok(())
}

pub(crate) fn gather(
    out: &mut impl Write,
    mut places: Vec<PathBuf>,
    wish: &Wish,
    open: &OpenArgs,
    meter: &Meter,
) -> Result<()> {
    let output = if wish.list { None } else { places.pop() };
    ensure!(!places.is_empty(), "give at least one place, and then the directory to make");
    if let Some(output) = &output {
        ensure!(
            !output.exists(),
            "{} already exists; the last name is the new directory to make",
            output.display()
        );
    }
    let looked = places::look(&places)?;
    warn_of_absent(&looked)?;
    let vault = looked.choose(wish.which.as_deref())?;
    let head = vault.head();
    ensure!(
        vault.shares_here() >= head.need,
        "{} of the {} shares needed are here; add the folder of another one",
        vault.shares_here(),
        head.need
    );
    let unlock =
        if head.key_in_shares() { Unlock::Shares } else { Unlock::With(open.identities()?) };
    let Some(output) = output else {
        let mut printed = Ok(());
        let (files, bytes) = vault.list(unlock, meter, |path, size| {
            let line = match size {
                Some(size) => writeln!(out, "{size:>14}  {path}"),
                None => writeln!(out, "{:>14}  {path}/", "-"),
            };
            if printed.is_ok() {
                printed = line;
            }
        })?;
        printed?;
        writeln!(out, "{files} files, {bytes} bytes, archive {} of {}", head.name(), head.day())?;
        return Ok(());
    };
    let limit = match wish.max_size {
        Some(mb) => mb.saturating_mul(1 << 20),
        None => ops::default_limit(&output).unwrap_or(u64::MAX),
    };
    let got =
        watched(meter, "gathering", || vault.gather(unlock, &output, &wish.only, limit, meter))?;
    writeln!(out, "{} files, {} bytes brought back", got.files, got.bytes)?;
    if !got.lost.is_empty() {
        out.flush()?;
        for (path, size) in &got.lost {
            writeln!(io::stderr(), "damaged, not written: {path} ({size} bytes)")?;
        }
        bail!(
            "{} files could not be given back whole (listed above); one more place with a share \
             may bring them back",
            got.lost.len()
        );
    }
    Ok(())
}

fn describe(state: &ShareState, checked: &Checked) -> String {
    let Some(path) = &state.path else {
        return "missing".to_owned();
    };
    let mut wrong = Vec::new();
    if state.damaged > 0 {
        wrong.push(format!("{} of {} stretches", state.damaged, checked.stretches));
    }
    if !state.ends_whole {
        wrong.push("its header or length".to_owned());
    }
    if !state.key_whole {
        wrong.push("its part of the key".to_owned());
    }
    if wrong.is_empty() {
        format!("whole     {}", path.display())
    } else {
        format!("damaged   {} ({})", path.display(), wrong.join(", "))
    }
}

fn show(out: &mut impl Write, checked: &Checked) -> Result<()> {
    let head = &checked.head;
    writeln!(
        out,
        "archive {} of {}: any {} of {} shares bring it back, {} each{}",
        head.name(),
        head.day(),
        head.need,
        head.total,
        size(head.file_len()),
        if head.key_in_shares() { ", no password" } else { ", locked with a password or key" }
    )?;
    for state in &checked.shares {
        writeln!(out, "  share {:<3} {}", state.share + 1, describe(state, checked))?;
    }
    for path in &checked.outsiders {
        writeln!(out, "  not part of it, though it says so: {}", path.display())?;
    }
    if checked.opens() {
        writeln!(
            out,
            "{}",
            match checked.can_lose {
                0 => "everything can be brought back, but nothing more may be lost".to_owned(),
                1 => "everything can be brought back, even if one more place fails".to_owned(),
                n => format!("everything can be brought back, even if {n} more places fail"),
            }
        )?;
    } else {
        writeln!(
            out,
            "NOT everything can be brought back from these places: {} of {} stretches are lost",
            checked.lost_stretches, checked.stretches
        )?;
    }
    Ok(())
}

pub(crate) fn check(out: &mut impl Write, places: &[PathBuf], which: Option<&str>) -> Result<()> {
    let looked = places::look(places)?;
    warn_of_absent(&looked)?;
    let names: Vec<String> = if looked.archives.len() > 1 && which.is_none() {
        looked.archives.keys().cloned().collect()
    } else {
        vec![which.unwrap_or_default().to_owned()]
    };
    let mut worst = Vec::new();
    for name in names {
        let meter = Meter::new();
        let vault = looked.choose(Some(name.as_str()).filter(|n| !n.is_empty()))?;
        let checked = watched(&meter, "reading", || vault.check(&meter))?;
        show(out, &checked)?;
        if !checked.is_whole() {
            worst.push(checked.head.name());
        }
    }
    out.flush()?;
    ensure!(
        worst.is_empty(),
        "not whole: {}. `pellicula mend` with all the places, and a new folder for each lost one, \
         repairs what can be repaired",
        worst.join(", ")
    );
    Ok(())
}

pub(crate) fn mend(
    out: &mut impl Write,
    places: &[PathBuf],
    which: Option<&str>,
    meter: &Meter,
) -> Result<()> {
    let looked = places::look(places)?;
    warn_of_absent(&looked)?;
    let vault = looked.choose(which)?;
    let mended = watched(meter, "mending", || vault.mend(&looked, meter))?;
    for (share, path) in &mended.written {
        writeln!(out, "share {} written: {}", share + 1, path.display())?;
    }
    if !mended.without_place.is_empty() {
        let numbers: Vec<String> =
            mended.without_place.iter().map(|share| (share + 1).to_string()).collect();
        out.flush()?;
        bail!("share {} is still missing: give a new folder for each", numbers.join(", "));
    }
    if mended.written.is_empty() {
        writeln!(out, "every share is whole; nothing to mend")?;
    }
    Ok(())
}
