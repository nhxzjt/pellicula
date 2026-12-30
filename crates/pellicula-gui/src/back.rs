use std::path::{Path, PathBuf};

use eframe::egui::{EventFilter, Key, Response, ScrollArea, Ui, style::ScrollAnimation, vec2};
use pellicula::film::Film;
use pellicula::ops::Recovered;

use crate::app::App;
use crate::form::{Missing, decode_ready, folder_for, in_order, size};
use crate::jobs::{Choice, Later, Listed, Peek, Secret, Work, look};
use crate::keyring::{LockForm, Use};
use crate::parts::{self, Mark, Marked, Row};
use crate::texts;

const SHOWN_VIDEOS: usize = 4;

#[derive(Default)]
pub(crate) struct Videos {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) peek: Option<Peek>,
    pub(crate) looking: Option<Later<Peek>>,
}

impl Videos {
    pub(crate) fn missing(&self) -> Vec<u32> {
        self.peek.as_ref().map(|p| missing_parts(&p.film)).unwrap_or_default()
    }
}

pub(crate) fn missing_parts(film: &Film) -> Vec<u32> {
    film.reels.iter().filter(|r| r.is_missing()).filter_map(|r| r.number).collect()
}

#[derive(Default)]
pub(crate) struct BackForm {
    pub(crate) to: String,
    pub(crate) lock: LockForm,
    pub(crate) list: Option<List>,
}

pub(crate) struct List {
    entries: Vec<Entry>,
    ticks: Vec<bool>,
    wanted: Option<usize>,
    pub(crate) secret: Secret,
    pub(crate) found: Recovered,
}

struct Entry {
    path: String,
    size: Option<u64>,
    name_at: usize,
    depth: usize,
    end: usize,
}

impl List {
    pub(crate) fn new(listed: Listed, secret: Secret) -> Self {
        let mut files = listed.entries;
        files.sort_by(|(a, _), (b, _)| a.split('/').cmp(b.split('/')));
        files.dedup_by(|(a, _), (b, _)| a == b);
        let mut entries: Vec<Entry> = files
            .into_iter()
            .map(|(path, size)| Entry { path, size, name_at: 0, depth: 0, end: 0 })
            .collect();
        let mut open: Vec<usize> = Vec::new();
        for i in 0..entries.len() {
            while let Some(&last) = open.last() {
                let is_inside = entries[i]
                    .path
                    .strip_prefix(&entries[last].path)
                    .is_some_and(|rest| rest.starts_with('/'));
                if is_inside {
                    break;
                }
                entries[last].end = i;
                open.pop();
            }
            entries[i].depth = open.len();
            entries[i].name_at = open.last().map_or(0, |&above| entries[above].path.len() + 1);
            if entries[i].size.is_none() {
                open.push(i);
            } else {
                entries[i].end = i + 1;
            }
        }
        let count = entries.len();
        for i in open {
            entries[i].end = count;
        }
        let ticks = entries.iter().map(|e| e.size.is_some()).collect();
        Self { entries, ticks, wanted: None, secret, found: listed.found }
    }

    fn under(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.entries.get(i).map_or(i, |e| e.end);
        (i..end).filter(|&j| self.entries.get(j).is_some_and(|e| e.size.is_some()))
    }

    fn state(&self, files: impl Iterator<Item = usize>) -> Option<bool> {
        let (mut on, mut all) = (0, 0);
        for i in files {
            all += 1;
            on += usize::from(self.ticks[i]);
        }
        if on == 0 { Some(false) } else { (on == all).then_some(true) }
    }

    fn files(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.entries.len()).filter(|&i| self.entries[i].size.is_some())
    }

    fn set(&mut self, files: &[usize], on: bool) {
        for &i in files {
            self.ticks[i] = on;
        }
    }

    pub(crate) fn chosen(&self) -> (u64, u64) {
        self.files().filter(|&i| self.ticks[i]).fold((0, 0), |(count, bytes), i| {
            (count + 1, bytes + self.entries[i].size.unwrap_or(0))
        })
    }

    pub(crate) fn choice(&self, is_direct: bool) -> Choice {
        let named = |on: bool| {
            let names = self.files().filter(move |&i| self.ticks[i] == on);
            names.map(|i| self.entries[i].path.clone()).collect::<Vec<_>>()
        };
        let left = named(false);
        if left.is_empty() {
            Choice::All
        } else if is_direct {
            Choice::Direct(named(true))
        } else {
            Choice::AfterReading { drop: left }
        }
    }
}

