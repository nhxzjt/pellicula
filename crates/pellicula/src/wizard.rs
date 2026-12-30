//! Step-by-step questions for people who do not want to learn the options:
//! what running `pellicula` without arguments does.

mod places;

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use age::secrecy::ExposeSecret;
use anyhow::{Result, bail};
use pellicula::keys::{self, SecretString};
use pellicula::locale::Lang;
use pellicula::ops::{self, EncodeJob, Health, Preset};
use pellicula::{Meter, is_cancelled, stop};

/// Where questions go and answers come from.
pub(crate) struct Console<'a> {
    pub(crate) input: &'a mut dyn BufRead,
    pub(crate) out: &'a mut dyn Write,
    /// Ask for a secret without showing it.
    pub(crate) secret: &'a mut dyn FnMut(&str) -> Result<SecretString>,
}

/// Run the wizard on this process's terminal.
pub(crate) fn run_on_terminal(ffmpeg: &OsStr, yt_dlp: &OsStr) -> Result<()> {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = io::stdout();
    let mut secret = |label: &str| crate::secrets::prompt(label);
    writeln!(anstream::stdout(), "{}", crate::logo::coloured())?;
    let console = Console { input: &mut input, out: &mut out, secret: &mut secret };
    Wizard::new(console, Lang::detect(), ffmpeg, yt_dlp).run()
}

pub(crate) struct Wizard<'a> {
    io: Console<'a>,
    lang: Lang,
    ffmpeg: OsString,
    yt_dlp: OsString,
}

/// The answer stream ended: leave quietly.
#[derive(Debug)]
struct NoMoreInput;

impl std::fmt::Display for NoMoreInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no more input")
    }
}

impl std::error::Error for NoMoreInput {}

impl<'a> Wizard<'a> {
    pub(crate) fn new(io: Console<'a>, lang: Lang, ffmpeg: &OsStr, yt_dlp: &OsStr) -> Self {
        Self { io, lang, ffmpeg: ffmpeg.to_owned(), yt_dlp: yt_dlp.to_owned() }
    }

    fn vi(&self) -> bool {
        self.lang == Lang::Vi
    }

    /// Pick the text for the current language.
    fn tr<'s>(&self, en: &'s str, vi: &'s str) -> &'s str {
        if self.vi() { vi } else { en }
    }

    fn say(&mut self, text: &str) -> Result<()> {
        writeln!(self.io.out, "{text}")?;
        Ok(())
    }

    /// Ask a question; the answer without surrounding blanks.
    fn ask(&mut self, question: &str) -> Result<String> {
        write!(self.io.out, "{question}")?;
        self.io.out.flush()?;
        let mut line = String::new();
        if self.io.input.read_line(&mut line)? == 0 {
            writeln!(self.io.out)?;
            return Err(NoMoreInput.into());
        }
        Ok(line.trim().to_owned())
    }

    pub(crate) fn run(mut self) -> Result<()> {
        let title = format!(
            "Pellicula {}: {}",
            env!("CARGO_PKG_VERSION"),
            self.tr(
                "store files in a video, and get them back.",
                "cất file vào video, rồi lấy lại."
            )
        );
        self.say(&title)?;
        loop {
            stop::forget();
            let menu = self.tr(MENU_EN, MENU_VI);
            self.say(menu)?;
            let choice = match self.ask(self.tr("Choose 0-8: ", "Chọn 0-8: ")) {
                Ok(choice) => choice,
                Err(e) if e.is::<NoMoreInput>() => return Ok(()),
                Err(e) => return Err(e),
            };
            let done = match choice.as_str() {
                "1" => self.encode(),
                "2" => self.decode(),
                "3" => self.verify(),
                "4" => self.fetch(),
                "5" => self.list(),
                "6" => self.scatter(),
                "7" => self.gather(),
                "8" => self.care(),
                "0" | "q" | "Q" => return Ok(()),
                _ => {
                    let again = self.tr("Type a number from 0 to 8.", "Hãy gõ một số từ 0 đến 8.");
                    self.say(again)?;
                    continue;
                }
            };
            match done {
                Ok(()) => {}
                Err(e) if e.is::<NoMoreInput>() => return Ok(()),
                Err(e) if is_cancelled(&e) || stop::asked() => {
                    let stopped = self.tr("Stopped.", "Đã dừng.");
                    self.say(stopped)?;
                }
                Err(e) => {
                    let label = self.tr("Error", "Lỗi");
                    self.say(&format!("{label}: {e:#}"))?;
                }
            }
        }
    }

