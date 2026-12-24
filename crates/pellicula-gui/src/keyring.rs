use std::collections::BTreeMap;
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};

use eframe::egui::Ui;
use pellicula::keys::{self, SecretString};

use crate::app::App;
use crate::form::{Lock, Missing, key_file};
use crate::gate::Code;
use crate::jobs::{Secret, Work};
use crate::look::TEXT;
use crate::parts::{self, Ground, Mark, Marked, Verdict};
use crate::texts::Texts;

const LARGEST_PUBLIC: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) name: String,
    pub(crate) private: Option<PathBuf>,
    pub(crate) public: Option<PathBuf>,
    pub(crate) is_locked: bool,
}

pub(crate) fn kept_in(folder: &Path) -> Vec<Kept> {
    let mut found: BTreeMap<String, (Option<PathBuf>, Option<PathBuf>)> = BTreeMap::new();
    for entry in fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok) {
        let path = entry.path();
        let Some(file) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        if let Some(name) = file.strip_suffix(".key") {
            found.entry(name.to_owned()).or_default().0 = Some(path);
        } else if let Some(name) = file.strip_suffix(".pub") {
            let name = name.strip_suffix(".key").unwrap_or(name).to_owned();
            found.entry(name).or_default().1 = Some(path);
        }
    }
    found
        .into_iter()
        .map(|(name, (private, public))| {
            let is_locked = private.as_deref().is_some_and(keys::is_locked);
            Kept { name, private, public, is_locked }
        })
        .collect()
}

