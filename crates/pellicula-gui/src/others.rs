use std::path::{Path, PathBuf};

use eframe::egui::Ui;

use crate::app::App;
use crate::form::{Missing, decode_ready, download_ready, free_name};
use crate::jobs::Work;
use crate::keyring::{LockForm, Use};
use crate::parts;

#[derive(Default)]
pub(crate) struct CheckForm {
    pub(crate) does_name: bool,
    pub(crate) did_unlock: bool,
    pub(crate) lock: LockForm,
}

#[derive(Default)]
pub(crate) struct DownloadForm {
    pub(crate) address: String,
    pub(crate) to: String,
}

pub(crate) fn downloads() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    [home.join("Downloads"), home].into_iter().find(|dir| dir.is_dir())
}

impl App {
    fn can_name(&self) -> bool {
        self.videos.peek.as_ref().is_some_and(|p| p.format == Some(2))
    }

    pub(crate) fn check_body(&mut self, ui: &mut Ui) {
        let t = self.texts();
        self.videos_part(ui);
        ui.add_space(8.0);
        parts::line(ui, t.check_note);
        if self.can_name() {
            ui.add_space(8.0);
            parts::tick(ui, &mut self.check.does_name, t.name_lost);
            if self.check.does_name {
                self.check.lock.show(ui, t, &self.kept, Use::ToOpen);
            }
        }
    }

    pub(crate) fn check_foot(&mut self, ui: &mut Ui) {
        let does_name = self.check.does_name && self.can_name();
        let lock = &self.check.lock;
        let videos = &self.videos.paths;
        let ready = if does_name {
            decode_ready(videos, None, lock.lock, &lock.password, lock.key.as_deref())
                .and_then(|()| lock.is_open_ready())
        } else if videos.is_empty() || !videos.iter().all(|v| v.is_file()) {
            Err(Missing::Videos)
        } else {
            Ok(())
        };
        if self.start_button(ui, self.texts().start_check, ready) {
            let videos = self.videos.paths.clone();
            let format = self.videos.peek.as_ref().and_then(|p| p.format);
            let secret = does_name.then(|| self.check.lock.take());
            self.check.did_unlock = does_name;
            self.start(ui.ctx(), Work::Check { videos, secret, format }, 0.0);
        }
    }

    pub(crate) fn download_body(&mut self, ui: &mut Ui) {
        let t = self.texts();
        parts::field(ui, t.address, &mut self.download.address, false);
        if self.download.to.is_empty()
            && !self.download.address.is_empty()
            && let Some(folder) = downloads()
        {
            let name = free_name(&folder.join("video.mp4"));
            self.download.to = name.to_string_lossy().into_owned();
        }
        ui.add_space(8.0);
        parts::place(ui, t.save_download, &mut self.download.to, t.choose, || {
            rfd::FileDialog::new().add_filter("MP4", &["mp4"]).save_file()
        });
        ui.add_space(8.0);
        parts::line(ui, t.download_note);
        parts::note(ui, t.download_terms);
    }

    pub(crate) fn download_foot(&mut self, ui: &mut Ui) {
        let ready = download_ready(&self.download.address, &self.download.to);
        if self.start_button(ui, self.texts().start_download, ready) {
            let address = self.download.address.trim().to_owned();
            let to = PathBuf::from(self.download.to.trim());
            self.check.did_unlock = false;
            self.start(ui.ctx(), Work::Download { address, to }, 0.0);
        }
    }

    pub(crate) fn show_new_key(&mut self, path: &Path) {
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
        let kept = self.kept.iter().find(|k| Some(&k.name) == name.as_ref());
        self.keys.code = kept.and_then(crate::keyring::code_of);
        self.keys.made = name;
    }
}
