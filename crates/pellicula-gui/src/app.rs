//! The window: four tabs, one job at a time.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use pellicula::keys::{self, SecretString};
use pellicula::locale::Lang;
use pellicula::ops::{self, EncodeJob, Health, Preset};
use pellicula::{Meter, is_cancelled};

use crate::form::{self, Lock};
use crate::texts::{self, Texts};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Encode,
    Decode,
    Check,
    Download,
}

/// What a finished job has to say.
enum Outcome {
    Done { lines: Vec<String>, warning: Option<String>, listing: Vec<String> },
    Failed(String),
    Stopped,
}

impl Outcome {
    fn from_error(error: &anyhow::Error) -> Self {
        if is_cancelled(error) { Self::Stopped } else { Self::Failed(format!("{error:#}")) }
    }
}

struct Running {
    meter: Arc<Meter>,
    started: Instant,
    label: &'static str,
    handle: JoinHandle<Outcome>,
}

/// How the encode job is locked, taken out of the form when it starts.
enum Seal {
    Password(SecretString),
    Keys(PathBuf),
}

pub(crate) struct App {
    lang: Lang,
    tab: Tab,
    ffmpeg: OsString,
    yt_dlp: OsString,
    // Make a video.
    input: Option<PathBuf>,
    input_size: u64,
    video_out: String,
    preset: Preset,
    split: bool,
    split_minutes: u32,
    enc_lock: Lock,
    pass1: String,
    pass2: String,
    public_key: Option<PathBuf>,
    // Get files back.
    videos: Vec<PathBuf>,
    folder_out: String,
    dec_lock: Lock,
    dec_pass: String,
    private_key: Option<PathBuf>,
    // Check.
    check_videos: Vec<PathBuf>,
    // Download.
    url: String,
    download_out: String,
    running: Option<Running>,
    outcome: Option<Outcome>,
}