impl App {
    pub(crate) fn choose_videos(&mut self, ctx: &eframe::egui::Context, paths: Vec<PathBuf>) {
        let paths = in_order(paths);
        self.back.list = None;
        let first = paths.first().map(|v| folder_for(v)).unwrap_or_default();
        self.back.to = first.to_string_lossy().into_owned();
        let (tools, videos) = (self.tools.clone(), paths.clone());
        let looking = (!paths.is_empty())
            .then(|| Later::start(ctx, move |meter| look(&tools, &videos, meter)));
        self.videos = Videos { paths, peek: None, looking };
    }

    pub(crate) fn videos_part(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        for path in self.videos.paths.iter().take(SHOWN_VIDEOS) {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            parts::title(ui, &name);
        }
        let more = self.videos.paths.len().saturating_sub(SHOWN_VIDEOS);
        if more > 0 {
            parts::line(ui, &texts::and_more(lang, more));
        }
        if self.videos.looking.is_some() {
            parts::line(ui, t.looking);
        }
        if let Some(peek) = &self.videos.peek {
            if let Some((reason, text)) = &peek.trouble {
                parts::line(ui, texts::why(lang, *reason, false).unwrap_or(text));
            } else if peek.format.is_none() {
                parts::line(ui, t.nothing_there);
            }
            let seconds = peek.film.seconds();
            if seconds > 0.0 {
                let reels = peek.film.reels.iter().filter(|r| !r.is_missing()).count();
                parts::line(ui, &texts::film_length(lang, seconds, reels));
            }
        }
        let missing = self.videos.missing();
        if !missing.is_empty() {
            parts::line(ui, &texts::part_missing(lang, &missing));
        }
        let choose = if self.videos.paths.is_empty() { t.choose_video } else { t.choose_other };
        if parts::button(ui, choose).clicked()
            && let Some(paths) = video_dialog().pick_files()
        {
            self.choose_videos(ui.ctx(), paths);
        }
    }

    fn can_take_singly(&self) -> bool {
        self.videos.peek.as_ref().is_some_and(|p| p.format == Some(2))
    }

    pub(crate) fn back_body(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        if self.back.list.is_some() {
            return self.list_body(ui);
        }
        self.videos_part(ui);
        ui.add_space(8.0);
        self.back.lock.show(ui, t, &self.kept, Use::ToOpen);
        ui.add_space(8.0);
        parts::place(ui, t.put_in, &mut self.back.to, t.choose, new_folder);
        if self.videos.peek.as_ref().is_some_and(|p| p.format.is_some()) {
            ui.add_space(8.0);
            if self.can_take_singly() {
                parts::note(ui, t.singly);
            } else {
                let seconds = self.videos.peek.as_ref().map_or(0.0, |p| p.film.seconds());
                parts::note(ui, &texts::must_read_all(lang, seconds));
                parts::note(ui, t.looking_inside);
            }
        }
    }

    fn back_ready(&self, with_folder: bool) -> Result<(), Missing> {
        let lock = &self.back.lock;
        decode_ready(
            &self.videos.paths,
            with_folder.then_some(self.back.to.as_str()),
            lock.lock,
            &lock.password,
            lock.key.as_deref(),
        )?;
        lock.is_open_ready()
    }

    pub(crate) fn back_foot(&mut self, ui: &mut Ui) {
        if self.back.list.is_some() {
            return self.list_foot(ui);
        }
        let t = self.texts();
        let (show, all) = (self.back_ready(false), self.back_ready(true));
        let (does_show, does_all) = if self.can_take_singly() {
            let shows = self.start_button(ui, t.start_show, show);
            let takes = ui.add_enabled_ui(all.is_ok(), |ui| parts::button(ui, t.start_all));
            (shows, takes.inner.clicked())
        } else {
            let takes = self.start_button(ui, t.start_all, all);
            let shows = ui.add_enabled_ui(show.is_ok(), |ui| parts::button(ui, t.start_show));
            (shows.inner.clicked(), takes)
        };
        let videos = self.videos.paths.clone();
        if does_show {
            let secret = self.back.lock.take();
            self.opened_with = Some(secret.clone());
            self.start(ui.ctx(), Work::Show { videos, secret }, 0.0);
        } else if does_all {
            let secret = self.back.lock.take();
            let to = PathBuf::from(self.back.to.trim());
            self.start(ui.ctx(), Work::Take { videos, secret, to, choice: Choice::All }, 0.0);
        }
    }

