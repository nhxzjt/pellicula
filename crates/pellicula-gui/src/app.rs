use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Context, Layout, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    ViewportCommand, WidgetInfo, accesskit::Role, pos2, vec2, widgets::text_edit::TextEditState,
};
use pellicula::film::{Cells, Film};
use pellicula::locale::Lang;

use crate::back::{BackForm, List, Videos, are_videos, missing_parts};
use crate::form::{Missing, find_tool, keys_folder, remaining};
use crate::gate::{Gate, Picture};
use crate::jobs::{Doing, Job, Later, Outcome, Secret, TASKS, Task, Tools, Work};
use crate::keyring::{Kept, KeysForm, kept_in};
use crate::look::{INK, INK_STEP, LARGE, LIGHT, SMALL, TEXT, dress, plain, strong};
use crate::make::MakeForm;
use crate::others::{CheckForm, DownloadForm};
use crate::parts::{self, Ground, Mark, Marked, Verdict};
use crate::places::{Bar, PlacesForm, Way, bars_after};
use crate::strip::{self, HEIGHT, Said, Strip};
use crate::texts::{self, Texts, texts};

const TOP: f32 = 48.0;
const EDGE: f32 = 24.0;
const NARROW: f32 = 900.0;
const BESIDE: f32 = 236.0;
const TICK: Duration = Duration::from_millis(67);
const UNSEEN_TICK: Duration = Duration::from_secs(1);
const SHOWN_NAMES: f32 = 190.0;

pub(crate) struct Done {
    pub(crate) task: Task,
    pub(crate) outcome: Outcome,
    pub(crate) cells: Option<Arc<Cells>>,
    pub(crate) film: Film,
}

#[allow(clippy::struct_excessive_bools)]
pub(crate) struct App {
    pub(crate) lang: Lang,
    pub(crate) task: Task,
    pub(crate) tools: Tools,
    pub(crate) keys_folder: Option<PathBuf>,
    pub(crate) kept: Vec<Kept>,
    pub(crate) make: MakeForm,
    pub(crate) back: BackForm,
    pub(crate) check: CheckForm,
    pub(crate) places: PlacesForm,
    pub(crate) download: DownloadForm,
    pub(crate) keys: KeysForm,
    pub(crate) videos: Videos,
    pub(crate) opened_with: Option<Secret>,
    pub(crate) job: Option<Job>,
    pub(crate) done: Option<Done>,
    pub(crate) is_still: bool,
    pub(crate) is_asking: bool,
    is_leaving: bool,
    pub(crate) has_too_many: bool,
    bars: Vec<Bar>,
    held: Option<Arc<Cells>>,
    gate: Gate,
    strip: Strip,
    foot: f32,
    focus_next: bool,
    finder: fn() -> Tools,
}

pub(crate) fn seconds(whole: u64) -> f64 {
    Duration::from_secs(whole).as_secs_f64()
}

pub(crate) fn find_tools() -> Tools {
    let own = env::current_exe().ok();
    let beside = own.as_deref().and_then(Path::parent);
    let path = env::var_os("PATH");
    let find = |name| find_tool(name, beside, path.as_deref());
    Tools { ffmpeg: find("ffmpeg"), yt_dlp: find("yt-dlp") }
}

pub(crate) fn open(folder: &Path) {
    let program = if cfg!(windows) {
        let root = env::var_os("SystemRoot").map_or_else(|| "C:\\Windows".into(), PathBuf::from);
        root.join("explorer.exe")
    } else if cfg!(target_os = "macos") {
        "/usr/bin/open".into()
    } else {
        "xdg-open".into()
    };
    if folder.is_absolute() && folder.is_dir() {
        let _ = Command::new(program).arg(folder).spawn();
    }
}

fn install_command() -> &'static str {
    if cfg!(windows) {
        "irm https://github.com/nhxzjt/pellicula/releases/latest/download/install.ps1 | iex"
    } else {
        "curl -fsSL https://github.com/nhxzjt/pellicula/releases/latest/download/install.sh | sh"
    }
}

impl App {
    pub(crate) fn new(ctx: &Context) -> Self {
        Self::with(ctx, find_tools, keys_folder(), Lang::detect())
    }

