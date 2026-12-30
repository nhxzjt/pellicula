use std::path::{Path, PathBuf};

use eframe::egui::{DragValue, Ui};
use pellicula::forecast::{Contents, weigh};
use pellicula::places::{
    Checked, EXTENSION, Gathered, Looked, MAX_SHARES, Mended, ScatterJob, Scattered, ShareState,
    look, on_one_drive,
};

use crate::app::App;
use crate::back::new_folder;
use crate::form::{Missing, free_name, lock_ready, new_place};
use crate::jobs::{Later, Outcome, Work};
use crate::keyring::{LockForm, Use};
use crate::look::INK;
use crate::parts::{self, Verdict};
use crate::texts;

const SHOWN_NAMES: f32 = 190.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Way {
    Put,
    Back,
    Care,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Bar {
    Waiting,
    Filling(f32),
    Whole,
    Hurt,
    Gone,
}

pub(crate) struct PlacesForm {
    pub(crate) way: Way,
    pub(crate) places: Vec<PathBuf>,
    pub(crate) input: Option<PathBuf>,
    pub(crate) known: Option<Contents>,
    pub(crate) weighing: Option<Later<Contents>>,
    pub(crate) need: usize,
    pub(crate) has_chosen_need: bool,
    pub(crate) has_no_password: bool,
    pub(crate) lock: LockForm,
    pub(crate) to: String,
    pub(crate) looked: Option<Looked>,
    pub(crate) looking: Option<Later<Option<Looked>>>,
    pub(crate) which: Option<String>,
}

impl Default for PlacesForm {
    fn default() -> Self {
        Self {
            way: Way::Put,
            places: Vec::new(),
            input: None,
            known: None,
            weighing: None,
            need: 2,
            has_chosen_need: false,
            has_no_password: false,
            lock: LockForm::default(),
            to: String::new(),
            looked: None,
            looking: None,
            which: None,
        }
    }
}

impl PlacesForm {
    pub(crate) fn follow(&mut self) {
        if let Some(known) = self.weighing.as_ref().and_then(Later::take) {
            self.known = Some(known);
            self.weighing = None;
        }
        if let Some(looked) = self.looking.as_ref().and_then(Later::take) {
            self.looking = None;
            self.which = looked.as_ref().and_then(|looked| {
                let names = &looked.archives;
                let kept = self.which.take().filter(|name| names.contains_key(name));
                kept.or_else(|| names.keys().next().cloned())
            });
            self.looked = looked;
        }
    }

    fn archive(&self) -> Option<&Vec<pellicula::places::Found>> {
        self.looked.as_ref()?.archives.get(self.which.as_ref()?)
    }

    fn needs_no_password(&self) -> bool {
        self.archive().and_then(|found| found.first()).is_some_and(|f| f.head.key_in_shares())
    }

    pub(crate) fn bars(&self, progress: Option<f32>) -> Vec<Bar> {
        if self.way == Way::Put {
            let bar = progress.map_or(Bar::Waiting, Bar::Filling);
            return vec![bar; self.places.len()];
        }
        let Some(found) = self.archive() else { return vec![Bar::Waiting; self.places.len()] };
        let total = found.first().map_or(0, |f| f.head.total);
        (0..total)
            .map(|share| {
                if found.iter().any(|f| f.head.share == share) {
                    progress.map_or(Bar::Waiting, Bar::Filling)
                } else {
                    Bar::Gone
                }
            })
            .collect()
    }

    fn put_ready(&self) -> Result<(), Missing> {
        if !self.input.as_deref().is_some_and(Path::exists) {
            return Err(Missing::Input);
        }
        if self.places.len() < 2 {
            return Err(Missing::TwoPlaces);
        }
        if self.has_no_password {
            return Ok(());
        }
        let passwords = (self.lock.password.as_str(), self.lock.again.as_str());
        lock_ready(self.lock.lock, passwords, self.lock.key.as_deref(), true)
    }

    fn found_ready(&self) -> Result<(), Missing> {
        if self.places.is_empty() {
            return Err(Missing::Places);
        }
        self.archive().map(|_| ()).ok_or(Missing::Shares)
    }

    fn back_ready(&self) -> Result<(), Missing> {
        self.found_ready()?;
        new_place(&self.to)?;
        if self.needs_no_password() {
            return Ok(());
        }
        let password = self.lock.password.as_str();
        lock_ready(self.lock.lock, (password, password), self.lock.key.as_deref(), false)?;
        self.lock.is_open_ready()
    }
}

fn usual_need(total: usize) -> usize {
    if total == 2 { 1 } else { total / 2 + 1 }
}

pub(crate) fn bars_of(checked: &Checked) -> Vec<Bar> {
    (0..checked.head.total)
        .map(|share| {
            let mut here = checked.shares.iter().filter(|s| s.share == share);
            if here.clone().any(ShareState::is_whole) {
                Bar::Whole
            } else if here.any(|s| s.path.is_some()) {
                Bar::Hurt
            } else {
                Bar::Gone
            }
        })
        .collect()
}

pub(crate) fn bars_after(outcome: &Outcome) -> Option<Vec<Bar>> {
    match outcome {
        Outcome::Scattered(made) => Some(vec![Bar::Whole; made.paths.len()]),
        Outcome::Cared(checked) => Some(bars_of(checked)),
        Outcome::Mended(mended) => {
            let mut bars = bars_of(&mended.checked);
            for (share, _) in &mended.written {
                if let Some(bar) = bars.get_mut(*share) {
                    *bar = Bar::Whole;
                }
            }
            Some(bars)
        }
        _ => None,
    }
}

impl App {
    pub(crate) fn add_places(&mut self, ctx: &eframe::egui::Context, paths: Vec<PathBuf>) {
        for path in paths {
            let is_share = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
            let fits = path.is_dir() || (is_share && self.places.way != Way::Put);
            if fits && !self.places.places.contains(&path) && self.places.places.len() < MAX_SHARES
            {
                self.places.places.push(path);
            }
        }
        self.look_at_places(ctx);
    }

    fn look_at_places(&mut self, ctx: &eframe::egui::Context) {
        let places = self.places.places.clone();
        self.places.looked = None;
        self.places.looking = Some(Later::start(ctx, move |_| look(&places).ok()));
    }

    pub(crate) fn choose_kept(&mut self, ctx: &eframe::egui::Context, path: PathBuf) {
        let input = path.clone();
        self.places.known = None;
        self.places.weighing = Some(Later::start(ctx, move |_| weigh(&input)));
        self.places.input = Some(path);
    }

    pub(crate) fn drop_on_places(&mut self, ctx: &eframe::egui::Context, paths: Vec<PathBuf>) {
        let mut paths = paths;
        if self.places.way == Way::Put && self.places.input.is_none() && !paths.is_empty() {
            let first = paths.remove(0);
            self.choose_kept(ctx, first);
        }
        self.add_places(ctx, paths);
    }

    fn places_part(&mut self, ui: &mut Ui) {
        let t = self.texts();
        parts::title(ui, if self.places.way == Way::Put { t.places_put } else { t.places_look });
        let mut out = None;
        for (at, place) in self.places.places.iter().enumerate() {
            ui.push_id(at, |ui| {
                ui.horizontal(|ui| {
                    if parts::button(ui, t.take_away).clicked() {
                        out = Some(at);
                    }
                    parts::line_cut(ui, &place.display().to_string());
                });
            });
        }
        if let Some(at) = out {
            self.places.places.remove(at);
            self.look_at_places(ui.ctx());
        }
        if parts::button(ui, t.add_place).clicked()
            && let Some(folders) = rfd::FileDialog::new().pick_folders()
        {
            self.add_places(ui.ctx(), folders);
        }
    }

    pub(crate) fn places_body(&mut self, ui: &mut Ui) {
        let t = self.texts();
        let ways = [(Way::Put, t.way_put), (Way::Back, t.way_back), (Way::Care, t.way_care)];
        parts::choice(ui, &mut self.places.way, &ways);
        ui.add_space(8.0);
        match self.places.way {
            Way::Put => self.put_body(ui),
            Way::Back | Way::Care => self.found_body(ui),
        }
    }

    fn put_body(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        if let Some(input) = &self.places.input {
            let name = input.file_name().unwrap_or(input.as_os_str()).to_string_lossy();
            parts::title(ui, &name);
            match &self.places.known {
                Some(contents) => parts::line(ui, &texts::contents(lang, contents)),
                None => parts::line(ui, t.counting),
            };
        }
        ui.horizontal_wrapped(|ui| {
            if parts::button(ui, t.choose_file).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                self.choose_kept(ui.ctx(), path);
            }
            if parts::button(ui, t.choose_folder).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.choose_kept(ui.ctx(), path);
            }
        });
        ui.add_space(8.0);
        self.places_part(ui);
        for (a, b) in on_one_drive(&self.places.places) {
            parts::note(ui, &texts::one_drive(lang, &a, &b));
        }
        let total = self.places.places.len();
        if total >= 2 {
            ui.add_space(8.0);
            let most = total - 1;
            if !self.places.has_chosen_need {
                self.places.need = usual_need(total);
            }
            self.places.need = self.places.need.clamp(1, most);
            ui.horizontal(|ui| {
                let label = parts::line_short(ui, t.enough_places);
                let need = DragValue::new(&mut self.places.need).range(1..=most);
                let response = ui.add(need).labelled_by(label.id);
                parts::ring(ui, &response, INK);
                self.places.has_chosen_need |= response.changed();
            });
            parts::note(ui, &texts::may_lose(lang, self.places.need, total));
        }
        ui.add_space(8.0);
        parts::tick(ui, &mut self.places.has_no_password, t.no_password);
        if self.places.has_no_password {
            parts::note(ui, &texts::who_can_open(lang, self.places.need));
        } else {
            self.places.lock.show(ui, t, &self.kept, Use::ToLock);
        }
    }

    fn found_body(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        self.places_part(ui);
        if self.places.places.is_empty() {
            return;
        }
        if self.places.looking.is_some() {
            parts::line(ui, t.looking_places);
            return;
        }
        let Some(looked) = &self.places.looked else { return };
        ui.add_space(8.0);
        for place in &looked.absent {
            parts::note(ui, &texts::not_reached(lang, place));
        }
        for path in &looked.unreadable {
            parts::note(ui, &texts::not_a_share(lang, path));
        }
        if looked.archives.is_empty() {
            parts::line(ui, t.no_shares);
            return;
        }
        let said: Vec<(String, String)> = looked
            .archives
            .iter()
            .filter_map(|(name, found)| {
                let head = &found.first()?.head;
                let here =
                    (0..head.total).filter(|n| found.iter().any(|f| f.head.share == *n)).count();
                Some((name.clone(), texts::archive(lang, head, here)))
            })
            .collect();
        if let [(_, only)] = &said[..] {
            parts::line(ui, only);
        } else {
            for (name, text) in &said {
                let what = parts::Marked {
                    mark: parts::Mark::Choice,
                    state: Some(self.places.which.as_ref() == Some(name)),
                    text,
                    ground: parts::Ground::Light,
                    font: crate::look::plain(crate::look::TEXT),
                };
                if parts::marked(ui, what).clicked() {
                    self.places.which = Some(name.clone());
                }
            }
        }
        if self.places.way == Way::Care {
            ui.add_space(8.0);
            parts::note(ui, t.care_note);
            return;
        }
        ui.add_space(8.0);
        if self.places.needs_no_password() {
            parts::note(ui, t.no_password_needed);
        } else {
            self.places.lock.show(ui, t, &self.kept, Use::ToOpen);
        }
        ui.add_space(8.0);
        parts::place(ui, t.put_in, &mut self.places.to, t.choose, new_folder);
    }

    pub(crate) fn places_foot(&mut self, ui: &mut Ui) {
        let t = self.texts();
        match self.places.way {
            Way::Put => {
                if let Some(known) = &self.places.known
                    && self.places.places.len() >= 2
                {
                    let each = known.bytes.div_ceil(u64::try_from(self.places.need).unwrap_or(1));
                    parts::note(ui, &texts::each_place(self.lang, each));
                }
                let ready = self.places.put_ready();
                if self.start_button(ui, t.start_put, ready)
                    && let Some(input) = self.places.input.clone()
                {
                    let secret = (!self.places.has_no_password).then(|| self.places.lock.take());
                    let job = ScatterJob {
                        input,
                        places: self.places.places.clone(),
                        need: self.places.need,
                        times: true,
                    };
                    self.start(ui.ctx(), Work::Scatter { job, secret }, 0.0);
                }
            }
            Way::Back => {
                if self.places.to.is_empty()
                    && let Some(home) = crate::others::downloads()
                {
                    let folder = free_name(&home.join("Pellicula"));
                    self.places.to = folder.to_string_lossy().into_owned();
                }
                let ready = self.places.back_ready();
                if self.start_button(ui, t.start_all, ready) {
                    let secret =
                        (!self.places.needs_no_password()).then(|| self.places.lock.take());
                    let work = Work::Gather {
                        places: self.places.places.clone(),
                        which: self.places.which.clone(),
                        secret,
                        to: PathBuf::from(self.places.to.trim()),
                    };
                    self.start(ui.ctx(), work, 0.0);
                }
            }
            Way::Care => {
                let ready = self.places.found_ready();
                let is_ready = ready.is_ok();
                let (places, which) = (self.places.places.clone(), self.places.which.clone());
                if self.start_button(ui, t.start_care, ready) {
                    self.start(ui.ctx(), Work::Care { places, which }, 0.0);
                } else if ui
                    .add_enabled_ui(is_ready, |ui| parts::button(ui, t.start_mend))
                    .inner
                    .clicked()
                {
                    self.start(ui.ctx(), Work::Mend { places, which }, 0.0);
                }
            }
        }
    }

    pub(crate) fn scattered_body(&self, ui: &mut Ui, made: &Scattered) {
        let (t, lang) = (self.texts(), self.lang);
        parts::verdict(ui, t.scattered, Verdict::Whole);
        parts::line(ui, &texts::scattered(lang, made));
        share_names(ui, &made.paths);
        if !made.skipped.is_empty() {
            parts::line(ui, &texts::skipped(lang, made.skipped.len()));
        }
        parts::line(ui, t.scattered_next);
    }

    pub(crate) fn gathered_body(&self, ui: &mut Ui, got: &Gathered, to: &Path) {
        let lang = self.lang;
        let mark = if got.lost.is_empty() { Verdict::Whole } else { Verdict::Cut };
        parts::verdict(ui, &texts::came_back(lang, got.files, got.lost.len()), mark);
        if !got.lost.is_empty() {
            parts::line(ui, &texts::could_not_save(lang, got.lost.len()));
            let lines: Vec<(String, String)> = got
                .lost
                .iter()
                .map(|(path, bytes)| (path.clone(), crate::form::size(*bytes)))
                .collect();
            parts::names(ui, "gone", &lines, SHOWN_NAMES);
        }
        parts::line(ui, &texts::saved_in(lang, got.bytes, to));
    }

    pub(crate) fn cared_body(&self, ui: &mut Ui, checked: &Checked) {
        let (t, lang) = (self.texts(), self.lang);
        let (title, mark) = match (checked.opens(), checked.is_whole()) {
            (true, true) => (t.places_whole, Verdict::Whole),
            (true, false) => (t.places_hurt, Verdict::Whole),
            (false, _) => (t.not_healthy, Verdict::Cut),
        };
        parts::verdict(ui, title, mark);
        if checked.opens() {
            parts::line(ui, &texts::can_lose(lang, checked.can_lose));
        } else {
            parts::line(ui, t.bring_more);
        }
        let lines: Vec<(String, String)> = checked
            .shares
            .iter()
            .map(|state| {
                let name = state.path.as_deref().and_then(Path::parent).map_or_else(
                    || texts::share_number(lang, state.share),
                    |folder| folder.display().to_string(),
                );
                (name, texts::share_state(lang, state, checked.stretches))
            })
            .collect();
        parts::names(ui, "shares", &lines, SHOWN_NAMES);
        if checked.opens() && !checked.is_whole() {
            parts::line(ui, t.mend_next);
        }
    }

    pub(crate) fn mend_button(&mut self, ui: &mut Ui) -> bool {
        let (t, is_still) = (self.texts(), self.is_still);
        let is_hurt = self.done.as_ref().is_some_and(
            |done| matches!(&done.outcome, Outcome::Cared(c) if c.opens() && !c.is_whole()),
        );
        if !is_hurt {
            return false;
        }
        if self.first(ui, |ui| parts::main_button(ui, t.start_mend, is_still)) {
            let (places, which) = (self.places.places.clone(), self.places.which.clone());
            self.start(ui.ctx(), Work::Mend { places, which }, 0.0);
        }
        true
    }

    pub(crate) fn mended_body(&self, ui: &mut Ui, mended: &Mended) {
        let (t, lang) = (self.texts(), self.lang);
        if mended.written.is_empty() && mended.without_place.is_empty() {
            parts::verdict(ui, t.places_whole, Verdict::Whole);
            parts::line(ui, t.nothing_to_mend);
            return;
        }
        let is_whole = mended.without_place.is_empty();
        let mark = if is_whole { Verdict::Whole } else { Verdict::Cut };
        parts::verdict(ui, &texts::mended(lang, mended.written.len()), mark);
        let paths: Vec<PathBuf> = mended.written.iter().map(|(_, path)| path.clone()).collect();
        share_names(ui, &paths);
        if !is_whole {
            parts::line(ui, &texts::still_missing(lang, mended.without_place.len()));
        }
    }
}

fn share_names(ui: &mut Ui, paths: &[PathBuf]) {
    let lines: Vec<(String, String)> =
        paths.iter().map(|path| (path.display().to_string(), String::new())).collect();
    parts::names(ui, "written", &lines, SHOWN_NAMES);
}