    fn list_body(&mut self, ui: &mut Ui) {
        let (t, lang) = (self.texts(), self.lang);
        let is_direct = self.is_direct();
        let seconds = self.videos.peek.as_ref().map_or(0.0, |p| p.film.seconds());
        let Some(list) = &mut self.back.list else { return };
        let (count, bytes) =
            list.files().fold((0, 0), |(n, b), i| (n + 1, b + list.entries[i].size.unwrap_or(0)));
        parts::title(ui, &format!("{}, {}", texts::files(lang, count), size(bytes)));
        if !is_direct {
            parts::note(ui, &texts::must_read_all(lang, seconds));
        }
        if list.found.names_lost {
            parts::note(ui, t.names_lost);
        }
        let all: Vec<usize> = list.files().collect();
        let state = list.state(all.iter().copied());
        let every = Marked {
            mark: Mark::Tick,
            state,
            text: t.all,
            ground: parts::Ground::Light,
            font: crate::look::strong(crate::look::TEXT),
        };
        if parts::marked(ui, every).clicked() {
            list.set(&all, state != Some(true));
        }
        let height = (ui.available_height() - 104.0).max(140.0);
        let mut clicked = None;
        let end = list.entries.len().saturating_sub(1);
        let mut wanted = list.wanted;
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 2.0);
        ScrollArea::vertical()
            .id_salt("files")
            .max_height(height)
            .auto_shrink([false, true])
            .show_rows(ui, parts::ROW, list.entries.len(), |ui, range| {
                for i in range {
                    let Some(entry) = list.entries.get(i) else { continue };
                    let detail = entry.size.map(size).unwrap_or_default();
                    let row = Row {
                        depth: entry.depth,
                        state: list.state(list.under(i)),
                        name: entry.path.get(entry.name_at..).unwrap_or(&entry.path),
                        whole_name: &entry.path,
                        detail: &detail,
                        is_folder: entry.size.is_none(),
                    };
                    let id = ui.scope_id().with(("file", i));
                    let response = parts::row(ui, id, &row).on_hover_text(&entry.path);
                    if response.clicked() {
                        clicked = Some(i);
                    }
                    if wanted == Some(i) {
                        response.request_focus();
                        wanted = None;
                    } else if let Some(to) = walk(ui, &response, i, end) {
                        let step = parts::ROW + ui.spacing().item_spacing.y;
                        let away = (crate::look::span(to) - crate::look::span(i)) * step;
                        let there = response.rect.translate(vec2(0.0, away));
                        ui.scroll_to_rect_animation(there, None, ScrollAnimation::none());
                        ui.ctx().request_repaint();
                        wanted = Some(to);
                    }
                }
            });
        ui.spacing_mut().item_spacing.y = gap;
        list.wanted = wanted;
        if let Some(i) = clicked {
            let files: Vec<usize> = list.under(i).collect();
            let on = list.state(files.iter().copied()) != Some(true);
            list.set(&files, on);
        }
        parts::place(ui, t.put_in, &mut self.back.to, t.choose, new_folder);
    }

    fn is_direct(&self) -> bool {
        self.back.list.as_ref().is_some_and(|l| l.found.listed_frames.is_some())
    }

    fn list_foot(&mut self, ui: &mut Ui) {
        let t = self.texts();
        let is_direct = self.is_direct();
        let Some(list) = &self.back.list else { return };
        let (count, bytes) = list.chosen();
        let ready =
            if count == 0 { Err(Missing::Ticks) } else { crate::form::new_place(&self.back.to) };
        let text = texts::take_some(self.lang, count, bytes);
        let (choice, secret) = (list.choice(is_direct), list.secret.clone());
        if self.start_button(ui, &text, ready) {
            let to = PathBuf::from(self.back.to.trim());
            let videos = self.videos.paths.clone();
            self.start(ui.ctx(), Work::Take { videos, secret, to, choice }, 0.0);
        }
        if parts::button(ui, t.back).clicked() {
            self.back.list = None;
            self.opened_with = None;
        }
    }
}