    pub(crate) fn with(
        ctx: &Context,
        finder: fn() -> Tools,
        keys_folder: Option<PathBuf>,
        lang: Lang,
    ) -> Self {
        dress(ctx);
        let kept = keys_folder.as_deref().map(kept_in).unwrap_or_default();
        Self {
            lang,
            task: Task::Make,
            tools: finder(),
            keys_folder,
            kept,
            make: MakeForm::default(),
            back: BackForm::default(),
            check: CheckForm::default(),
            places: PlacesForm::default(),
            download: DownloadForm::default(),
            keys: KeysForm::default(),
            videos: Videos::default(),
            opened_with: None,
            job: None,
            done: None,
            is_still: false,
            is_asking: false,
            is_leaving: false,
            has_too_many: false,
            bars: Vec::new(),
            held: None,
            gate: Gate::default(),
            strip: Strip::default(),
            foot: 90.0,
            focus_next: false,
            finder,
        }
    }

    pub(crate) fn texts(&self) -> &'static Texts {
        texts(self.lang)
    }

    pub(crate) fn start(&mut self, ctx: &Context, work: Work, expected: f64) {
        ctx.data_mut(egui::util::IdTypeMap::remove_by_type::<TextEditState>);
        self.focus_next = !ctx.input(|i| i.pointer.any_released());
        self.done = None;
        self.held = None;
        self.strip = Strip::default();
        self.keys.made = None;
        self.job = Some(Job::start(ctx, &self.tools, work, expected));
    }

    pub(crate) fn start_button(
        &mut self,
        ui: &mut Ui,
        text: &str,
        ready: Result<(), Missing>,
    ) -> bool {
        if let Err(missing) = ready {
            parts::note(ui, texts::missing(self.lang, missing));
        }
        let button = |ui: &mut Ui| parts::main_button(ui, text, self.is_still);
        ui.add_enabled_ui(ready.is_ok(), button).inner.clicked()
    }

    fn turn_to(&mut self, task: Task) {
        self.task = task;
        self.strip = Strip::default();
        self.has_too_many = false;
        self.kept = self.keys_folder.as_deref().map(kept_in).unwrap_or_default();
    }

    fn follow(&mut self, ctx: &Context) {
        if let Some(known) = self.make.looking.as_ref().and_then(Later::take) {
            self.make.known = Some(known);
            self.make.looking = None;
        }
        if let Some(peek) = self.videos.looking.as_ref().and_then(Later::take) {
            self.videos.peek = Some(peek);
            self.videos.looking = None;
        }
        self.places.follow();
        let Some(job) = &mut self.job else { return };
        let Some(outcome) = job.poll() else {
            let is_unseen = ctx.input(|i| i.viewport().minimized == Some(true));
            ctx.request_repaint_after(if is_unseen { UNSEEN_TICK } else { TICK });
            return;
        };
        if let Some(job) = self.job.take() {
            self.finish(ctx, job, outcome);
        }
    }

    pub(crate) fn finish(&mut self, ctx: &Context, job: Job, outcome: Outcome) {
        self.is_asking = false;
        if self.is_leaving {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        match outcome {
            Outcome::Listed(listed) => {
                if let Some(secret) = self.opened_with.take() {
                    self.back.list = Some(List::new(listed, secret));
                }
                if let Some(peek) = &mut self.videos.peek {
                    peek.film = job.film;
                    peek.cells = job.cells.or(peek.cells.take());
                }
            }
            Outcome::KeyMade { path } => {
                self.kept = self.keys_folder.as_deref().map(kept_in).unwrap_or_default();
                self.show_new_key(&path);
            }
            Outcome::Made(made) => {
                self.choose_videos(ctx, made.videos.clone());
                self.show(job, Outcome::Made(made));
            }
            Outcome::Checked { health, report, video: Some(video) } => {
                self.choose_videos(ctx, vec![video.clone()]);
                self.show(job, Outcome::Checked { health, report, video: Some(video) });
            }
            outcome => self.show(job, outcome),
        }
    }

    fn show(&mut self, job: Job, outcome: Outcome) {
        self.done = Some(Done { task: job.task, outcome, cells: job.cells, film: job.film });
    }

    fn take_dropped(&mut self, ctx: &Context) {
        let paths: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|file| file.path().to_owned()).collect());
        if paths.is_empty() || self.job.is_some() {
            return;
        }
        self.done = None;
        self.has_too_many = false;
        match self.task {
            Task::Make if paths.len() > 1 => self.has_too_many = true,
            Task::Make => {
                if let Some(path) = paths.into_iter().next() {
                    self.choose_input(ctx, path);
                }
            }
            Task::Back | Task::Check => self.choose_videos(ctx, paths),
            Task::Places => self.drop_on_places(ctx, paths),
            Task::Download | Task::Keys => {
                if are_videos(&paths) {
                    self.turn_to(Task::Back);
                    self.choose_videos(ctx, paths);
                }
            }
        }
    }

    fn heed_close(&mut self, ctx: &Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.job.is_none() {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if self.is_asking {
            self.leave();
        }
        self.is_asking = true;
    }

    fn leave(&mut self) {
        self.is_leaving = true;
        if let Some(job) = &mut self.job {
            job.stop();
        }
    }

    fn lacks(&self) -> Option<bool> {
        match self.task {
            Task::Keys | Task::Places => None,
            _ if self.tools.ffmpeg.is_none() => Some(true),
            Task::Download if self.tools.yt_dlp.is_none() => Some(false),
            _ => None,
        }
    }

    pub(crate) fn think(&mut self, ctx: &Context) {
        self.follow(ctx);
        self.heed_close(ctx);
    }

    pub(crate) fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.take_dropped(&ctx);
        let all = ctx.content_rect();
        ui.set_clip_rect(all);
        let is_narrow = all.width() < NARROW;
        ui.painter().rect_filled(all, 0.0, LIGHT);
        let bottom = HEIGHT + 60.0;
        let top = all.with_max_y(all.top() + TOP);
        let band = all.with_min_y(all.bottom() - bottom);
        let middle = Rect::from_min_max(top.left_bottom(), band.right_top());
        let (dark, light) = divide(middle, is_narrow);
        within(ui, "top", top.shrink2(vec2(EDGE - 4.0, 0.0)), |ui| self.top(ui, is_narrow));
        within(ui, "dark", dark, |ui| self.dark(ui, dark, is_narrow));
        within(ui, "light", light, |ui| self.light(ui, light, is_narrow));
        ui.painter().rect_filled(band, 0.0, INK);
        within(ui, "band", band.shrink2(vec2(EDGE, 10.0)), |ui| self.band(ui));
    }

    fn top(&mut self, ui: &mut Ui, is_narrow: bool) {
        let t = self.texts();
        let is_free = self.job.is_none();
        let mut to = None;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if !is_narrow {
                let font = strong(TEXT);
                let galley = ui.painter().layout_no_wrap("Pellicula".to_owned(), font, INK);
                let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                ui.painter().galley(rect.min, galley, INK);
                ui.add_space(20.0);
            }
            ui.add_enabled_ui(is_free, |ui| {
                for task in TASKS {
                    let text = match task {
                        Task::Make => t.task_make,
                        Task::Back => t.task_back,
                        Task::Check => t.task_check,
                        Task::Places => t.task_places,
                        Task::Download => t.task_download,
                        Task::Keys => t.task_keys,
                    };
                    if parts::word(ui, text, self.task == task).clicked() {
                        to = Some(task);
                    }
                }
            });
        });
        if let Some(task) = to {
            self.turn_to(task);
        }
    }

    fn shown_done(&self) -> Option<&Done> {
        self.done.as_ref().filter(|done| done.task == self.task)
    }

    fn picture(&mut self) -> (Picture<'_>, Vec<String>, Option<&'static str>) {
        let (t, lang) = (self.texts(), self.lang);
        if self.is_still && self.held.is_none() {
            self.held = self.job.as_ref().and_then(|job| job.cells.clone());
        } else if !self.is_still {
            self.held = None;
        }
        if self.task == Task::Places {
            return self.bars();
        }
        if let Some(job) = &self.job {
            let is_writing = job.doing() == Doing::Making;
            if let Some(cells) = self.held.as_ref().or(job.cells.as_ref()) {
                let seen = texts::seen_frame(lang, cells.number, is_writing);
                return (Picture::Frame(cells), vec![seen], None);
            }
            if let (Task::Make, Some((_, bytes))) = (job.task, &self.make.known) {
                let seen = texts::seen_bits(lang, &bytes.name);
                return (Picture::Bytes(bytes), vec![seen], None);
            }
            return (Picture::Snail, Vec::new(), None);
        }
        if let Some(done) = self.done.as_ref().filter(|done| done.task == self.task)
            && let Some(cells) = &done.cells
        {
            let seen = texts::seen_last(lang, cells.number);
            return (Picture::Frame(cells), vec![seen], None);
        }
        match self.task {
            Task::Make => match &self.make.known {
                Some((_, bytes)) if !bytes.start.is_empty() => {
                    let seen = texts::seen_bits(lang, &bytes.name);
                    (Picture::Bytes(bytes), vec![seen], None)
                }
                _ => (Picture::Snail, vec![t.tagline.to_owned()], Some(t.drop_input)),
            },
            Task::Back | Task::Check => {
                match self.videos.peek.as_ref().and_then(|p| p.cells.as_ref()) {
                    Some(cells) => {
                        let seen = if self.task == Task::Back && self.back.list.is_some() {
                            texts::seen_last(lang, cells.number)
                        } else {
                            t.first_frame.to_owned()
                        };
                        (Picture::Frame(cells), vec![seen], None)
                    }
                    None => (Picture::Snail, Vec::new(), Some(t.drop_videos)),
                }
            }
            Task::Places | Task::Download => (Picture::Snail, Vec::new(), Some(t.drop_nothing)),
            Task::Keys => match &self.keys.code {
                Some(code) => (Picture::Code(code), vec![texts::seen_code(lang, &code.name)], None),
                None => (Picture::Snail, vec![t.drop_keys.to_owned()], None),
            },
        }
    }

    fn bars(&mut self) -> (Picture<'_>, Vec<String>, Option<&'static str>) {
        let t = self.texts();
        let drop = if self.places.way == Way::Put { t.drop_places } else { t.drop_shares };
        let progress = self.job.as_ref().map(|job| {
            let done = job.meter().and_then(|meter| meter.per_mille()).unwrap_or(0);
            f32::from(done) / 1000.0
        });
        let after = self.shown_done().and_then(|done| bars_after(&done.outcome));
        let is_over = after.is_some();
        self.bars = after.unwrap_or_else(|| self.places.bars(progress));
        if self.bars.is_empty() {
            return (Picture::Snail, vec![t.places_note.to_owned()], Some(drop));
        }
        let large = (progress.is_none() && !is_over).then_some(drop);
        (Picture::Bars(&self.bars), vec![t.bars.to_owned()], large)
    }

    fn dark(&mut self, ui: &mut Ui, area: Rect, is_narrow: bool) {
        let t = self.texts();
        ui.painter().rect_filled(area, 0.0, INK_STEP);
        let has_code = self.task == Task::Keys && self.keys.code.is_some() && self.job.is_none();
        let frame = if is_narrow {
            Rect::from_min_size(area.min, vec2(area.height() * 16.0 / 9.0, area.height()))
        } else if has_code {
            area
        } else {
            let width = area.width().min((area.height() - 112.0) * 16.0 / 9.0);
            Rect::from_min_size(area.min, vec2(width, width * 9.0 / 16.0))
        };
        let mut gate = std::mem::take(&mut self.gate);
        let is_still = self.is_still;
        let has_too_many = self.has_too_many;
        let (picture, small, large) = self.picture();
        let mut said: Vec<&str> = large.into_iter().collect();
        said.extend(small.iter().map(String::as_str));
        let value = if said.is_empty() { t.snail.to_owned() } else { said.join(". ") };
        gate.show(ui, frame, picture, is_still, (t.frame, &value));
        self.gate = gate;
        if ui.input(|i| !i.raw.hovered_files.is_empty()) && self.job.is_none() {
            let stroke = Stroke::new(4.0, LIGHT);
            ui.painter().rect_stroke(frame, 0.0, stroke, StrokeKind::Inside);
        }
        let words = if is_narrow {
            area.with_min_x(frame.right())
        } else if has_code {
            return;
        } else {
            area.with_min_y(frame.bottom())
        };
        within(ui, "words", words.shrink2(vec2(EDGE, 20.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if let Some(large) = large {
                parts::say(ui, large, strong(LARGE), Ground::Dark, Role::Label);
            }
            if has_too_many {
                parts::say(ui, t.one_only, plain(TEXT), Ground::Dark, Role::Label);
            }
            for text in &small {
                parts::say(ui, text, plain(TEXT), Ground::Dark, Role::Label);
            }
        });
    }

    fn light(&mut self, ui: &mut Ui, area: Rect, is_narrow: bool) {
        let area = area.shrink2(vec2(EDGE, 0.0));
        let foot = self.foot.min(area.height() * if is_narrow { 1.0 } else { 0.6 });
        let beside = area.right() - BESIDE;
        let body = if is_narrow {
            area.with_max_x(beside - EDGE).with_max_y(area.bottom() - 8.0)
        } else {
            area.with_max_y(area.bottom() - foot)
        };
        let body = body.with_min_y(area.top() + 16.0);
        let salt = (self.task, self.job.is_some(), self.shown_done().is_some(), self.is_asking);
        within(ui, "body", body, |ui| {
            ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(560.0));
                ui.add_space(4.0);
                self.body(ui);
                ui.add_space(8.0);
            });
        });
        let place = area.with_min_y(area.bottom() - foot + 12.0);
        let place = if is_narrow { place.with_min_x(beside) } else { place };
        let used = within(ui, "foot", place, |ui| {
            ui.set_max_width(ui.available_width().min(560.0));
            self.foot(ui);
            ui.min_rect().height()
        });
        let wanted = used + 12.0 + 18.0;
        if (wanted - self.foot).abs() > 0.5 {
            self.foot = wanted;
            ui.ctx().request_discard("the foot changed its height");
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        let t = self.texts();
        if self.is_asking {
            parts::verdict(ui, t.ask_close, Verdict::Neither);
            parts::line(ui, t.ask_close_note);
        } else if self.job.is_some() {
            self.running(ui);
        } else if self.shown_done().is_some() {
            self.done_body(ui);
        } else if let Some(is_ffmpeg) = self.lacks() {
            let (name, note) = if is_ffmpeg {
                (t.no_ffmpeg, t.no_ffmpeg_note)
            } else {
                (t.no_yt_dlp, t.no_yt_dlp_note)
            };
            parts::verdict(ui, name, Verdict::Cut);
            parts::line(ui, note);
            parts::command(ui, install_command());
        } else {
            match self.task {
                Task::Make => self.make_body(ui),
                Task::Back => self.back_body(ui),
                Task::Check => self.check_body(ui),
                Task::Places => self.places_body(ui),
                Task::Download => self.download_body(ui),
                Task::Keys => self.keys_body(ui),
            }
        }
    }

    fn foot(&mut self, ui: &mut Ui) {
        let t = self.texts();
        let is_still = self.is_still;
        if self.is_asking {
            if self.first(ui, |ui| parts::main_button(ui, t.keep_working, is_still)) {
                self.is_asking = false;
            }
            if parts::button(ui, t.stop_and_close).clicked() {
                self.leave();
            }
        } else if let Some(job) = &self.job {
            let is_free = !job.is_stopping;
            let stop =
                |ui: &mut Ui| ui.add_enabled_ui(is_free, |ui| parts::button(ui, t.stop)).inner;
            if self.first(ui, stop)
                && let Some(job) = &mut self.job
            {
                job.stop();
            }
        } else if self.shown_done().is_some() {
            self.done_foot(ui);
        } else if self.lacks().is_some() {
            if parts::main_button(ui, t.copy_command, is_still).clicked() {
                ui.ctx().copy_text(install_command().to_owned());
            }
            if parts::button(ui, t.look_again).clicked() {
                self.tools = (self.finder)();
            }
        } else {
            match self.task {
                Task::Make => self.make_foot(ui),
                Task::Back => self.back_foot(ui),
                Task::Check => self.check_foot(ui),
                Task::Places => self.places_foot(ui),
                Task::Download => self.download_foot(ui),
                Task::Keys => self.keys_foot(ui),
            }
        }
    }

    pub(crate) fn first(
        &mut self,
        ui: &mut Ui,
        show: impl FnOnce(&mut Ui) -> egui::Response,
    ) -> bool {
        let response = show(ui);
        if self.focus_next && response.enabled() {
            response.request_focus();
            self.focus_next = false;
        }
        response.clicked()
    }

    fn running(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        let Some(job) = &self.job else { return };
        let doing = match job.doing() {
            _ if job.is_stopping => t.stopping,
            Doing::Making => t.making,
            Doing::Listing => t.listing,
            Doing::Taking => t.taking,
            Doing::Checking => t.checking,
            Doing::Fetching => t.fetching,
            Doing::Keying => t.making_key,
            Doing::Cutting => t.cutting,
            Doing::Reading => t.reading_places,
            Doing::Mending => t.mending,
        };
        parts::verdict(ui, doing, Verdict::Neither);
        let Some(meter) = job.meter() else { return };
        let done = meter.per_mille();
        let percent = done.map(|p| format!("{} %", p / 10));
        let elapsed = job.started.elapsed().as_secs();
        let left = done
            .filter(|_| job.meters.len() == 1)
            .and_then(|p| remaining(elapsed, p))
            .map(|seconds| texts::left(lang, seconds));
        let text = percent.clone().unwrap_or_else(|| "\u{2026}".to_owned());
        let galley = ui.painter().layout_no_wrap(text, plain(LARGE), INK);
        let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, t.progress));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_value(percent.unwrap_or_else(|| doing.to_owned()));
            if let Some(done) = done {
                node.set_numeric_value(f64::from(done) / 10.0);
                node.set_min_numeric_value(0.0);
                node.set_max_numeric_value(100.0);
            }
        });
        ui.painter().galley(rect.min, galley, INK);
        if let Some(left) = left {
            parts::line(ui, &left);
        }
        if job.doing() == Doing::Making && job.film.seconds() > 0.0 {
            parts::line(ui, &texts::film_written(lang, job.film.seconds()));
        }
    }

    fn done_body(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        let Some(done) = self.shown_done() else { return };
        match &done.outcome {
            Outcome::Made(made) => {
                parts::verdict(ui, t.made, Verdict::Whole);
                parts::line(ui, &texts::encoded(lang, made));
                file_names(ui, "made", &made.videos);
                if !made.skipped.is_empty() {
                    parts::line(ui, &texts::skipped(lang, made.skipped.len()));
                    file_names(ui, "skipped", &made.skipped);
                }
                parts::line(ui, t.made_next);
            }
            Outcome::Taken { found, to } => {
                let is_whole = found.damaged.is_empty() && !found.names_lost;
                let mark = if is_whole { Verdict::Whole } else { Verdict::Cut };
                parts::verdict(ui, &texts::recovered(lang, found), mark);
                if !found.damaged.is_empty() {
                    parts::line(ui, &texts::could_not_save(lang, found.damaged.len()));
                    let lines: Vec<_> = found
                        .damaged
                        .iter()
                        .map(|f| (f.path.clone(), texts::damaged_file(lang, f)))
                        .collect();
                    parts::names(ui, "damaged", &lines, SHOWN_NAMES);
                }
                if found.names_lost {
                    parts::line(ui, t.names_lost);
                }
                let missing = missing_parts(&done.film);
                if !missing.is_empty() {
                    parts::line(ui, &texts::part_missing(lang, &missing));
                }
                parts::line(ui, &texts::saved_in(lang, found.bytes, to));
            }
            Outcome::Checked { health, report, video } => {
                let lost = report.as_ref().map_or(0, |r| r.beyond_repair);
                if lost == 0 {
                    parts::verdict(ui, t.healthy, Verdict::Whole);
                    parts::line(ui, &texts::health(lang, health));
                    if health.is_worn() {
                        parts::line(ui, t.worn);
                    }
                } else {
                    parts::verdict(ui, t.not_healthy, Verdict::Cut);
                    parts::line(ui, &texts::beyond_repair(lang, lost));
                }
                let missing = missing_parts(&done.film);
                if !missing.is_empty() {
                    parts::line(ui, &texts::part_missing(lang, &missing));
                }
                if let Some(report) = report.as_ref().filter(|r| r.beyond_repair > 0) {
                    if !report.files.is_empty() {
                        parts::line(ui, &texts::lie_in_loss(lang, report.files.len()));
                        let lines: Vec<_> =
                            report.files.iter().map(|f| (f.clone(), String::new())).collect();
                        parts::names(ui, "lost", &lines, SHOWN_NAMES);
                    } else if report.names_unread.is_some() {
                        parts::line(ui, t.files_unknown);
                    } else if self.check.did_unlock {
                        parts::line(ui, t.no_file_hit);
                    } else {
                        parts::line(ui, t.name_them);
                    }
                }
                if let Some(video) = video {
                    parts::line(ui, &video.display().to_string());
                }
            }
            Outcome::Scattered(made) => self.scattered_body(ui, made),
            Outcome::Gathered { got, to } => self.gathered_body(ui, got, to),
            Outcome::Cared(checked) => self.cared_body(ui, checked),
            Outcome::Mended(mended) => self.mended_body(ui, mended),
            Outcome::Stopped => {
                parts::verdict(ui, t.stopped, Verdict::Neither);
                parts::line(ui, t.stopped_note);
            }
            Outcome::Failed { reason, text, with_key, left } => {
                let title = if left.is_some() { t.partly } else { t.failed };
                parts::verdict(ui, title, Verdict::Cut);
                parts::line(ui, texts::why(lang, *reason, *with_key).unwrap_or(text));
                if let Some(left) = left {
                    parts::line(ui, &left.display().to_string());
                }
            }
            Outcome::Listed(_) | Outcome::KeyMade { .. } => {}
        }
    }

    fn done_foot(&mut self, ui: &mut Ui) {
        let t = self.texts();
        let is_still = self.is_still;
        let place = self.shown_done().and_then(|done| match &done.outcome {
            Outcome::Made(made) => made.videos.first().and_then(|v| v.parent()).map(Path::to_owned),
            Outcome::Taken { to, .. } | Outcome::Gathered { to, .. } => Some(to.clone()),
            Outcome::Checked { video, .. } => {
                video.as_deref().and_then(Path::parent).map(Path::to_owned)
            }
            Outcome::Failed { left, .. } => left.clone(),
            _ => None,
        });
        let is_retry = matches!(
            self.shown_done().map(|d| &d.outcome),
            Some(Outcome::Stopped | Outcome::Failed { .. })
        );
        let again = if is_retry { t.back } else { t.another };
        let is_over = if self.mend_button(ui) {
            parts::button(ui, again).clicked()
        } else if let Some(place) = place {
            if self.first(ui, |ui| parts::main_button(ui, t.open_folder, is_still)) {
                open(&place);
            }
            parts::button(ui, again).clicked()
        } else {
            self.first(ui, |ui| parts::main_button(ui, again, is_still))
        };
        if is_over {
            self.done = None;
            if !is_retry {
                self.clear();
            }
        }
    }

    fn clear(&mut self) {
        match self.task {
            Task::Make => {
                self.make.input = None;
                self.make.known = None;
                self.make.output.clear();
            }
            Task::Back | Task::Check => {
                self.back.list = None;
                self.back.to.clear();
                self.videos = Videos::default();
            }
            Task::Download => {
                self.download.address.clear();
                self.download.to.clear();
            }
            Task::Places => {
                self.places.input = None;
                self.places.known = None;
                self.places.to.clear();
            }
            Task::Keys => {}
        }
    }

    fn film(&self) -> (Option<&Film>, f64, bool) {
        if let Some(job) = &self.job {
            return (Some(&job.film), job.expected, job.doing() == Doing::Making);
        }
        if let Some(done) = self.shown_done() {
            return (Some(&done.film), 0.0, false);
        }
        let film = self.videos.peek.as_ref().map(|p| &p.film);
        (film.filter(|_| matches!(self.task, Task::Back | Task::Check)), 0.0, false)
    }

    fn band(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        let area = ui.max_rect();
        let line = area.with_max_y(area.top() + 26.0);
        let below = area.with_min_y(area.bottom() - HEIGHT);
        let mut strip = std::mem::take(&mut self.strip);
        let empty = Film::default();
        let (film, expected, is_writing) = self.film();
        let film = film.unwrap_or(&empty);
        let hurt = |of: fn(&pellicula::film::Damage) -> u64| {
            film.reels.iter().any(|r| r.damage.iter().any(|d| of(d) > 0))
        };
        let (rebuilt, lost) = (hurt(|d| d.rebuilt), hurt(|d| d.lost));
        let reels = film.reels.iter().filter(|r| !r.is_missing()).count();
        let summary = match film.seconds() {
            _ if self.task == Task::Places => t.bars_line.to_owned(),
            length if length <= 0.0 => t.film_empty.to_owned(),
            length if is_writing => texts::film_written(lang, length),
            length => texts::film_length(lang, length, reels),
        };
        let describe = |small: &strip::Small, state: &texts::Stretch| {
            let (from, to) = small.places();
            let number = film.reels.get(small.reel).and_then(|r| r.number);
            let part = number.filter(|_| film.reels.len() > 1);
            let names: Vec<&str> = film.files_between(from, to).map(|f| f.path.as_str()).collect();
            texts::stretch(lang, part, from, to, state, &names)
        };
        let said = Said { name: t.film, help: t.film_keys, empty: &summary };
        let text = within(ui, "strip", below, |ui| strip.show(ui, film, expected, &said, describe));
        let mut has_other_language = false;
        let mut is_still = self.is_still;
        within(ui, "line", line, |ui| {
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                has_other_language =
                    parts::small_word(ui, "language", t.other_language, Ground::Dark).clicked();
                let still = Marked {
                    mark: Mark::Tick,
                    state: Some(is_still),
                    text: t.less_motion,
                    ground: Ground::Dark,
                    font: plain(SMALL),
                };
                if parts::marked(ui, still).clicked() {
                    is_still = !is_still;
                }
                ui.with_layout(Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(text) = &text {
                        parts::small_line(ui, text);
                        return;
                    }
                    if !rebuilt && !lost {
                        parts::small_line(ui, &summary);
                    }
                    if rebuilt {
                        strip::legend(ui, false);
                        parts::small_line(ui, t.mark_rebuilt);
                    }
                    if lost {
                        strip::legend(ui, true);
                        parts::small_line(ui, t.mark_lost);
                    }
                });
            });
        });
        self.strip = strip;
        self.is_still = is_still;
        if has_other_language {
            self.lang = if self.lang == Lang::En { Lang::Vi } else { Lang::En };
        }
    }
}