impl App {
    pub(crate) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        use_system_font(&cc.egui_ctx);
        let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_owned));
        Self {
            lang: Lang::detect(),
            tab: Tab::Encode,
            ffmpeg: form::find_tool("ffmpeg", beside.as_deref()),
            yt_dlp: form::find_tool("yt-dlp", beside.as_deref()),
            input: None,
            input_size: 0,
            video_out: String::new(),
            preset: Preset::Fast,
            split: false,
            split_minutes: 600,
            enc_lock: Lock::Password,
            pass1: String::new(),
            pass2: String::new(),
            public_key: None,
            videos: Vec::new(),
            folder_out: String::new(),
            dec_lock: Lock::Password,
            dec_pass: String::new(),
            private_key: None,
            check_videos: Vec::new(),
            url: String::new(),
            download_out: default_download().display().to_string(),
            running: None,
            outcome: None,
        }
    }

    fn t(&self) -> &'static Texts {
        texts::texts(self.lang)
    }

    fn set_input(&mut self, path: PathBuf) {
        self.input_size = form::tree_size(&path);
        self.video_out = form::video_for(&path).display().to_string();
        self.input = Some(path);
    }

    fn set_videos(&mut self, videos: Vec<PathBuf>) {
        self.videos = form::in_order(videos);
        if let Some(first) = self.videos.first() {
            self.folder_out = form::folder_for(first).display().to_string();
        }
    }

    /// Files dropped on the window go to the open tab.
    fn take_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        if dropped.is_empty() || self.running.is_some() {
            return;
        }
        match self.tab {
            Tab::Encode => {
                if let Some(first) = dropped.into_iter().next() {
                    self.set_input(first);
                }
            }
            Tab::Decode => self.set_videos(dropped),
            Tab::Check => self.check_videos = form::in_order(dropped),
            Tab::Download => return,
        }
        self.outcome = None;
    }

    /// Collect a finished job.
    fn poll(&mut self) {
        let Some(running) = self.running.take_if(|r| r.handle.is_finished()) else { return };
        let outcome = running
            .handle
            .join()
            .unwrap_or_else(|_| Outcome::Failed("the job stopped unexpectedly".to_owned()));
        // Names used by this job are taken now; suggest fresh ones.
        if let Some(input) = &self.input {
            self.video_out = form::video_for(input).display().to_string();
        }
        if let Some(first) = self.videos.first() {
            self.folder_out = form::folder_for(first).display().to_string();
        }
        self.download_out =
            form::free_name(Path::new(self.download_out.trim())).display().to_string();
        self.outcome = Some(outcome);
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        job: impl FnOnce(&Meter) -> Outcome + Send + 'static,
    ) {
        let meter = Arc::new(Meter::new());
        let shared = Arc::clone(&meter);
        let ctx = ctx.clone();
        let handle = thread::spawn(move || {
            let outcome = job(&shared);
            ctx.request_repaint();
            outcome
        });
        self.running = Some(Running { meter, started: Instant::now(), label, handle });
        self.outcome = None;
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Pellicula").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.selectable_value(&mut self.lang, Lang::Vi, "VI");
                ui.selectable_value(&mut self.lang, Lang::En, "EN");
            });
        });
        ui.label(RichText::new(self.t().tagline).weak());
        ui.add_space(6.0);
        let t = self.t();
        ui.horizontal(|ui| {
            for (tab, name) in [
                (Tab::Encode, t.tab_encode),
                (Tab::Decode, t.tab_decode),
                (Tab::Check, t.tab_check),
                (Tab::Download, t.tab_download),
            ] {
                let enabled = self.running.is_none();
                if ui
                    .add_enabled(enabled, egui::Button::selectable(self.tab == tab, name))
                    .clicked()
                {
                    self.tab = tab;
                    self.outcome = None;
                }
            }
        });
        ui.add_space(4.0);
    }

    fn encode_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let picked: Vec<PathBuf> = self.input.iter().cloned().collect();
        let detail = self.input.as_ref().map(|_| form::size(self.input_size));
        drop_zone(ui, t.drop_input, hovering, &picked, detail);
        ui.horizontal(|ui| {
            if ui.button(t.pick_file).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                self.set_input(path);
            }
            if ui.button(t.pick_folder).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.set_input(path);
            }
        });

        section(ui, t.speed);
        for (preset, name, note) in [
            (Preset::Fast, t.fast, t.fast_note),
            (Preset::Balanced, t.balanced, t.balanced_note),
            (Preset::Safe, t.safe, t.safe_note),
        ] {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.preset, preset, name);
                ui.label(RichText::new(note).weak());
            });
        }

        section(ui, t.save_video_as);
        path_field(ui, &mut self.video_out, t.choose, || {
            rfd::FileDialog::new().add_filter("MP4", &["mp4"]).save_file()
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.split, t.split);
            ui.add_enabled(
                self.split,
                egui::DragValue::new(&mut self.split_minutes)
                    .range(1..=720)
                    .suffix(format!(" {}", t.minutes)),
            );
        });
        ui.label(RichText::new(t.split_note).weak().small());

        section(ui, t.lock_with);
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.enc_lock, Lock::Password, t.password);
            ui.radio_value(&mut self.enc_lock, Lock::KeyFile, t.key_file);
        });
        match self.enc_lock {
            Lock::Password => {
                secret_field(ui, &mut self.pass1, t.password);
                secret_field(ui, &mut self.pass2, t.password_again);
                ui.label(RichText::new(t.password_note).color(warn_color(ui)).small());
            }
            Lock::KeyFile => {
                key_field(ui, &mut self.public_key, t.public_key_file, t.choose, &["pub"]);
                ui.label(RichText::new(t.key_note).small());
            }
        }

        let mut ready = form::encode_ready(
            self.input.as_deref(),
            &self.video_out,
            self.enc_lock,
            (&self.pass1, &self.pass2),
            self.public_key.as_deref(),
        );
        if ready.is_ok() && !self.split && Path::new(self.video_out.trim()).exists() {
            ready = Err(form::Missing::OutputExists);
        }
        if start_button(ui, self.lang, t.start_encode, ready) {
            self.start_encode(ui.ctx());
        }
    }

    fn start_encode(&mut self, ctx: &egui::Context) {
        let Some(input) = self.input.clone() else { return };
        let mut job = EncodeJob::new(input, PathBuf::from(self.video_out.trim()), self.preset);
        if self.split {
            job.split_every(self.split_minutes);
        }
        let seal = match (self.enc_lock, &self.public_key) {
            (Lock::KeyFile, Some(key)) => Seal::Keys(key.clone()),
            _ => Seal::Password(SecretString::from(std::mem::take(&mut self.pass1))),
        };
        self.pass2.clear();
        let (ffmpeg, lang) = (self.ffmpeg.clone(), self.lang);
        self.start(ctx, self.t().working, move |meter| {
            let encryptor = match seal {
                Seal::Password(passphrase) => Ok(keys::passphrase_encryptor(passphrase)),
                Seal::Keys(path) => {
                    keys::read_recipients(&path).and_then(|keys| keys::recipients_encryptor(&keys))
                }
            };
            match encryptor.and_then(|e| ops::encode(&ffmpeg, &job, e, meter)) {
                Ok(done) => {
                    let mut lines = vec![match lang {
                        Lang::Vi => format!(
                            "{} file ({}) thành {} video:",
                            done.files,
                            form::size(done.bytes),
                            form::duration(done.seconds)
                        ),
                        Lang::En => format!(
                            "{} files ({}) in {} of video:",
                            done.files,
                            form::size(done.bytes),
                            form::duration(done.seconds)
                        ),
                    }];
                    lines.extend(done.videos.iter().map(|v| format!("  {}", v.display())));
                    lines.push(texts::texts(lang).next_upload.to_owned());
                    Outcome::Done { lines, warning: None, listing: Vec::new() }
                }
                Err(error) => Outcome::from_error(&error),
            }
        });
    }

    fn decode_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let videos = self.videos.clone();
        drop_zone(ui, t.drop_videos, hovering, &videos, None);
        if ui.button(t.pick_videos).clicked()
            && let Some(paths) = video_dialog().pick_files()
        {
            self.set_videos(paths);
        }

        section(ui, t.put_files_in);
        path_field(ui, &mut self.folder_out, t.choose, || rfd::FileDialog::new().pick_folder());

        section(ui, t.lock_with);
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.dec_lock, Lock::Password, t.password);
            ui.radio_value(&mut self.dec_lock, Lock::KeyFile, t.key_file);
        });
        match self.dec_lock {
            Lock::Password => secret_field(ui, &mut self.dec_pass, t.password),
            Lock::KeyFile => {
                key_field(ui, &mut self.private_key, t.private_key_file, t.choose, &[]);
            }
        }

        let lock = (self.dec_lock, self.dec_pass.as_str(), self.private_key.as_deref());
        let ready =
            form::decode_ready(&self.videos, Some(&self.folder_out), lock.0, lock.1, lock.2);
        let list_ready = form::decode_ready(&self.videos, None, lock.0, lock.1, lock.2);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let big = egui::vec2(160.0, 34.0);
            if ui
                .add_enabled(
                    ready.is_ok(),
                    egui::Button::new(RichText::new(t.start_decode).strong()).min_size(big),
                )
                .clicked()
            {
                self.start_decode(ui.ctx(), false);
            }
            if ui
                .add_enabled(list_ready.is_ok(), egui::Button::new(t.start_list).min_size(big))
                .clicked()
            {
                self.start_decode(ui.ctx(), true);
            }
        });
        if let Err(missing) = ready {
            ui.label(RichText::new(texts::missing(self.lang, missing)).weak());
        }
        sandbox_note(ui, t);
    }

    fn start_decode(&mut self, ctx: &egui::Context, only_list: bool) {
        let videos = self.videos.clone();
        let output = PathBuf::from(self.folder_out.trim());
        let key = match (self.dec_lock, &self.private_key) {
            (Lock::KeyFile, Some(path)) => Err(path.clone()),
            _ => Ok(SecretString::from(std::mem::take(&mut self.dec_pass))),
        };
        let (ffmpeg, lang) = (self.ffmpeg.clone(), self.lang);
        self.start(ctx, self.t().working, move |meter| {
            let identities = match key {
                Ok(passphrase) => Ok(keys::passphrase_identities(passphrase)),
                Err(path) => keys::read_identities(&[path]),
            };
            let identities = match identities {
                Ok(identities) => identities,
                Err(error) => return Outcome::from_error(&error),
            };
            if only_list {
                let mut listing = Vec::new();
                let found = ops::list(&ffmpeg, &videos, &identities, meter, |path, size| {
                    listing.push(match size {
                        Some(size) => format!("{:>10}  {path}", form::size(size)),
                        None => format!("{:>10}  {path}/", ""),
                    });
                });
                return match found {
                    Ok(found) => Outcome::Done {
                        lines: vec![format!(
                            "{} {}, {}",
                            found.files,
                            texts::texts(lang).files,
                            form::size(found.bytes)
                        )],
                        warning: None,
                        listing,
                    },
                    Err(error) => Outcome::from_error(&error),
                };
            }
            match ops::decode(&ffmpeg, &videos, &output, &identities, u64::MAX, meter) {
                Ok(found) => Outcome::Done {
                    lines: vec![match lang {
                        Lang::Vi => format!(
                            "{} file ({}) nằm trong {}",
                            found.files,
                            form::size(found.bytes),
                            output.display()
                        ),
                        Lang::En => format!(
                            "{} files ({}) are in {}",
                            found.files,
                            form::size(found.bytes),
                            output.display()
                        ),
                    }],
                    warning: None,
                    listing: Vec::new(),
                },
                Err(error) => Outcome::from_error(&error),
            }
        });
    }

    fn check_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        ui.label(t.check_note);
        ui.add_space(4.0);
        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let videos = self.check_videos.clone();
        drop_zone(ui, t.drop_videos, hovering, &videos, None);
        if ui.button(t.pick_videos).clicked()
            && let Some(paths) = video_dialog().pick_files()
        {
            self.check_videos = form::in_order(paths);
        }
        let ready = if self.check_videos.is_empty() { Err(form::Missing::Videos) } else { Ok(()) };
        if start_button(ui, self.lang, t.start_check, ready) {
            let (videos, ffmpeg, lang) =
                (self.check_videos.clone(), self.ffmpeg.clone(), self.lang);
            self.start(ui.ctx(), t.working, move |meter| {
                match ops::verify(&ffmpeg, &videos, meter) {
                    Ok(health) => healthy(lang, &health, Vec::new()),
                    Err(error) => Outcome::from_error(&error),
                }
            });
        }
        sandbox_note(ui, t);
    }

    fn download_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        ui.label(t.download_note);
        section(ui, t.address);
        ui.add(
            egui::TextEdit::singleline(&mut self.url)
                .hint_text("https://www.youtube.com/watch?v=…")
                .desired_width(f32::INFINITY),
        );
        section(ui, t.save_as);
        path_field(ui, &mut self.download_out, t.choose, || {
            rfd::FileDialog::new().add_filter("MP4", &["mp4"]).save_file()
        });
        let ready = form::download_ready(&self.url, &self.download_out);
        if start_button(ui, self.lang, t.start_download, ready) {
            let url = self.url.trim().to_owned();
            let output = PathBuf::from(self.download_out.trim());
            let (ffmpeg, yt_dlp, lang) = (self.ffmpeg.clone(), self.yt_dlp.clone(), self.lang);
            self.start(ui.ctx(), t.downloading, move |meter| {
                if let Err(error) = ops::fetch(&ffmpeg, &yt_dlp, &url, &output, 1080) {
                    return Outcome::from_error(&error);
                }
                match ops::verify(&ffmpeg, std::slice::from_ref(&output), meter) {
                    Ok(health) => healthy(lang, &health, vec![output.display().to_string()]),
                    Err(error) => Outcome::from_error(&error),
                }
            });
        }
        sandbox_note(ui, t);
    }

    fn progress(&self, ui: &mut egui::Ui) {
        let Some(running) = &self.running else { return };
        let t = self.t();
        ui.add_space(10.0);
        ui.label(RichText::new(running.label).strong());
        let bar = match running.meter.per_mille() {
            Some(per_mille) => {
                let mut text = format!("{} %", per_mille / 10);
                if let Some(rest) = form::remaining(running.started.elapsed().as_secs(), per_mille)
                {
                    text = format!("{text} · {} {}", form::duration(rest), t.left);
                }
                egui::ProgressBar::new(f32::from(per_mille) / 1000.0).text(text)
            }
            None if running.meter.done() > 0 => egui::ProgressBar::new(0.0)
                .animate(true)
                .text(format!("{} {}", running.meter.done(), t.frames)),
            None => egui::ProgressBar::new(0.0).animate(true),
        };
        ui.add(bar);
        if ui.button(t.cancel).clicked() {
            running.meter.cancel();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    fn outcome_view(&self, ui: &mut egui::Ui) {
        let Some(outcome) = &self.outcome else { return };
        let t = self.t();
        ui.add_space(10.0);
        egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            match outcome {
                Outcome::Done { lines, warning, listing } => {
                    ui.label(RichText::new(format!("✔ {}", t.done)).strong().color(ok_color(ui)));
                    for line in lines {
                        ui.label(line);
                    }
                    if let Some(warning) = warning {
                        ui.label(RichText::new(warning).color(warn_color(ui)));
                    }
                    if !listing.is_empty() {
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                            for entry in listing {
                                ui.label(RichText::new(entry).monospace());
                            }
                        });
                    }
                }
                Outcome::Failed(why) => {
                    ui.label(
                        RichText::new(format!("✖ {}", t.failed)).strong().color(bad_color(ui)),
                    );
                    ui.label(why);
                }
                Outcome::Stopped => {
                    ui.label(RichText::new(t.stopped).color(warn_color(ui)));
                }
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.take_dropped(ui.ctx());
        self.poll();
        egui::Panel::top("header").show(ui, |ui| self.header(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let idle = self.running.is_none();
                ui.add_enabled_ui(idle, |ui| match self.tab {
                    Tab::Encode => self.encode_tab(ui),
                    Tab::Decode => self.decode_tab(ui),
                    Tab::Check => self.check_tab(ui),
                    Tab::Download => self.download_tab(ui),
                });
                self.progress(ui);
                self.outcome_view(ui);
                ui.add_space(12.0);
            });
        });
    }
}

