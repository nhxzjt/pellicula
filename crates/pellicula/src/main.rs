//! Command-line front end. Run without arguments, it asks what to do.

mod help;
mod logo;
mod secrets;
mod shares;
mod wizard;

use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{self, ExitCode, Stdio};

use anyhow::{Context, Result, bail, ensure};
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand};
use pellicula::calibrate;
use pellicula::doctor::{self, State};
use pellicula::ops::{self, DecodeStats, EncodeJob, Preset};
use pellicula::places::{Lock, ScatterJob};
use pellicula::{Meter, keys, sandbox, stop};

use crate::secrets::{OpenArgs, SealArgs};

#[derive(Parser)]
#[command(version, about, propagate_version = true, max_term_width = 100, before_help = logo::LOGO,
    after_help = help::MAIN)]
struct Cli {
    /// Open the desktop app and return to the prompt.
    #[arg(short, long)]
    interface: bool,

    /// FFmpeg program to run.
    #[arg(
        long,
        global = true,
        default_value = "ffmpeg",
        value_name = "PATH",
        help_heading = help::ADVANCED
    )]
    ffmpeg: OsString,

    /// Confine FFmpeg with the operating system's sandbox (Windows, Linux, macOS).
    #[arg(
        long,
        global = true,
        value_enum,
        default_value_t = sandbox::Mode::Auto,
        env = "PELLICULA_SANDBOX",
        value_name = "MODE",
        help_heading = help::ADVANCED
    )]
    sandbox: sandbox::Mode,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Create a key file and print its public key.
    #[command(after_help = help::KEYGEN)]
    Keygen {
        /// Key file to create. Keep it safe: it decrypts your videos.
        output: PathBuf,
        /// Lock the key file with a passphrase, asked for on the terminal.
        #[arg(short, long)]
        passphrase: bool,
        /// Make a classic X25519 key (62 characters) instead of a hybrid post-quantum one
        /// (about 1950 characters). Only for a tool that cannot take the long key.
        #[arg(long)]
        classic: bool,
        /// Also write the public key as a QR code picture, KEY.svg, to print or show on a screen.
        #[arg(long)]
        qr: bool,
    },
    /// Encrypt a file or directory and turn it into a video.
    #[command(after_help = help::ENCODE)]
    Encode {
        /// File or directory to store.
        input: PathBuf,
        /// Video to write (MP4).
        output: PathBuf,
        #[command(flatten)]
        seal: SealArgs,
        /// Speed against the video bitrate needed to survive a host.
        #[arg(short = 's', long, value_enum, default_value_t = Preset::Fast)]
        preset: Preset,
        /// Edge of a data cell in pixels, overriding the preset.
        #[arg(long, value_parser = parse_cell, help_heading = help::ADVANCED)]
        cell: Option<u8>,
        /// Video frames each data frame is shown for, overriding the preset.
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=30), help_heading = help::ADVANCED)]
        hold: Option<u8>,
        /// Frames per second of the video, overriding the preset.
        #[arg(long, value_parser = clap::value_parser!(u8).range(10..=60), help_heading = help::ADVANCED)]
        fps: Option<u8>,
        /// Start a new video file every this many minutes, named
        /// `name.001.mp4`, `name.002.mp4` and so on. Hosts limit how long
        /// one video may be.
        #[arg(short = 'm', long, value_name = "MINUTES", value_parser = clap::value_parser!(u32).range(1..=1440))]
        volume_minutes: Option<u32>,
        /// Volume length in video frames, for tests.
        #[arg(long, hide = true, conflicts_with = "volume_minutes")]
        volume_frames: Option<u64>,
        /// Data frames per protection group.
        #[arg(long, default_value_t = 223, value_parser = clap::value_parser!(u8).range(1..), help_heading = help::ADVANCED)]
        group_data: u8,
        /// Parity frames per group: this many frames of a group may be lost.
        #[arg(long, default_value_t = 32, help_heading = help::ADVANCED)]
        group_parity: u8,
        /// x264 quality of the written video, lower is better.
        #[arg(long, default_value_t = 12, value_parser = clap::value_parser!(u8).range(0..=30), help_heading = help::ADVANCED)]
        crf: u8,
        /// Replace the output if it exists.
        #[arg(short, long)]
        force: bool,
        /// Format of the video: 1 (the one every version reads), or 2
        /// (one file can be read without the rest; FORMAT-2.md).
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=2), help_heading = help::ADVANCED)]
        format: u8,
        /// Format 2: groups per superblock, 1, 7, 11 or 13.
        #[arg(long, default_value_t = 11, value_parser = clap::value_parser!(u8).range(1..=13), hide = true)]
        depth: u8,
        /// Format 2: do not store file modification times.
        #[arg(long, help_heading = help::ADVANCED)]
        no_times: bool,
        /// Format 2: leave out the text at the start of each video that tells a person what it is.
        #[arg(long, help_heading = help::ADVANCED)]
        no_leader: bool,
    },
    /// Recover and decrypt what a video stores, into a new directory.
    #[command(after_help = help::DECODE)]
    Decode {
        /// Video to read, or all volumes of one in order.
        #[arg(required = true, num_args = 1.., value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
        /// Directory to create. It must not exist.
        #[arg(required = true)]
        output: PathBuf,
        #[command(flatten)]
        open: OpenArgs,
        /// Refuse to extract more than this many megabytes. Without it the limit is
        /// the free space in the folder of the output.
        #[arg(short = 'M', long, value_name = "MB")]
        max_size: Option<u64>,
        /// Recover only these files or directories (paths as `list` shows them),
        /// reading only the part of the video they lie in. Format 2 videos only.
        #[arg(long, num_args = 1.., value_name = "PATH")]
        only: Vec<String>,
    },
    /// Download a video from a host with yt-dlp, ready for `verify` and `decode`.
    #[command(after_help = help::FETCH)]
    Fetch {
        /// Address of the video, starting with https://.
        url: String,
        /// Video file to write.
        output: PathBuf,
        /// Picture height to ask the host for.
        #[arg(short = 'H', long, default_value_t = 1080)]
        height: u16,
        /// yt-dlp program to run.
        #[arg(long, default_value = "yt-dlp", value_name = "PATH", help_heading = help::ADVANCED)]
        yt_dlp: OsString,
    },
    /// Find the fastest settings a video host leaves readable.
    #[command(after_help = help::CALIBRATE)]
    Calibrate {
        #[command(subcommand)]
        step: Calibrate,
    },
    /// Show the names and sizes of what a video stores, without extracting.
    #[command(after_help = help::LIST)]
    List {
        /// Video to read, or all volumes of one in order.
        #[arg(required = true, value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// Check that a video can still be decoded and how much damage it has.
    ///
    /// Needs no key; run it on what a host gives back before trusting it.
    #[command(after_help = help::VERIFY)]
    Verify {
        /// Video to check, or all volumes of one in order.
        #[arg(required = true, value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
        /// Show where frames are lost, as times in the video, and with a key
        /// (`-i`, `-p` or `-P`) the files they hit. Format 2 videos only.
        #[arg(long)]
        map: bool,
        #[command(flatten)]
        open: OpenArgs,
    },
    #[command(
        about = "Lock a file or directory and cut it over several places, so that some of them are enough"
    )]
    #[command(after_help = help::SCATTER)]
    Scatter {
        #[arg(help = "File or directory to store")]
        input: PathBuf,
        #[arg(help = "Folders, each on its own drive or cloud: one share goes into each", required = true, num_args = 2.., value_name = "PLACE")]
        places: Vec<PathBuf>,
        #[arg(
            help = "How many of the places are enough to get everything back",
            short,
            long,
            value_name = "COUNT"
        )]
        need: usize,
        #[arg(help = "No password: cut the key over the shares too. That many places open the archive, and fewer show nothing", short, long, conflicts_with_all = ["recipient", "recipients_file", "passphrase", "passphrase_file"], help_heading = help::KEYS)]
        key_in_shares: bool,
        #[command(flatten)]
        seal: SealArgs,
        #[arg(help = "Do not store file modification times", long, help_heading = help::ADVANCED)]
        no_times: bool,
    },
    #[command(about = "Bring the files back from enough places, into a new directory")]
    #[command(after_help = help::GATHER)]
    Gather {
        #[arg(help = "Folders that hold shares (or the share files), then the directory to make", required = true, num_args = 1.., value_name = "PLACE")]
        places: Vec<PathBuf>,
        #[arg(help = "Show what is inside instead; no directory is made", short, long, conflicts_with_all = ["only", "max_size"])]
        list: bool,
        #[arg(
            help = "Only this file or directory of the archive. May be given several times",
            long,
            value_name = "PATH"
        )]
        only: Vec<String>,
        #[arg(
            help = "Which archive, when the places hold several",
            short,
            long,
            value_name = "NAME"
        )]
        which: Option<String>,
        #[arg(
            help = "Refuse to write more megabytes than this (default: the free space)",
            short = 'M',
            long,
            value_name = "MB"
        )]
        max_size: Option<u64>,
        #[command(flatten)]
        open: OpenArgs,
    },
    #[command(
        about = "Read every byte of the shares and say which places are whole. Needs no password"
    )]
    #[command(after_help = help::CHECK)]
    Check {
        #[arg(help = "Every place the archive was cut over", required = true, num_args = 1.., value_name = "PLACE")]
        places: Vec<PathBuf>,
        #[arg(
            help = "Only this archive, when the places hold several",
            short,
            long,
            value_name = "NAME"
        )]
        which: Option<String>,
    },
    #[command(about = "Repair damaged shares and make lost ones again. Needs no password")]
    #[command(after_help = help::MEND)]
    Mend {
        #[arg(help = "The places left, and a new folder for each lost one", required = true, num_args = 1.., value_name = "PLACE")]
        places: Vec<PathBuf>,
        #[arg(
            help = "Which archive, when the places hold several",
            short,
            long,
            value_name = "NAME"
        )]
        which: Option<String>,
    },
    /// Check that everything needed is installed and works.
    #[command(after_help = help::DOCTOR)]
    Doctor {
        /// yt-dlp program to look for.
        #[arg(long, default_value = "yt-dlp", value_name = "PATH", help_heading = help::ADVANCED)]
        yt_dlp: OsString,
    },
    /// Ask step by step what to do (what running without arguments does).
    Wizard {
        /// yt-dlp program to run for downloads.
        #[arg(long, default_value = "yt-dlp", value_name = "PATH", help_heading = help::ADVANCED)]
        yt_dlp: OsString,
    },
}