fn file_names(ui: &mut Ui, id: &str, paths: &[PathBuf]) {
    let name = |path: &PathBuf| {
        let name = path.file_name().unwrap_or(path.as_os_str());
        (name.to_string_lossy().into_owned(), String::new())
    };
    let lines: Vec<_> = paths.iter().map(name).collect();
    parts::names(ui, id, &lines, SHOWN_NAMES / 2.0);
}

fn divide(middle: Rect, is_narrow: bool) -> (Rect, Rect) {
    if is_narrow {
        let height = (middle.height() * 0.36).clamp(120.0, 260.0);
        let line = middle.top() + height;
        (middle.with_max_y(line), middle.with_min_y(line))
    } else {
        let task = (middle.width() * 0.377).clamp(380.0, 560.0);
        let line = (middle.right() - task).round();
        (middle.with_max_x(line), middle.with_min_x(line))
    }
}

fn within<R>(ui: &mut Ui, name: &str, rect: Rect, show: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = Rect::from_min_max(rect.min, pos2(rect.right().max(rect.left()), rect.bottom()));
    let builder =
        UiBuilder::new().id_salt(name).max_rect(rect).layout(Layout::top_down(egui::Align::Min));
    let mut inner = ui.new_child(builder);
    inner.set_clip_rect(rect.expand(4.0).intersect(ui.clip_rect()));
    show(&mut inner)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.think(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}