pub(crate) fn public_text(path: &Path) -> Option<String> {
    let is_small = fs::metadata(path).is_ok_and(|meta| meta.len() <= LARGEST_PUBLIC);
    if !is_small || keys::read_recipients(path).is_err() {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    Some(line.to_owned())
}

pub(crate) fn code_of(kept: &Kept) -> Option<Code> {
    let text = public_text(kept.public.as_deref()?)?;
    let (edge, dark) = keys::qr_cells(&text).ok()?;
    Some(Code { name: kept.name.clone(), edge, dark })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    ToLock,
    ToOpen,
}

pub(crate) struct LockForm {
    pub(crate) lock: Lock,
    pub(crate) password: String,
    pub(crate) again: String,
    pub(crate) key: Option<PathBuf>,
    pub(crate) key_password: String,
}

impl Default for LockForm {
    fn default() -> Self {
        Self {
            lock: Lock::Password,
            password: String::new(),
            again: String::new(),
            key: None,
            key_password: String::new(),
        }
    }
}

impl LockForm {
    pub(crate) fn show(&mut self, ui: &mut Ui, t: &Texts, kept: &[Kept], what: Use) {
        let title = if what == Use::ToLock { t.lock_with } else { t.unlock_with };
        parts::title(ui, title);
        let options = [(Lock::Password, t.password), (Lock::KeyFile, t.key)];
        parts::choice(ui, &mut self.lock, &options);
        if self.lock == Lock::Password {
            if what == Use::ToLock {
                let names = (t.password, t.password_again);
                parts::two_fields(ui, names, (&mut self.password, &mut self.again));
                parts::note(ui, t.password_note);
            } else {
                parts::field(ui, t.password, &mut self.password, true);
            }
            return;
        }
        parts::title(ui, t.which_key);
        let half = |kept: &Kept| match what {
            Use::ToLock => kept.public.clone(),
            Use::ToOpen => kept.private.clone(),
        };
        let mut known: Vec<(PathBuf, &str)> =
            kept.iter().filter_map(|k| Some((half(k)?, k.name.as_str()))).collect();
        let other = self.key.clone().filter(|key| !known.iter().any(|(path, _)| path == key));
        let other_name = other.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy());
        if let (Some(path), Some(name)) = (&other, &other_name) {
            known.push((path.clone(), name));
        }
        if known.is_empty() {
            parts::note(ui, t.no_keys);
        }
        for (path, name) in &known {
            let what = Marked {
                mark: Mark::Choice,
                state: Some(self.key.as_ref() == Some(path)),
                text: name,
                ground: Ground::Light,
                font: crate::look::plain(TEXT),
            };
            if parts::marked(ui, what).clicked() {
                self.key = Some(path.clone());
            }
        }
        if parts::button(ui, t.another_key).clicked()
            && let Some(path) = rfd::FileDialog::new().pick_file()
        {
            self.key = Some(path);
        }
        if what == Use::ToOpen && self.needs_key_password() {
            parts::field(ui, t.key_password, &mut self.key_password, true);
        }
    }

    fn needs_key_password(&self) -> bool {
        self.key.as_deref().is_some_and(keys::is_locked)
    }

    pub(crate) fn is_open_ready(&self) -> Result<(), Missing> {
        let needs = self.lock == Lock::KeyFile && self.needs_key_password();
        if needs && self.key_password.is_empty() { Err(Missing::Password) } else { Ok(()) }
    }

    pub(crate) fn take(&mut self) -> Secret {
        self.again.clear();
        match self.lock {
            Lock::Password => Secret::Password(SecretString::from(mem::take(&mut self.password))),
            Lock::KeyFile => {
                let password = mem::take(&mut self.key_password);
                Secret::Key {
                    path: self.key.clone().unwrap_or_default(),
                    password: (!password.is_empty()).then(|| SecretString::from(password)),
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct KeysForm {
    pub(crate) name: String,
    pub(crate) is_locked: bool,
    pub(crate) password: String,
    pub(crate) again: String,
    pub(crate) code: Option<Code>,
    pub(crate) copied: Option<String>,
    pub(crate) made: Option<String>,
}

impl KeysForm {
    fn ready(&self, folder: Option<&Path>) -> Result<PathBuf, Missing> {
        let path = key_file(folder.ok_or(Missing::Output)?, &self.name)?;
        if self.is_locked && self.password.is_empty() {
            return Err(Missing::Password);
        }
        if self.is_locked && self.password != self.again {
            return Err(Missing::PasswordsDiffer);
        }
        Ok(path)
    }
}

impl App {
    pub(crate) fn keys_body(&mut self, ui: &mut Ui) {
        let t = self.texts();
        if self.keys.made.is_some() {
            parts::verdict(ui, t.key_made, Verdict::Whole);
        }
        parts::title(ui, t.keys_yours);
        if self.kept.is_empty() {
            parts::line(ui, t.keys_none);
        }
        for kept in &self.kept {
            let name = if kept.is_locked {
                format!("{}, {}", kept.name, t.key_is_locked)
            } else {
                kept.name.clone()
            };
            parts::line(ui, &name);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let is_copied = self.keys.copied.as_ref() == Some(&kept.name);
                let copy = if is_copied { t.copied } else { t.copy_public };
                let public = kept.public.as_deref();
                ui.add_enabled_ui(public.is_some(), |ui| {
                    ui.push_id(("copy", &kept.name), |ui| {
                        if parts::small_word(ui, "copy", copy, Ground::Light).clicked()
                            && let Some(text) = public.and_then(public_text)
                        {
                            ui.ctx().copy_text(text);
                            self.keys.copied = Some(kept.name.clone());
                        }
                    });
                    ui.push_id(("code", &kept.name), |ui| {
                        let is_shown = self.keys.code.as_ref().is_some_and(|c| c.name == kept.name);
                        let text = if is_shown { t.hide_code } else { t.show_code };
                        if parts::small_word(ui, "code", text, Ground::Light).clicked() {
                            self.keys.code = if is_shown { None } else { code_of(kept) };
                        }
                    });
                });
            });
        }
        ui.add_space(8.0);
        parts::field(ui, t.key_name, &mut self.keys.name, false);
        parts::tick(ui, &mut self.keys.is_locked, t.key_lock);
        if self.keys.is_locked {
            let fields = (&mut self.keys.password, &mut self.keys.again);
            parts::two_fields(ui, (t.password, t.password_again), fields);
        }
        ui.add_space(8.0);
        parts::note(ui, t.keys_note);
        if let Some(folder) = self.keys_folder.clone() {
            parts::note(ui, &folder.display().to_string());
            if folder.is_dir()
                && parts::small_word(ui, "open", t.open_keys, Ground::Light).clicked()
            {
                crate::app::open(&folder);
            }
        }
    }

    pub(crate) fn keys_foot(&mut self, ui: &mut Ui) {
        let t = self.texts();
        let ready = self.keys.ready(self.keys_folder.as_deref());
        if self.start_button(ui, t.start_key, ready.as_ref().map(|_| ()).map_err(|&m| m))
            && let Ok(path) = ready
        {
            let password = mem::take(&mut self.keys.password);
            self.keys.again.clear();
            self.keys.name.clear();
            let password = self.keys.is_locked.then(|| SecretString::from(password));
            self.start(ui.ctx(), Work::NewKey { path, password }, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use pellicula::keys::KeyKind;

    use super::*;

    #[test]
    fn keys_are_listed_with_both_halves_and_the_private_one_is_never_given_out() {
        let dir = std::env::temp_dir().join(format!("pellicula-ring-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let public = keys::generate(&dir.join("mine.key"), None, KeyKind::Classic).unwrap();
        fs::write(dir.join("friend.pub"), format!("# from a friend\n{public}\n")).unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let kept = kept_in(&dir);
        let names: Vec<_> = kept.iter().map(|k| (k.name.as_str(), k.private.is_some())).collect();
        assert_eq!(names, [("friend", false), ("mine", true)]);
        assert!(!kept[1].is_locked);
        for one in &kept {
            assert_eq!(public_text(one.public.as_deref().unwrap()), Some(public.clone()));
            let code = code_of(one).unwrap();
            assert_eq!(code.dark.len(), code.edge * code.edge);
        }
        assert_eq!(public_text(&dir.join("mine.key")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_secret_leaves_the_form_when_the_job_takes_it() {
        let mut form =
            LockForm { password: "pw".into(), again: "pw".into(), ..LockForm::default() };
        assert!(!form.take().is_key());
        assert!(form.password.is_empty() && form.again.is_empty());
    }
}