/// Fonts that cover Vietnamese, which the built-in font does not, on each
/// system. The first one found is put in front of the built-in fonts.
const SYSTEM_FONTS: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/Library/Fonts/Arial.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
];

fn use_system_font(ctx: &egui::Context) {
    let windows =
        std::env::var_os("WINDIR").map(|dir| Path::new(&dir).join("Fonts").join("segoeui.ttf"));
    let candidates = windows.into_iter().chain(SYSTEM_FONTS.iter().map(PathBuf::from));
    let Some(bytes) = candidates.into_iter().find_map(|path| std::fs::read(path).ok()) else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("system".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "system".to_owned());
    ctx.set_fonts(fonts);
}

fn healthy(lang: Lang, health: &Health, mut lines: Vec<String>) -> Outcome {
    lines.push(texts::health(lang, health));
    let warning = health.is_worn().then(|| texts::texts(lang).worn.to_owned());
    Outcome::Done { lines, warning, listing: Vec::new() }
}

fn default_download() -> PathBuf {
    let home =
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    let dir = home.map(|h| h.join("Downloads")).filter(|d| d.is_dir()).unwrap_or_default();
    form::free_name(&dir.join("downloaded.mp4"))
}

fn video_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Video", &["mp4", "mkv", "webm", "mov"])
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong());
}