    /// Ask for one existing path until one is given; `None` if left empty.
    fn ask_existing(&mut self, question: &str) -> Result<Option<PathBuf>> {
        loop {
            let answer = self.ask(question)?;
            if answer.is_empty() {
                return Ok(None);
            }
            let path = PathBuf::from(unquote(&answer));
            if path.exists() {
                return Ok(Some(path));
            }
            let missing =
                format!("{} {}", self.tr("Not found:", "Không tìm thấy:"), path.display());
            self.say(&missing)?;
        }
    }

    /// Ask for one or more video files, such as all parts of one video.
    fn ask_videos(&mut self) -> Result<Option<Vec<PathBuf>>> {
        let question = self.tr(
            "Video file (drag it here and press Enter; for a video in parts, drag all parts): ",
            "File video (kéo vào đây rồi Enter; video nhiều phần thì kéo tất cả các phần): ",
        );
        loop {
            let answer = self.ask(question)?;
            if answer.is_empty() {
                return Ok(None);
            }
            let videos = split_paths(&answer);
            match videos.iter().find(|path| !path.is_file()) {
                None if !videos.is_empty() => return Ok(Some(videos)),
                missing => {
                    let what = missing.map(|p| p.display().to_string()).unwrap_or(answer);
                    let label = self.tr("Not a file:", "Không phải file:");
                    self.say(&format!("{label} {what}"))?;
                }
            }
        }
    }

    /// Ask for a path that does not exist yet, offering `suggested`.
    fn ask_new(&mut self, question: &str, suggested: &Path, replace_ok: bool) -> Result<PathBuf> {
        loop {
            let answer = self.ask(&format!("{question} [{}]: ", suggested.display()))?;
            let path = if answer.is_empty() {
                suggested.to_owned()
            } else {
                PathBuf::from(unquote(&answer))
            };
            if !path.exists() {
                return Ok(path);
            }
            if replace_ok {
                let replace = self.ask(&format!(
                    "{} {} [y/N]: ",
                    path.display(),
                    self.tr("exists. Replace it?", "đã có. Ghi đè?")
                ))?;
                if matches!(replace.as_str(), "y" | "Y" | "c" | "C") {
                    return Ok(path);
                }
            } else {
                let taken =
                    self.tr("already exists; choose another name.", "đã có; hãy chọn tên khác.");
                self.say(&format!("{} {taken}", path.display()))?;
            }
        }
    }

    fn new_passphrase(&mut self) -> Result<SecretString> {
        loop {
            let (first, again) = (
                self.tr("Password: ", "Mật khẩu: "),
                self.tr("Password again: ", "Nhập lại mật khẩu: "),
            );
            let one = (self.io.secret)(first)?;
            let two = (self.io.secret)(again)?;
            if one.expose_secret() == two.expose_secret() {
                return Ok(one);
            }
            let differ =
                self.tr("The passwords differ; try again.", "Hai lần nhập khác nhau; nhập lại.");
            self.say(differ)?;
        }
    }

    fn passphrase(&mut self) -> Result<SecretString> {
        let label = self.tr("Password: ", "Mật khẩu: ");
        (self.io.secret)(label)
    }