#[derive(Subcommand)]
enum Calibrate {
    /// Write a probe video to upload to the host.
    Make {
        /// Video file to write.
        output: PathBuf,
        /// Seconds of video per setting. Longer probes judge a host better.
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(1..=120))]
        seconds: u8,
        /// Frames per second; run once with 60 to judge `--preset max`.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u8).range(10..=60))]
        fps: u8,
        /// x264 quality of the probe, as for `encode`.
        #[arg(long, default_value_t = 18, value_parser = clap::value_parser!(u8).range(0..=40))]
        crf: u8,
    },
    /// Read a probe video downloaded from the host and recommend settings.
    Read {
        /// The downloaded probe.
        input: PathBuf,
        /// Frames per second the probe was made with.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u8).range(10..=60))]
        fps: u8,
    },
}

fn parse_cell(text: &str) -> Result<u8, String> {
    use pellicula_codec::Layout;
    text.parse()
        .ok()
        .filter(|&cell| Layout::from_profile(cell).is_some())
        .ok_or_else(|| format!("must be one of {:?}", Layout::CELLS))
}

fn main() -> ExitCode {
    if let Some(code) = sandbox::helper() {
        return code;
    }
    stop::listen();
    // Started with no arguments, as a double click does: ask what to do.
    if std::env::args_os().len() == 1 {
        if !io::stdin().is_terminal() {
            let _ = Cli::command().print_help();
            return ExitCode::FAILURE;
        }
        return report(wizard::run_on_terminal(
            &OsString::from("ffmpeg"),
            &OsString::from("yt-dlp"),
        ));
    }
    let cli = Cli::parse();
    sandbox::set_mode(cli.sandbox);
    match (cli.interface, cli.command) {
        (true, None) => {
            report(std::env::current_exe().map_err(Into::into).and_then(|this| open_app(&this)))
        }
        (false, Some(command)) => report(run(command, &cli.ffmpeg)),
        (true, Some(_)) => Cli::command()
            .error(ErrorKind::ArgumentConflict, "--interface is used without a command")
            .exit(),
        (false, None) => {
            Cli::command().error(ErrorKind::MissingSubcommand, "a command is needed").exit()
        }
    }
}