fn drop_zone(
    ui: &mut egui::Ui,
    hint: &str,
    hovering: bool,
    picked: &[PathBuf],
    detail: Option<String>,
) {
    let stroke = if hovering {
        egui::Stroke::new(2.0, ui.visuals().selection.bg_fill)
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };
    egui::Frame::group(ui.style()).stroke(stroke).inner_margin(16.0).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if picked.is_empty() {
            ui.vertical_centered(|ui| ui.label(RichText::new(hint).weak()));
        } else {
            for path in picked {
                ui.label(RichText::new(path.display().to_string()).strong());
            }
            if let Some(detail) = detail {
                ui.label(RichText::new(detail).weak());
            }
        }
    });
    ui.add_space(4.0);
}

fn path_field(
    ui: &mut egui::Ui,
    text: &mut String,
    choose: &str,
    pick: impl FnOnce() -> Option<PathBuf>,
) {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 90.0).max(120.0);
        ui.add(egui::TextEdit::singleline(text).desired_width(width));
        if ui.button(choose).clicked()
            && let Some(path) = pick()
        {
            *text = path.display().to_string();
        }
    });
}

fn secret_field(ui: &mut egui::Ui, text: &mut String, hint: &str) {
    ui.add(egui::TextEdit::singleline(text).password(true).hint_text(hint).desired_width(260.0));
}