    fn encode(&mut self) -> Result<()> {
        let question = self.tr(
            "File or folder to store (drag it here and press Enter): ",
            "File hoặc thư mục cần cất (kéo vào đây rồi Enter): ",
        );
        let Some(input) = self.ask_existing(question)? else { return Ok(()) };
        let preset = loop {
            match self.ask(self.tr(SPEED_EN, SPEED_VI))?.as_str() {
                "" | "1" => break Preset::Fast,
                "2" => break Preset::Balanced,
                "3" => break Preset::Safe,
                _ => {}
            }
        };
        let suggested = free_name(&video_name_for(&input));
        let save_as = self.tr("Save the video as", "Lưu video thành");
        let output = self.ask_new(save_as, &suggested, true)?;
        let mut job = EncodeJob::new(input, output, preset);
        let split = loop {
            let answer = self.ask(self.tr(SPLIT_EN, SPLIT_VI))?;
            if answer.is_empty() {
                break None;
            }
            match answer.parse::<u32>() {
                Ok(minutes @ 1..=1440) => break Some(minutes),
                _ => {
                    self.say(self.tr("Type minutes from 1 to 1440.", "Gõ số phút từ 1 đến 1440."))?;
                }
            }
        };
        if let Some(minutes) = split {
            job.split_every(minutes);
            while let Some(taken) = ops::first_volume_there(&job.output) {
                let words =
                    self.tr("already exists; choose another name.", "đã có; hãy chọn tên khác.");
                self.say(&format!("{} {words}", taken.display()))?;
                job.output = self.ask_new(save_as, &free_name(&job.output), false)?;
            }
        } else {
            job.force = job.output.exists();
        }
        let passphrase = self.new_passphrase()?;
        let ffmpeg = self.ffmpeg.clone();
        let done = self.with_progress(|meter| {
            ops::encode(&ffmpeg, &job, keys::passphrase_encryptor(passphrase), meter)
        })?;
        let summary = if self.vi() {
            format!(
                "Xong: {} file ({}) thành {} video:",
                done.files,
                size(done.bytes),
                duration(done.seconds)
            )
        } else {
            format!(
                "Done: {} files ({}) in {} of video:",
                done.files,
                size(done.bytes),
                duration(done.seconds)
            )
        };
        self.say(&summary)?;
        for video in &done.videos {
            writeln!(self.io.out, "  {}", video.display())?;
        }
        let next = self.tr(
            "Next: upload it, then use 4 to download it back and 3 to check it before deleting anything.",
            "Tiếp theo: tải lên, rồi dùng 4 để tải về và 3 để kiểm tra trước khi xóa bất cứ thứ gì.",
        );
        self.say(next)?;
        let key = self.tr(
            "To lock with a key you can share instead of a password, run `pellicula keygen my.key`: the key is post-quantum, so the video stays closed against future quantum computers.",
            "Muốn khóa bằng khóa có thể chia sẻ thay cho mật khẩu, chạy `pellicula keygen my.key`: khóa này chống được máy tính lượng tử sau này.",
        );
        self.say(key)
    }

    fn decode(&mut self) -> Result<()> {
        let Some(videos) = self.ask_videos()? else { return Ok(()) };
        let suggested = free_name(&folder_name_for(&videos[0]));
        let question = self.tr("Put the files in a new folder", "Đặt file vào thư mục mới");
        let output = self.ask_new(question, &suggested, false)?;
        let passphrase = self.passphrase()?;
        let ffmpeg = self.ffmpeg.clone();
        let found = self.with_progress(|meter| {
            let identities = keys::passphrase_identities(passphrase);
            let limit = ops::default_limit(&output).unwrap_or(u64::MAX);
            ops::decode(&ffmpeg, &videos, &output, &identities, limit, meter)
        })?;
        self.losses(&found)?;
        let line = if self.vi() {
            format!(
                "Xong: {} file ({}) nằm trong {}",
                found.files,
                size(found.bytes),
                output.display()
            )
        } else {
            format!(
                "Done: {} files ({}) are in {}",
                found.files,
                size(found.bytes),
                output.display()
            )
        };
        self.say(&line)
    }