/// Print what works and what does not; fail if something is missing.
fn diagnose(out: &mut dyn Write, ffmpeg: &OsStr, yt_dlp: &OsStr) -> Result<()> {
    let mut bad = 0_u32;
    for finding in doctor::examine(ffmpeg, yt_dlp) {
        let mark = match finding.state {
            State::Good => "ok",
            State::Note => "note",
            State::Bad => "BAD",
        };
        bad += u32::from(finding.state == State::Bad);
        writeln!(out, "{mark:<5} {:<8} {}", finding.part, finding.detail)?;
    }
    ensure!(bad == 0, "{bad} of these need attention; running the installer again adds them");
    writeln!(out, "everything works")?;
    Ok(())
}

/// Start the desktop app shipped beside `this` program and leave it running.
fn open_app(this: &Path) -> Result<()> {
    let app = this.with_file_name(format!("pellicula-gui{}", std::env::consts::EXE_SUFFIX));
    ensure!(app.is_file(), "the desktop app is not here: {}", app.display());
    let mut cmd = process::Command::new(&app);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own group, so that closing the terminal does not close the app.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd.spawn().with_context(|| format!("cannot start {}", app.display()))?;
    Ok(())
}

fn report(result: Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) if stop::asked() => {
            let _ = writeln!(io::stderr(), "stopped; nothing half-made was left behind");
            ExitCode::from(stop::exit_code())
        }
        Err(error) => {
            // Nothing useful can be done if stderr itself is gone.
            let _ = writeln!(io::stderr(), "error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn keygen(
    out: &mut impl Write,
    output: &Path,
    passphrase: bool,
    classic: bool,
    qr: bool,
) -> Result<()> {
    let passphrase = if passphrase {
        Some(secrets::new_passphrase("Passphrase for the key file: ", "Passphrase again: ")?)
    } else {
        None
    };
    let kind = if classic { keys::KeyKind::Classic } else { keys::KeyKind::Hybrid };
    let public = keys::generate(output, passphrase, kind)?;
    writeln!(out, "public key: {public}")?;
    writeln!(
        io::stderr(),
        "The same public key is in {}.pub: give it with -R to whoever locks videos for you.",
        output.display()
    )?;
    if qr {
        let mut picture = output.as_os_str().to_owned();
        picture.push(".svg");
        let picture = PathBuf::from(picture);
        let svg = keys::qr_svg(&public)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&picture)
            .and_then(|mut file| file.write_all(svg.as_bytes()))
            .with_context(|| format!("cannot write {}", picture.display()))?;
        writeln!(io::stderr(), "QR code of the public key: {}", picture.display())?;
    }
    Ok(())
}

