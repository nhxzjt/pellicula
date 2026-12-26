use std::path::PathBuf;

use eframe::egui::{DragValue, Ui};
use pellicula::forecast::{Contents, Longest, longest};
use pellicula::ops::{EncodeJob, Preset};

use crate::app::App;
use crate::form::{Missing, encode_ready, video_for};
use crate::gate::Bytes;
use crate::jobs::{Later, Work, weigh};
use crate::keyring::{LockForm, Use};
use crate::parts;
use crate::texts;

const SPEEDS: [Preset; 4] = [Preset::Fast, Preset::Balanced, Preset::Safe, Preset::Max];

pub(crate) struct MakeForm {
    pub(crate) input: Option<PathBuf>,
    pub(crate) output: String,
    pub(crate) speed: Preset,
    pub(crate) is_split: bool,
    pub(crate) minutes: u32,
    pub(crate) is_singly: bool,
    pub(crate) lock: LockForm,
    pub(crate) known: Option<(Contents, Bytes)>,
    pub(crate) looking: Option<Later<(Contents, Bytes)>>,
}

impl Default for MakeForm {
    fn default() -> Self {
        Self {
            input: None,
            output: String::new(),
            speed: Preset::Fast,
            is_split: false,
            minutes: 660,
            is_singly: false,
            lock: LockForm::default(),
            known: None,
            looking: None,
        }
    }
}

impl MakeForm {
    fn job(&self) -> Option<EncodeJob> {
        let output = PathBuf::from(self.output.trim());
        let mut job = EncodeJob::new(self.input.clone()?, output, self.speed);
        if self.is_split {
            job.split_every(self.minutes);
        }
        if self.is_singly {
            job.format = 2;
        }
        Some(job)
    }

    pub(crate) fn forecast(&self) -> Option<Longest> {
        longest(&self.job()?, &self.known.as_ref()?.0)
    }

    fn ready(&self) -> Result<(), Missing> {
        encode_ready(
            self.input.as_deref(),
            &self.output,
            self.is_split,
            self.lock.lock,
            (&self.lock.password, &self.lock.again),
            self.lock.key.as_deref(),
        )
    }
}

impl App {
    pub(crate) fn choose_input(&mut self, ctx: &eframe::egui::Context, path: PathBuf) {
        self.make.output = video_for(&path).to_string_lossy().into_owned();
        self.make.known = None;
        let input = path.clone();
        self.make.looking = Some(Later::start(ctx, move |_| weigh(&input)));
        self.make.input = Some(path);
    }

    pub(crate) fn make_body(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        if let Some(input) = &self.make.input {
            let name = input.file_name().unwrap_or(input.as_os_str()).to_string_lossy();
            parts::title(ui, &name);
            match &self.make.known {
                Some((contents, _)) => parts::line(ui, &texts::contents(lang, contents)),
                None => parts::line(ui, t.counting),
            };
        }
        ui.horizontal_wrapped(|ui| {
            if parts::button(ui, t.choose_file).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                self.choose_input(ui.ctx(), path);
            }
            if parts::button(ui, t.choose_folder).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.choose_input(ui.ctx(), path);
            }
        });
        ui.add_space(8.0);
        self.make.lock.show(ui, t, &self.kept, Use::ToLock);
        ui.add_space(8.0);
        parts::title(ui, t.speed);
        let speeds = SPEEDS.map(|speed| (speed, texts::preset(lang, speed).0));
        parts::choice(ui, &mut self.make.speed, &speeds);
        parts::note(ui, texts::preset(lang, self.make.speed).1);
        ui.add_space(8.0);
        parts::place(ui, t.save_as, &mut self.make.output, t.choose, || {
            rfd::FileDialog::new().add_filter("MP4", &["mp4"]).save_file()
        });
        ui.add_space(8.0);
        parts::tick(ui, &mut self.make.is_split, t.split);
        if self.make.is_split {
            ui.horizontal(|ui| {
                let label = parts::line_short(ui, t.split_minutes);
                let minutes = DragValue::new(&mut self.make.minutes).range(1..=720);
                let response = ui.add(minutes).labelled_by(label.id);
                parts::ring(ui, &response, crate::look::INK);
            });
            parts::note(ui, t.split_note);
        }
        parts::tick(ui, &mut self.make.is_singly, t.single);
        parts::note(ui, t.single_note);
    }

    pub(crate) fn make_foot(&mut self, ui: &mut Ui) {
        let forecast = self.make.forecast();
        if let Some(most) = &forecast {
            parts::note(ui, &texts::longest(self.lang, most));
        }
        let ready = self.make.ready();
        if self.start_button(ui, self.texts().start_make, ready)
            && let Some(job) = self.make.job()
        {
            let lock = self.make.lock.take();
            let expected = forecast.map_or(0.0, |most| crate::app::seconds(most.seconds));
            self.start(ui.ctx(), Work::Make { job, lock }, expected);
        }
    }
}