    fn list(&mut self) -> Result<()> {
        let Some(videos) = self.ask_videos()? else { return Ok(()) };
        let passphrase = self.passphrase()?;
        let ffmpeg = self.ffmpeg.clone();
        let mut entries = Vec::new();
        let found = self.with_progress(|meter| {
            let identities = keys::passphrase_identities(passphrase);
            ops::list(&ffmpeg, &videos, &identities, meter, |path, bytes| {
                entries.push((path.to_owned(), bytes));
            })
        })?;
        for (path, bytes) in &entries {
            match bytes {
                Some(bytes) => writeln!(self.io.out, "{:>10}  {path}", size(*bytes))?,
                None => writeln!(self.io.out, "{:>10}  {path}/", "")?,
            }
        }
        self.losses(&found)?;
        let total = format!("{} {}, {}", found.files, self.tr("files", "file"), size(found.bytes));
        self.say(&total)
    }

    fn verify(&mut self) -> Result<()> {
        let Some(videos) = self.ask_videos()? else { return Ok(()) };
        self.check(&videos)
    }

    fn check(&mut self, videos: &[PathBuf]) -> Result<()> {
        let ffmpeg = self.ffmpeg.clone();
        let health = self.with_progress(|meter| ops::verify(&ffmpeg, videos, meter))?;
        let verdict = verdict(self.lang, &health);
        self.say(&verdict)
    }

    fn fetch(&mut self) -> Result<()> {
        let url =
            self.ask(self.tr("Video address (https://...): ", "Địa chỉ video (https://...): "))?;
        if url.is_empty() {
            return Ok(());
        }
        let here = std::env::current_dir().unwrap_or_default();
        let suggested = free_name(&here.join("downloaded.mp4"));
        let output = self.ask_new(self.tr("Save it as", "Lưu thành"), &suggested, false)?;
        let downloading = self.tr("Downloading...", "Đang tải về...");
        self.say(downloading)?;
        ops::fetch(&self.ffmpeg, &self.yt_dlp, &url, &output, 1080)?;
        let checking = self.tr("Downloaded. Checking it:", "Đã tải về. Đang kiểm tra:");
        self.say(checking)?;
        self.check(&[output])
    }

    fn losses(&mut self, found: &ops::Recovered) -> Result<()> {
        self.damage(&found.stats, found.damaged.is_empty() && !found.names_lost)?;
        for lost in &found.damaged {
            let label = self.tr("Damaged, not written:", "Bị hỏng, không ghi ra:");
            self.say(&format!("{label} {} ({})", lost.path, size(lost.size)))?;
        }
        if found.names_lost {
            self.say(self.tr(
                "Part of the list of names is lost too: there may be more files that cannot be named.",
                "Một phần danh sách tên cũng bị mất: có thể còn file khác không biết tên.",
            ))?;
        }
        Ok(())
    }

    fn damage(&mut self, stats: &ops::DecodeStats, is_whole: bool) -> Result<()> {
        if stats.bad_frames + stats.rebuilt_frames == 0 {
            return Ok(());
        }
        let end = if is_whole {
            self.tr("nothing was lost.", "dữ liệu vẫn đủ.")
        } else {
            self.tr("not everything came back.", "không lấy lại được tất cả.")
        };
        let note = if self.vi() {
            format!(
                "Ghi chú: {} khung hỏng, {} khung được dựng lại; {end}",
                stats.bad_frames, stats.rebuilt_frames
            )
        } else {
            format!(
                "Note: {} frames were damaged and {} rebuilt; {end}",
                stats.bad_frames, stats.rebuilt_frames
            )
        };
        self.say(&note)
    }