fn calibrated(out: &mut impl Write, ffmpeg: &OsStr, step: Calibrate) -> Result<()> {
    let said = match step {
        Calibrate::Make { output, seconds, fps, crf } => {
            ensure!(!output.exists(), "{} already exists", output.display());
            let mut said = String::new();
            ops::into_place(&output, |partial| {
                said = calibrate::make(ffmpeg, partial, seconds, fps, crf)?;
                Ok(())
            })?;
            said
        }
        Calibrate::Read { input, fps } => calibrate::read(ffmpeg, &input, fps)?,
    };
    writeln!(out, "{said}")?;
    Ok(())
}

fn in_places(out: &mut impl Write, command: Command, meter: &Meter) -> Result<()> {
    match command {
        Command::Scatter { input, places, need, key_in_shares, seal, no_times } => {
            let lock = if key_in_shares { Lock::Shares } else { Lock::With(seal.encryptor()?) };
            let job = ScatterJob { input, places, need, times: !no_times };
            shares::scatter(out, &job, lock, meter)?;
        }
        Command::Gather { places, list, only, which, max_size, open } => {
            let wish = shares::Wish { list, only, which, max_size };
            shares::gather(out, places, &wish, &open, meter)?;
        }
        Command::Check { places, which } => shares::check(out, &places, which.as_deref())?,
        Command::Mend { places, which } => {
            shares::mend(out, &places, which.as_deref(), meter)?;
        }
        _ => bail!("not a command for shares"),
    }
    Ok(())
}