fn key_field(
    ui: &mut egui::Ui,
    key: &mut Option<PathBuf>,
    label: &str,
    choose: &str,
    kinds: &[&str],
) {
    ui.horizontal(|ui| {
        let shown = key.as_ref().map_or_else(|| label.to_owned(), |k| k.display().to_string());
        ui.label(RichText::new(shown).weak());
        if ui.button(choose).clicked() {
            let mut dialog = rfd::FileDialog::new();
            if !kinds.is_empty() {
                dialog = dialog.add_filter(label, kinds);
            }
            if let Some(path) = dialog.pick_file() {
                *key = Some(path);
            }
        }
    });
}

/// The main button of a tab, enabled when the form is ready; says what is
/// missing otherwise. True when clicked.
fn start_button(
    ui: &mut egui::Ui,
    lang: Lang,
    label: &str,
    ready: Result<(), form::Missing>,
) -> bool {
    ui.add_space(12.0);
    let button = egui::Button::new(RichText::new(label).strong()).min_size(egui::vec2(200.0, 34.0));
    let clicked = ui.add_enabled(ready.is_ok(), button).clicked();
    if let Err(missing) = ready {
        ui.label(RichText::new(texts::missing(lang, missing)).weak());
    }
    clicked
}

fn sandbox_note(ui: &mut egui::Ui, t: &Texts) {
    if cfg!(windows) {
        ui.add_space(8.0);
        ui.label(RichText::new(t.no_sandbox).weak().small());
    }
}

fn ok_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(110, 200, 120)
    } else {
        Color32::from_rgb(30, 130, 60)
    }
}

fn warn_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(230, 180, 80)
    } else {
        Color32::from_rgb(160, 100, 0)
    }
}

fn bad_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(240, 110, 100)
    } else {
        Color32::from_rgb(180, 40, 30)
    }
}