    /// Run `job` on another thread, drawing a progress bar until it ends.
    fn with_progress<T: Send>(
        &mut self,
        job: impl FnOnce(&Meter) -> Result<T> + Send,
    ) -> Result<T> {
        let meter = Meter::new();
        let start = Instant::now();
        let unit = self.tr("frames", "khung");
        let left = self.tr("left", "còn lại");
        let out = &mut *self.io.out;
        let result = thread::scope(|scope| {
            let running = scope.spawn(|| job(&meter));
            while !running.is_finished() {
                let line = bar(&meter, start.elapsed(), unit, left);
                let _ = write!(out, "\r{line}");
                let _ = out.flush();
                thread::sleep(Duration::from_millis(200));
            }
            running.join()
        });
        let _ = write!(out, "\r{:60}\r", "");
        match result {
            Ok(result) => result,
            Err(_) => bail!("the job stopped unexpectedly"),
        }
    }
}

/// A one-line progress bar.
fn bar(meter: &Meter, elapsed: Duration, unit: &str, left: &str) -> String {
    let Some(per_mille) = meter.per_mille() else {
        return format!("... {} {unit}", meter.done());
    };
    let filled = usize::from(per_mille / 50);
    let mut line =
        format!("[{}{}] {:>3} %", "#".repeat(filled), "-".repeat(20 - filled), per_mille / 10);
    if (20..1000).contains(&per_mille) {
        let rest = elapsed.as_secs() * u64::from(1000 - per_mille) / u64::from(per_mille);
        line = format!("{line}  {} {left}", duration(rest));
    }
    line
}

fn verdict(lang: Lang, health: &Health) -> String {
    let stats = &health.stats;
    let spare = u32::from(stats.group_parity).saturating_sub(stats.worst_group_missing);
    let damaged = stats.bad_frames + stats.unreadable_headers;
    let vi = lang == Lang::Vi;
    let mut text = match (damaged + stats.rebuilt_frames, vi) {
        (0, false) => {
            format!("OK: all {} frames read cleanly; the data is complete.", stats.video_frames)
        }
        (0, true) => format!("Tốt: đọc sạch cả {} khung; dữ liệu đầy đủ.", stats.video_frames),
        (_, false) => format!(
            "OK: the data is complete; {damaged} of {} frames were damaged and repaired.",
            stats.video_frames
        ),
        (_, true) => format!(
            "Tốt: dữ liệu đầy đủ; {damaged} trên {} khung bị hỏng và đã được sửa.",
            stats.video_frames
        ),
    };
    let spare = if vi {
        format!("Mỗi nhóm còn chịu được mất thêm {spare} khung.")
    } else {
        format!("Each group can still lose {spare} more frames.")
    };
    text = format!("{text}\n{spare}");
    if health.is_worn() {
        text.push('\n');
        text.push_str(if vi {
            "Cảnh báo: đã dùng hơn nửa phần bảo vệ. Vẫn giải mã được, nhưng hãy giữ một bản khác."
        } else {
            "Warning: more than half of the protection is used up. It still decodes, but keep another copy."
        });
    }
    text
}

const MENU_EN: &str = "
What do you want to do?
  1. Turn a file or folder into a video
  2. Get the files back from a video
  3. Check a video (no password needed)
  4. Download a video from YouTube or another site, and check it
  5. See what a video holds
  6. Cut files over several places, so that some may be lost
  7. Get files back from those places
  8. Check those places, and mend them
  0. Quit";

const MENU_VI: &str = "
Bạn muốn làm gì?
  1. Biến file hoặc thư mục thành video
  2. Lấy file lại từ video
  3. Kiểm tra video (không cần mật khẩu)
  4. Tải video từ YouTube hoặc trang khác về, rồi kiểm tra
  5. Xem trong video có gì
  6. Chia file ra nhiều nơi, mất vài nơi vẫn không sao
  7. Lấy file lại từ các nơi đó
  8. Kiểm tra các nơi đó, và vá lại
  0. Thoát";