fn run(command: Command, ffmpeg: &OsStr) -> Result<()> {
    let meter = Meter::new();
    let mut out = io::stdout().lock();
    match command {
        Command::Keygen { output, passphrase, classic, qr } => {
            keygen(&mut out, &output, passphrase, classic, qr)?;
        }
        Command::Encode {
            input,
            output,
            seal,
            preset,
            cell,
            hold,
            fps,
            volume_minutes,
            volume_frames,
            group_data,
            group_parity,
            crf,
            force,
            format,
            depth,
            no_times,
            no_leader,
        } => {
            let mut job = EncodeJob::new(input, output, preset);
            job.cell = cell.unwrap_or(job.cell);
            job.hold = hold.unwrap_or(job.hold);
            job.fps = fps.unwrap_or(job.fps);
            if let Some(minutes) = volume_minutes {
                job.split_every(minutes);
            }
            job.volume_frames = job.volume_frames.or(volume_frames);
            (job.group_data, job.group_parity, job.crf, job.force) =
                (group_data, group_parity, crf, force);
            (job.format, job.depth, job.times) = (format, depth, !no_times);
            job.leader = !no_leader;
            let encoded = ops::encode(ffmpeg, &job, seal.encryptor()?, &meter)?;
            for path in &encoded.skipped {
                writeln!(io::stderr(), "note: skipped {} (not a regular file)", path.display())?;
            }
            let files = match encoded.videos.len() {
                1 => String::new(),
                count => format!(" in {count} files"),
            };
            writeln!(
                out,
                "{} files, {} bytes -> {} data frames, {} s of video{files}\n\
                 after uploading, run `pellicula verify` on the host's copy before deleting anything",
                encoded.files, encoded.bytes, encoded.frames, encoded.seconds
            )?;
        }
        Command::Doctor { yt_dlp } => diagnose(&mut out, ffmpeg, &yt_dlp)?,
        Command::Fetch { url, output, height, yt_dlp } => {
            ops::fetch(ffmpeg, &yt_dlp, &url, &output, height)?;
        }
        Command::Decode { inputs, output, open, max_size, only } => {
            decode(&mut out, ffmpeg, &inputs, &output, &open, max_size, &only, &meter)?;
        }
        Command::Calibrate { step } => calibrated(&mut out, ffmpeg, step)?,
        Command::List { inputs, open } => {
            let identities = open.identities()?;
            let mut printed = Ok(());
            let found = ops::list(ffmpeg, &inputs, &identities, &meter, |path, size| {
                let line = match size {
                    Some(size) => writeln!(out, "{size:>14}  {path}"),
                    None => writeln!(out, "{:>14}  {path}/", "-"),
                };
                if printed.is_ok() {
                    printed = line;
                }
            })?;
            printed?;
            report_damage(&found.stats)?;
            let read =
                found.listed_frames.map_or(String::new(), |n| format!("; read {n} video frames"));
            writeln!(out, "{} files, {} bytes{read}", found.files, found.bytes)?;
        }
        Command::Verify { inputs, map, open } => {
            verify(&mut out, ffmpeg, &inputs, map.then_some(&open), &meter)?;
        }
        command @ (Command::Scatter { .. }
        | Command::Gather { .. }
        | Command::Check { .. }
        | Command::Mend { .. }) => in_places(&mut out, command, &meter)?,
        Command::Wizard { yt_dlp } => {
            drop(out);
            return wizard::run_on_terminal(ffmpeg, &yt_dlp);
        }
    }
    Ok(())
}