fn walk(ui: &Ui, row: &Response, at: usize, last: usize) -> Option<usize> {
    const PAGE: usize = 8;
    if !row.has_focus() {
        return None;
    }
    let filter = EventFilter { vertical_arrows: true, ..EventFilter::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(row.id, filter));
    let to = ui.input(|i| {
        [
            (Key::ArrowDown, at + 1),
            (Key::ArrowUp, at.saturating_sub(1)),
            (Key::PageDown, at + PAGE),
            (Key::PageUp, at.saturating_sub(PAGE)),
            (Key::Home, 0),
            (Key::End, last),
        ]
        .into_iter()
        .find_map(|(key, to)| i.key_pressed(key).then_some(to))
    })?;
    Some(to.min(last)).filter(|&to| to != at)
}

pub(crate) fn new_folder() -> Option<PathBuf> {
    let parent = rfd::FileDialog::new().pick_folder()?;
    let is_empty = std::fs::read_dir(&parent).is_ok_and(|mut inside| inside.next().is_none());
    Some(crate::form::free_name(&if is_empty { parent.join("files") } else { parent }))
}

pub(crate) fn video_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Video", &["mp4", "mkv", "webm", "mov", "ts"])
}

pub(crate) fn are_videos(paths: &[PathBuf]) -> bool {
    let is_video = |path: &Path| {
        let kind = path.extension().map(|e| e.to_string_lossy().to_lowercase());
        kind.is_some_and(|k| ["mp4", "mkv", "webm", "mov", "ts"].contains(&k.as_str()))
    };
    !paths.is_empty() && paths.iter().all(|path| is_video(path))
}

#[cfg(test)]
pub(crate) mod tests {
    use pellicula::keys::SecretString;
    use pellicula::ops::DecodeStats;

    use super::*;

    pub(crate) fn listed(files: &[(&str, Option<u64>)], is_direct: bool) -> Listed {
        Listed {
            entries: files.iter().map(|(p, s)| ((*p).to_owned(), *s)).collect(),
            found: Recovered {
                files: 0,
                bytes: 0,
                stats: DecodeStats::default(),
                listed_frames: is_direct.then_some(1),
                damaged: Vec::new(),
                names_lost: false,
            },
        }
    }

    pub(crate) fn list_of(files: &[(&str, Option<u64>)], is_direct: bool) -> List {
        List::new(listed(files, is_direct), Secret::Password(SecretString::from("pw".to_owned())))
    }

    #[test]
    fn a_folder_ticks_everything_in_it_and_nothing_beside_it() {
        let mut list = list_of(
            &[
                ("a", None),
                ("a.txt", Some(1)),
                ("a/b", None),
                ("a/b/deep", Some(2)),
                ("a/one", Some(4)),
                ("ab", Some(8)),
            ],
            true,
        );
        let at =
            |list: &List, name: &str| list.entries.iter().position(|e| e.path == name).unwrap();
        let shown: Vec<_> = list.entries.iter().map(|e| (&e.path[e.name_at..], e.depth)).collect();
        assert_eq!(shown, [("a", 0), ("b", 1), ("deep", 2), ("one", 1), ("a.txt", 0), ("ab", 0)]);
        assert_eq!(list.chosen(), (4, 15));
        assert!(matches!(list.choice(true), Choice::All));
        let folder = at(&list, "a");
        let under: Vec<usize> = list.under(folder).collect();
        list.set(&under, false);
        assert_eq!(list.chosen(), (2, 9));
        assert_eq!(list.state(list.under(folder)), Some(false));
        let deep = at(&list, "a/b/deep");
        list.set(&[deep], true);
        assert_eq!(list.state(list.under(folder)), None);
        assert_eq!(list.state(list.under(at(&list, "a/b"))), Some(true));
        let Choice::Direct(names) = list.choice(true) else { panic!("not direct") };
        assert_eq!(names, ["a/b/deep", "a.txt", "ab"]);
        let Choice::AfterReading { drop } = list.choice(false) else { panic!("direct") };
        assert_eq!(drop, ["a/one"]);
    }
}