const SPEED_EN: &str = "Speed:
  1. Fast, about 350 kB/s (needs about 11 Mbit/s at 1080p)
  2. Balanced, about 88 kB/s
  3. Safe, about 29 kB/s (for hosts that compress hard)
Choose 1-3 [1]: ";

const SPEED_VI: &str = "Tốc độ:
  1. Nhanh, khoảng 350 kB/s (cần khoảng 11 Mbit/s ở 1080p)
  2. Vừa, khoảng 88 kB/s
  3. An toàn, khoảng 29 kB/s (cho trang nén mạnh)
Chọn 1-3 [1]: ";

const SPLIT_EN: &str = "Split into parts every how many minutes? (Enter for one video; YouTube allows up to 12 hours): ";

const SPLIT_VI: &str = "Chia thành nhiều phần, mỗi phần bao nhiêu phút? (Enter để làm một video; YouTube cho tối đa 12 giờ): ";

/// A path as typed or dropped, without surrounding quotes.
fn unquote(text: &str) -> &str {
    let text = text.trim();
    let text = text.strip_prefix("& ").unwrap_or(text).trim();
    for quote in ['"', '\''] {
        if let Some(inner) = text.strip_prefix(quote).and_then(|t| t.strip_suffix(quote)) {
            return inner;
        }
    }
    text
}

/// Several dropped paths: quoted ones may hold spaces, others are split on
/// blanks. A whole line naming one existing file is taken as it is. Sorted,
/// so the parts of a video come in order whatever order they were dropped in.
fn split_paths(text: &str) -> Vec<PathBuf> {
    let whole = PathBuf::from(unquote(text));
    if whole.is_file() {
        return vec![whole];
    }
    let mut paths = Vec::new();
    let mut chars = text.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut token = String::new();
        if c == '"' || c == '\'' {
            chars.next();
            for next in chars.by_ref() {
                if next == c {
                    break;
                }
                token.push(next);
            }
        } else {
            while let Some(&next) = chars.peek() {
                if next.is_whitespace() {
                    break;
                }
                token.push(next);
                chars.next();
            }
        }
        if !token.is_empty() {
            paths.push(PathBuf::from(token));
        }
    }
    paths.sort();
    paths
}

/// `notes.mp4` for `notes.txt` or the folder `notes`, beside it.
fn video_name_for(input: &Path) -> PathBuf {
    let stem = if input.is_dir() { input.file_name() } else { input.file_stem() };
    let stem = stem.map_or_else(|| "video".into(), |s| s.to_string_lossy().into_owned());
    input.with_file_name(format!("{stem}.mp4"))
}

/// A folder named after the video, beside it: `notes` for `notes.mp4`, and
/// `notes` for the parts `notes.001.mp4`, `notes.002.mp4`.
fn folder_name_for(video: &Path) -> PathBuf {
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = match stem.rsplit_once('.') {
        Some((base, number)) if number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit()) => {
            base
        }
        _ => stem.as_str(),
    };
    video.with_file_name(if base.is_empty() { "files" } else { base })
}

/// `path`, or `name (2).ext`, `name (3).ext` and so on, whichever is free.
fn free_name(path: &Path) -> PathBuf {
    let is_free = |path: &Path| !path.exists() && ops::first_volume_there(path).is_none();
    if is_free(path) {
        return path.to_owned();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..10_000)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|candidate| is_free(candidate))
        .unwrap_or_else(|| path.to_owned())
}

/// `1.5 MB` and so on, in powers of 1024.
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0;
    let mut scaled = u128::from(bytes) * 10;
    while scaled >= 10 * 1024 && unit < UNITS.len() - 1 {
        scaled /= 1024;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{}.{} {}", scaled / 10, scaled % 10, UNITS[unit])
    }
}

/// `1:02:03` or `2:03`.
pub(crate) fn duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