/// Check a video; with `map`, also say where frames are lost.
fn verify(
    out: &mut impl Write,
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    map: Option<&OpenArgs>,
    meter: &Meter,
) -> Result<()> {
    let Some(open) = map else {
        return show_health(out, &ops::verify(ffmpeg, inputs, meter)?);
    };
    let identities = if open.given() { open.identities()? } else { Vec::new() };
    let (health, report) = ops::verify_map(ffmpeg, inputs, &identities, meter)?;
    write!(out, "{}", report.text)?;
    ensure!(
        report.beyond_repair == 0,
        "{} data frames cannot be rebuilt: the video does not decode completely",
        report.beyond_repair
    );
    show_health(out, &health)
}

/// Extract the stored files, within the limit given or the free space.
#[allow(clippy::too_many_arguments)]
fn decode(
    out: &mut impl Write,
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    open: &OpenArgs,
    max_size: Option<u64>,
    only: &[String],
    meter: &Meter,
) -> Result<()> {
    let identities = open.identities()?;
    let limit = match max_size {
        Some(mb) => mb.saturating_mul(1 << 20),
        None => ops::default_limit(output).unwrap_or(u64::MAX),
    };
    if limit != u64::MAX {
        let how = if max_size.is_some() { "as asked" } else { "the free space" };
        writeln!(io::stderr(), "note: writing at most {} MB ({how})", limit >> 20)?;
    }
    let found = if only.is_empty() {
        ops::decode(ffmpeg, inputs, output, &identities, limit, meter)?
    } else {
        ops::decode_only(ffmpeg, inputs, output, only, &identities, limit, meter)?
    };
    report_damage(&found.stats)?;
    writeln!(
        out,
        "{} files, {} bytes recovered from {} video frames",
        found.files, found.bytes, found.stats.video_frames
    )?;
    if !found.damaged.is_empty() || found.names_lost {
        out.flush()?;
        let mut err = io::stderr();
        for d in &found.damaged {
            let at = d.at.as_ref().map_or(String::new(), |a| format!(", {a}"));
            writeln!(err, "damaged, not written: {} ({} bytes{at})", d.path, d.size)?;
        }
        if found.names_lost {
            writeln!(
                err,
                "the table of contents is lost and a record's head with it: files after the last \
                 one read cannot be named, there may be more"
            )?;
        }
        bail!(
            "not everything came back: {} files were given back whole, {} could not be (listed above){}",
            found.files,
            found.damaged.len(),
            if found.names_lost { ", and more cannot be named" } else { "" }
        );
    }
    Ok(())
}

fn show_health(out: &mut impl Write, health: &ops::Health) -> Result<()> {
    let stats = &health.stats;
    let parity = stats.group_parity;
    writeln!(out, "stream      complete, {} encrypted bytes", health.bytes)?;
    writeln!(
        out,
        "layout      {} px cells, groups of {} data + {parity} parity frames",
        stats.cell, stats.group_data
    )?;
    writeln!(
        out,
        "frames      {} video, {} good, {} unreadable, {} rebuilt",
        stats.video_frames,
        stats.good_frames,
        stats.bad_frames + stats.unreadable_headers,
        stats.rebuilt_frames
    )?;
    writeln!(out, "worst group missing {} of the {parity} it can lose", stats.worst_group_missing)?;
    if health.is_worn() {
        bail!("decodable, but more than half of the protection is used up; keep another copy");
    }
    writeln!(out, "ok")?;
    Ok(())
}

fn report_damage(stats: &DecodeStats) -> Result<()> {
    if stats.bad_frames + stats.rebuilt_frames > 0 {
        writeln!(
            io::stderr(),
            "note: {} frames were unreadable, {} were rebuilt; worst group was missing {} of {}",
            stats.bad_frames,
            stats.rebuilt_frames,
            stats.worst_group_missing,
            stats.group_parity,
        )?;
    }
    Ok(())
}
