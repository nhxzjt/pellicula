use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::Instant;

use eframe::egui::{
    Context, Key, RawInput, Vec2, ViewportCommand, ViewportEvent, accesskit::Role, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use pellicula::film::{Cells, Damage, Film, Lying, Place, Reel, Stretch};
use pellicula::forecast::Contents;
use pellicula::locale::Lang;
use pellicula::meter::Meter;
use pellicula::ops::{Damaged, DecodeStats, Encoded, Health, LossReport, Recovered};
use pellicula::places::{Checked, Found, Head, Looked, Mended, Scattered, ShareState};
use pellicula::reason::Reason;

use crate::app::{App, Done};
use crate::back::tests::list_of;
use crate::gate::Bytes;
use crate::jobs::{Doing, Job, Outcome, Peek, TASKS, Task, Tools};
use crate::keyring::Kept;
use crate::look::dress;
use crate::places::Way;

const LONG: &str = "a very long name of a folder that somebody once made for all the pictures of \
                    a summer and never shortened afterwards/and another one inside it/picture.raw";
const JAPANESE: &str = "写真/夏休みの思い出.jpg";
const SIZES: [(f32, f32); 3] = [(720.0, 540.0), (1040.0, 700.0), (1920.0, 1000.0)];

const SPOKEN: [Role; 12] = [
    Role::Button,
    Role::CheckBox,
    Role::RadioButton,
    Role::Tab,
    Role::TextInput,
    Role::PasswordInput,
    Role::SpinButton,
    Role::Slider,
    Role::Label,
    Role::Heading,
    Role::Image,
    Role::ProgressIndicator,
];

const CONTROLS: [Role; 8] = [
    Role::Button,
    Role::CheckBox,
    Role::RadioButton,
    Role::Tab,
    Role::TextInput,
    Role::PasswordInput,
    Role::SpinButton,
    Role::Slider,
];

type Setup = fn(&mut App);

fn all_tools() -> Tools {
    Tools { ffmpeg: Some("ffmpeg".into()), yt_dlp: Some("yt-dlp".into()) }
}

pub(crate) fn window<'a>(size: Vec2, scale: f32, lang: Lang, setup: Setup) -> Harness<'a, App> {
    let ctx = Context::default();
    let mut app = App::with(&ctx, all_tools, None, lang);
    setup(&mut app);
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_context_setup(dress)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut App| {
                let ctx = ui.ctx().clone();
                app.think(&ctx);
                app.draw(ui);
            },
            app,
        );
    harness.run_steps(3);
    harness
}

fn noise(number: u64) -> Arc<Cells> {
    let mut state = number.wrapping_add(7).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let lit = (0..480 * 270)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state & 1 == 1
        })
        .collect();
    Arc::new(Cells { columns: 480, rows: 270, lit, number })
}

fn reel(number: u32, seconds: f64, read: f64) -> Reel {
    Reel {
        number: Some(number),
        path: Some(PathBuf::from(format!("album.{number:03}.mp4"))),
        seconds,
        read: vec![Stretch { from: 0.0, to: read }],
        damage: Vec::new(),
    }
}

fn film(read: f64) -> Film {
    let at = |seconds| Place { reel: 0, seconds };
    let files = [("album/a.jpg", 0.0, 20.0), (LONG, 20.0, 60.0), (JAPANESE, 60.0, 90.0)];
    Film {
        reels: vec![Reel { number: None, ..reel(1, 90.0, read) }],
        files: files
            .map(|(path, from, to)| Lying { path: path.into(), from: at(from), to: at(to) })
            .into(),
    }
}

fn hurt_film() -> Film {
    let mut film = film(90.0);
    film.reels[0].damage = vec![
        Damage { from: 12.0, to: 14.0, rebuilt: 6, lost: 0 },
        Damage { from: 40.0, to: 48.0, rebuilt: 0, lost: 70 },
    ];
    film
}

fn volumes() -> Film {
    let gone = Reel { number: Some(2), ..Reel::default() };
    Film { reels: vec![reel(1, 60.0, 60.0), gone, reel(3, 25.0, 10.0)], files: Vec::new() }
}

fn recovered(files: u64, damaged: Vec<Damaged>) -> Recovered {
    Recovered {
        files,
        bytes: 9_000_000,
        stats: DecodeStats::default(),
        listed_frames: None,
        damaged,
        names_lost: false,
    }
}

fn choose_file(app: &mut App) {
    app.make.input = Some(std::env::current_exe().unwrap());
    app.make.output = "D:/pictures/summer.mp4".to_owned();
    let start = include_bytes!("../assets/LeagueSpartan-Regular.ttf")[..20_000].to_vec();
    let contents = Contents { files: 214, folders: 3, bytes: 913_000_000, ..Contents::default() };
    app.make.known = Some((contents, Bytes { name: "summer.zip".to_owned(), start }));
}

fn choose_video(app: &mut App, format: u8, film: Film) {
    app.videos.paths = vec![std::env::current_exe().unwrap()];
    app.videos.peek =
        Some(Peek { format: Some(format), trouble: None, cells: Some(noise(1)), film });
    app.back.to = "D:/pictures/summer".to_owned();
}

fn work(app: &mut App, task: Task, doing: Doing, film: Film) -> Sender<Outcome> {
    let (send, result) = channel();
    app.task = task;
    app.job = Some(Job {
        task,
        doing,
        meters: vec![Arc::new(Meter::with_window())],
        started: Instant::now(),
        is_stopping: false,
        cells: Some(noise(1204)),
        film,
        expected: 120.0,
        result,
        thread: None,
    });
    send
}

fn keep_working(app: &mut App, task: Task, doing: Doing, film: Film) {
    std::mem::forget(work(app, task, doing, film));
}

fn end(app: &mut App, task: Task, outcome: Outcome, film: Film) {
    app.task = task;
    app.done = Some(Done { task, outcome, cells: Some(noise(2699)), film });
}

fn failed(reason: Reason, left: Option<&str>) -> Outcome {
    Outcome::Failed {
        reason,
        text: "FFmpeg could not read album.mp4".to_owned(),
        with_key: false,
        left: left.map(PathBuf::from),
    }
}

fn health() -> Health {
    let stats = DecodeStats {
        video_frames: 2700,
        good_frames: 2694,
        rebuilt_frames: 6,
        group_parity: 32,
        worst_group_missing: 6,
        ..DecodeStats::default()
    };
    Health { bytes: 9_000_000, stats }
}

fn many_files(app: &mut App, is_direct: bool) {
    app.task = Task::Back;
    choose_video(app, if is_direct { 2 } else { 1 }, film(3.0));
    let mut names = vec![("album".to_owned(), None), (LONG.to_owned(), Some(48_000_000))];
    names.push((JAPANESE.to_owned(), Some(2_300_000)));
    names.extend((0..5000).map(|i| (format!("album/{i:04}.jpg"), Some(1000 * i + 1))));
    let names: Vec<(&str, Option<u64>)> = names.iter().map(|(n, s)| (n.as_str(), *s)).collect();
    app.back.list = Some(list_of(&names, is_direct));
}

fn damaged_result(app: &mut App) {
    let lost = |path: &str, at: Option<&str>| Damaged {
        path: path.to_owned(),
        size: 48_000_000,
        at: at.map(str::to_owned),
    };
    let damaged = vec![
        lost("album/2024/beach.mov", Some("lost at 0:00:40 of the video")),
        lost(LONG, Some("lost at 0:00:44 of the video")),
        lost(JAPANESE, None),
    ];
    let to = PathBuf::from("D:/pictures/summer");
    end(app, Task::Back, Outcome::Taken { found: recovered(211, damaged), to }, hurt_film());
}

const PLACES: [&str; 5] = ["E:/", "F:/copies", "D:/Drive/copies", LONG, JAPANESE];

fn share_head(share: usize) -> Head {
    Head {
        id: [0x3f; 16],
        share,
        need: 3,
        total: PLACES.len(),
        block: 1 << 20,
        sealed: 913_000_000,
        made: 1_798_502_400,
        key_part: Vec::new(),
    }
}

fn choose_places(app: &mut App, way: Way) {
    app.task = Task::Places;
    app.places.way = way;
    app.places.places = PLACES.iter().map(PathBuf::from).collect();
    app.places.need = 3;
    app.places.has_chosen_need = true;
    if way == Way::Put {
        app.places.input = Some(std::env::current_exe().unwrap());
        app.places.known =
            Some(Contents { files: 214, folders: 3, bytes: 913_000_000, ..Contents::default() });
        return;
    }
    let found = |share: usize| Found {
        path: PathBuf::from(PLACES[share]).join("a.share"),
        place: PLACES[share].into(),
        head: share_head(share),
    };
    app.places.looked = Some(Looked {
        archives: [("3f3f3f3f".to_owned(), vec![found(0), found(1), found(2), found(3)])].into(),
        unreadable: vec!["E:/other.share".into()],
        places: app.places.places.clone(),
        absent: vec![JAPANESE.into()],
    });
    app.places.which = Some("3f3f3f3f".to_owned());
    app.places.to = "D:/pictures/summer".to_owned();
}

fn hurt_places() -> Checked {
    let state = |share: usize| ShareState {
        share,
        path: (share != 4).then(|| PathBuf::from(PLACES[share]).join("a.share")),
        damaged: if share == 1 { 12 } else { 0 },
        ends_whole: share != 3,
        key_whole: true,
    };
    Checked {
        head: share_head(0),
        shares: (0..PLACES.len()).map(state).collect(),
        stretches: 291,
        lost_stretches: 0,
        can_lose: 1,
        outsiders: Vec::new(),
    }
}

pub(crate) const STATES: [(&str, Setup); 43] = [
    ("make, empty", |_| {}),
    ("make, chosen", choose_file),
    ("make, chosen, key, split", |app| {
        choose_file(app);
        app.make.lock.lock = crate::form::Lock::KeyFile;
        app.make.is_split = true;
        app.kept = keys();
    }),
    ("make, too many dropped", |app| app.has_too_many = true),
    ("make, missing part", |app| app.tools.ffmpeg = None),
    ("make, running", |app| {
        choose_file(app);
        let film = Film { reels: vec![reel(1, 48.0, 48.0)], files: Vec::new() };
        keep_working(app, Task::Make, Doing::Making, film);
    }),
    ("make, stopping", |app| {
        keep_working(app, Task::Make, Doing::Making, film(30.0));
        app.job.as_mut().unwrap().stop();
    }),
    ("make, asking to close", |app| {
        keep_working(app, Task::Make, Doing::Making, film(30.0));
        app.is_asking = true;
    }),
    ("make, stopped", |app| end(app, Task::Make, Outcome::Stopped, film(30.0))),
    ("make, failed", |app| {
        end(app, Task::Make, failed(Reason::NoRoom, None), film(30.0));
    }),
    ("make, done", |app| {
        let videos = (1..=9).map(|n| format!("D:/v/{n:03} {LONG}.mp4").into()).collect();
        let made = Encoded {
            files: 214,
            bytes: 913_000_000,
            frames: 80_000,
            seconds: 2700,
            videos,
            skipped: vec!["link".into(), JAPANESE.into()],
        };
        end(app, Task::Make, Outcome::Made(made), film(90.0));
    }),
    ("back, empty", |app| app.task = Task::Back),
    ("back, missing part", |app| {
        app.task = Task::Back;
        app.tools.ffmpeg = None;
    }),
    ("back, chosen, whole", |app| {
        app.task = Task::Back;
        choose_video(app, 1, film(1.0));
    }),
    ("back, chosen, singly, several volumes", |app| {
        app.task = Task::Back;
        choose_video(app, 2, volumes());
    }),
    ("back, not ours", |app| {
        app.task = Task::Back;
        choose_video(app, 1, Film::default());
        app.videos.peek = Some(Peek {
            trouble: Some((Reason::NotOurs, "no data".to_owned())),
            ..Peek::default()
        });
    }),
    ("back, running", |app| keep_working(app, Task::Back, Doing::Taking, film(50.0))),
    ("back, 5,000 files", |app| many_files(app, true)),
    ("back, 5,000 files, all read", |app| many_files(app, false)),
    ("back, done", |app| {
        let to = PathBuf::from(format!("D:/{LONG}"));
        let found = recovered(214, Vec::new());
        end(app, Task::Back, Outcome::Taken { found, to }, film(90.0));
    }),
    ("back, not everything", damaged_result),
    ("back, wrong password", |app| {
        end(app, Task::Back, failed(Reason::WrongKey, None), film(1.0));
    }),
    ("back, cut short", |app| {
        let left = Some("D:/pictures/summer");
        end(app, Task::Back, failed(Reason::CutShort, left), volumes());
    }),
    ("check, empty", |app| app.task = Task::Check),
    ("check, chosen", |app| {
        app.task = Task::Check;
        choose_video(app, 2, film(1.0));
        app.check.does_name = true;
        app.check.lock.lock = crate::form::Lock::KeyFile;
    }),
    ("check, running", |app| keep_working(app, Task::Check, Doing::Checking, volumes())),
    ("check, healthy", |app| {
        let outcome = Outcome::Checked { health: health(), report: None, video: None };
        end(app, Task::Check, outcome, film(90.0));
    }),
    ("check, not everything", |app| {
        let report = LossReport {
            text: String::new(),
            beyond_repair: 70,
            files: vec![LONG.to_owned(), JAPANESE.to_owned()],
            names_unread: None,
        };
        let outcome = Outcome::Checked { health: health(), report: Some(report), video: None };
        end(app, Task::Check, outcome, hurt_film());
    }),
    ("download, empty", |app| app.task = Task::Download),
    ("download, missing part", |app| {
        app.task = Task::Download;
        app.tools.yt_dlp = None;
    }),
    ("download, running", |app| {
        keep_working(app, Task::Download, Doing::Fetching, Film::default());
        app.job.as_mut().unwrap().cells = None;
    }),
    ("download, done", |app| {
        let video = Some(PathBuf::from("D:/videos/video.mp4"));
        let outcome = Outcome::Checked { health: health(), report: None, video };
        end(app, Task::Download, outcome, film(90.0));
    }),
    ("places, empty", |app| app.task = Task::Places),
    ("places, put, chosen", |app| choose_places(app, Way::Put)),
    ("places, put, no password", |app| {
        choose_places(app, Way::Put);
        app.places.has_no_password = true;
    }),
    ("places, back, found", |app| choose_places(app, Way::Back)),
    ("places, care, found", |app| choose_places(app, Way::Care)),
    ("places, running", |app| {
        choose_places(app, Way::Put);
        keep_working(app, Task::Places, Doing::Cutting, Film::default());
    }),
    ("places, scattered", |app| {
        choose_places(app, Way::Put);
        let paths = PLACES.iter().map(|place| PathBuf::from(place).join("a.share")).collect();
        let made = Scattered {
            head: share_head(0),
            files: 214,
            bytes: 913_000_000,
            paths,
            skipped: vec!["link".into()],
            together: Vec::new(),
        };
        end(app, Task::Places, Outcome::Scattered(made), Film::default());
    }),
    ("places, checked, hurt", |app| {
        choose_places(app, Way::Care);
        end(app, Task::Places, Outcome::Cared(hurt_places()), Film::default());
    }),
    ("places, mended in part", |app| {
        choose_places(app, Way::Care);
        let written = vec![(1, PathBuf::from(LONG))];
        let mended = Mended { written, without_place: vec![4], checked: hurt_places() };
        end(app, Task::Places, Outcome::Mended(mended), Film::default());
    }),
    ("keys, empty", |app| app.task = Task::Keys),
    ("keys, some", |app| {
        app.task = Task::Keys;
        app.kept = keys();
        app.keys.is_locked = true;
        app.keys.made = Some("home".to_owned());
        let dark = (0..137 * 137).map(|i| i % 3 == 0).collect();
        app.keys.code = Some(crate::gate::Code { name: "home".to_owned(), edge: 137, dark });
    }),
];

fn keys() -> Vec<Kept> {
    ["home", LONG, JAPANESE]
        .iter()
        .enumerate()
        .map(|(i, name)| Kept {
            name: (*name).to_owned(),
            private: (i != 1).then(|| PathBuf::from(format!("{i}.key"))),
            public: Some(PathBuf::from(format!("{i}.key.pub"))),
            is_locked: i == 2,
        })
        .collect()
}

#[test]
fn every_control_has_a_name_in_every_state_and_language() {
    for (state, setup) in STATES {
        for lang in [Lang::En, Lang::Vi] {
            let harness = window(vec2(1040.0, 700.0), 1.0, lang, setup);
            let mut roles = Vec::new();
            for node in harness.root().children_recursive() {
                let node = node.accesskit_node();
                let role = node.role();
                let name = node.label().or(node.value()).unwrap_or_default();
                assert!(
                    !SPOKEN.contains(&role) || !name.trim().is_empty(),
                    "{state}: {role:?} has no name"
                );
                roles.push((role, node.value().unwrap_or_default()));
            }
            let value_of = |role: Role| roles.iter().find(|r| r.0 == role).map(|r| r.1.as_str());
            assert!(value_of(Role::Image).is_some_and(|v| !v.is_empty()), "{state}: the frame");
            assert!(value_of(Role::Slider).is_some_and(|v| !v.is_empty()), "{state}: the strip");
            let is_running = harness.state().job.is_some() && !harness.state().is_asking;
            let progress = value_of(Role::ProgressIndicator);
            assert_eq!(progress.is_some_and(|v| !v.is_empty()), is_running, "{state}: progress");
        }
    }
}

#[test]
fn nothing_runs_out_of_the_window_at_any_size_in_either_language() {
    for (state, setup) in STATES {
        for lang in [Lang::En, Lang::Vi] {
            for (width, height) in SIZES {
                let harness = window(vec2(width, height), 1.0, lang, setup);
                let mut words = Vec::new();
                for node in harness.root().children_recursive() {
                    let access = node.accesskit_node();
                    let Some(rect) = access.bounding_box() else { continue };
                    let name = access.label().or(access.value()).unwrap_or_default();
                    assert!(
                        rect.x0 >= -1.0 && rect.x1 <= f64::from(width) + 1.0,
                        "{state}, {lang:?}, {width}: {name} from {} to {}",
                        rect.x0,
                        rect.x1
                    );
                    if access.role() == Role::Tab {
                        words.push((rect, name));
                    }
                }
                assert_eq!(words.len(), TASKS.len(), "{state}");
                for pair in words.windows(2) {
                    assert!(pair[0].0.x1 <= pair[1].0.x0, "{state}: {} is covered", pair[1].1);
                }
            }
        }
    }
}

#[test]
fn a_window_that_nobody_touches_asks_for_no_new_picture() {
    for (state, setup) in STATES {
        let harness = window(vec2(1040.0, 700.0), 1.0, Lang::En, setup);
        if harness.state().job.is_some() {
            continue;
        }
        let output = harness.output().viewport_output.values().next().unwrap();
        assert_eq!(output.repaint_delay, std::time::Duration::MAX, "{state}");
    }
}

#[test]
fn the_window_draws_at_twice_the_scale_and_at_its_smallest() {
    for (_, setup) in STATES {
        window(vec2(720.0, 540.0), 2.0, Lang::Vi, setup);
        window(vec2(520.0, 350.0), 2.0, Lang::En, setup);
    }
}

#[test]
fn a_list_of_five_thousand_files_is_ticked_with_the_keyboard() {
    let mut harness = window(vec2(1040.0, 700.0), 1.0, Lang::En, |app| many_files(app, true));
    let all = harness.state().back.list.as_ref().unwrap().chosen().0;
    assert_eq!(all, 5002);
    harness.get_by_label("All files").focus();
    harness.run_steps(2);
    harness.key_press(Key::Space);
    harness.run_steps(2);
    assert_eq!(harness.state().back.list.as_ref().unwrap().chosen().0, 0);
    assert!(harness.query_by_label("Tick at least one file.").is_some());
    harness.get_by_label("album").click();
    harness.run_steps(2);
    assert_eq!(harness.state().back.list.as_ref().unwrap().chosen().0, 5000);
    assert!(harness.query_by_label_contains("Get 5,000 files").is_some());
    harness.get_by_label("album").focus();
    harness.run_steps(2);
    let press = |harness: &mut Harness<'_, App>, key| {
        harness.key_press(key);
        harness.run_steps(4);
    };
    for _ in 0..30 {
        press(&mut harness, Key::ArrowDown);
    }
    assert!(harness.get_by_label("album/0029.jpg, 28.3 KB").is_focused());
    press(&mut harness, Key::End);
    assert!(harness.get_by_label_contains(JAPANESE).is_focused());
    press(&mut harness, Key::ArrowUp);
    press(&mut harness, Key::Space);
    assert_eq!(harness.state().back.list.as_ref().unwrap().chosen().0, 4999);
}

#[test]
fn the_strip_tells_with_the_arrow_keys_what_lies_where() {
    let mut harness = window(vec2(1040.0, 700.0), 1.0, Lang::En, damaged_result);
    let said = |harness: &Harness<'_, App>| {
        harness.get_by_role(Role::Slider).accesskit_node().value().unwrap_or_default()
    };
    assert_eq!(said(&harness), "1:30 of video.");
    harness.get_by_role(Role::Slider).focus();
    harness.run_steps(2);
    harness.key_press(Key::ArrowRight);
    harness.run_steps(2);
    assert_eq!(said(&harness), "0:00 \u{2013} 0:02: read. Here lies album/a.jpg.");
    let mut all = String::new();
    for _ in 0..40 {
        harness.key_press(Key::ArrowRight);
        harness.run_steps(2);
        all += &said(&harness);
    }
    assert!(all.contains("damaged and rebuilt") && all.contains("70 frames lost"), "{all}");
    assert!(all.contains(JAPANESE));
    assert!(harness.get_by_role(Role::Slider).is_focused());
}

#[test]
fn closing_during_a_job_asks_once_and_then_stops_it() {
    let mut harness = window(vec2(1040.0, 700.0), 1.0, Lang::En, |app| {
        keep_working(app, Task::Make, Doing::Making, film(30.0));
    });
    let close = |harness: &mut Harness<'_, App>| {
        let id = harness.input().viewport_id;
        let events = &mut harness.input_mut().viewports.entry(id).or_default().events;
        events.push(ViewportEvent::Close);
        harness.step();
        harness.input_mut().viewports.entry(id).or_default().events.clear();
        harness.run_steps(2);
    };
    close(&mut harness);
    assert!(harness.query_by_label("Stop the job and close?").is_some());
    assert!(!harness.state().job.as_ref().unwrap().is_stopping);
    harness.get_by_label("Keep working").click();
    harness.run_steps(2);
    assert!(harness.query_by_label("Stop the job and close?").is_none());
    close(&mut harness);
    harness.get_by_label("Stop and close").click();
    harness.run_steps(2);
    let job = harness.state().job.as_ref().unwrap();
    assert!(job.is_stopping && job.meters.iter().all(|m| m.is_cancelled()));
}

#[test]
fn a_minimised_window_still_asks_and_still_notices_the_end_of_a_job() {
    let ctx = Context::default();
    let mut app = App::with(&ctx, all_tools, None, Lang::En);
    let send = work(&mut app, Task::Make, Doing::Making, film(30.0));
    let mut input = RawInput::default();
    let hidden = input.viewports.entry(input.viewport_id).or_default();
    hidden.minimized = Some(true);
    hidden.events.push(ViewportEvent::Close);
    let told = ctx.run_logic(&input, |ctx| app.think(ctx));
    let commands = &told.viewport_commands[&input.viewport_id];
    for expected in [ViewportCommand::CancelClose, ViewportCommand::Minimized(false)] {
        assert!(commands.contains(&expected), "{commands:?}");
    }
    assert!(app.is_asking && !app.job.as_ref().unwrap().is_stopping);
    input.viewports.entry(input.viewport_id).or_default().events.clear();
    send.send(Outcome::Stopped).unwrap();
    let _ = ctx.run_logic(&input, |ctx| app.think(ctx));
    assert!(app.job.is_none() && app.done.is_some() && !app.is_asking);
}

#[test]
fn the_language_and_the_motion_are_switched_in_the_window() {
    let mut harness = window(vec2(720.0, 540.0), 1.0, Lang::En, |_| {});
    harness.get_by_label("Tiếng Việt").click();
    harness.run_steps(2);
    assert!(harness.query_by_role_and_label(Role::Tab, "Tạo video").is_some());
    harness.get_by_label("Ít chuyển động").click();
    harness.run_steps(2);
    assert!(harness.state().is_still);
}

#[test]
fn every_control_is_reached_with_the_tab_key() {
    for (state, setup) in STATES {
        if state.contains("5,000") {
            continue;
        }
        let mut harness = window(vec2(1040.0, 700.0), 1.0, Lang::En, setup);
        let names = |harness: &Harness<'_, App>, only_focused: bool| {
            let mut names = Vec::new();
            for node in harness.root().children_recursive() {
                let is_control = CONTROLS.contains(&node.accesskit_node().role());
                let access = node.accesskit_node();
                let is_strip = access.role() == Role::Slider && access.description().is_none();
                let is_met = !only_focused || node.is_focused();
                if is_control && is_met && !access.is_disabled() && !is_strip {
                    names.push(access.label().unwrap_or_default());
                }
            }
            names
        };
        let mut waiting = names(&harness, false);
        for _ in 0..waiting.len() + 3 {
            harness.key_press(Key::Tab);
            harness.run_steps(2);
            for reached in names(&harness, true) {
                waiting.retain(|name| *name != reached);
            }
        }
        assert_eq!(waiting, [""; 0], "{state}");
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pellicula-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait(harness: &mut Harness<'_, App>, what: &str, until: fn(&App) -> bool) {
    let started = Instant::now();
    while !until(harness.state()) {
        assert!(started.elapsed().as_secs() < 240, "{what} did not happen");
        std::thread::sleep(std::time::Duration::from_millis(30));
        harness.step();
    }
    harness.run_steps(3);
}

fn has_ffmpeg() -> bool {
    let is_there = crate::app::find_tools().ffmpeg.is_some();
    let is_required = std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_some();
    assert!(is_there || !is_required, "FFmpeg is required");
    is_there
}

fn says(harness: &Harness<'_, App>, text: &str) {
    let outcome = harness.state().done.as_ref().map(|done| &done.outcome);
    assert!(harness.query_by_label(text).is_some(), "{text}: {outcome:?}");
}

fn write_in(harness: &mut Harness<'_, App>, label: &str, text: &str) {
    harness.get_by_role_and_label(Role::PasswordInput, label).focus();
    harness.run_steps(2);
    harness.get_by_role_and_label(Role::PasswordInput, label).type_text(text);
    harness.run_steps(2);
}

fn press(harness: &mut Harness<'_, App>, label: &str) {
    harness.get_by_label(label).scroll_to_me();
    harness.run_steps(2);
    harness.get_by_label(label).click();
    harness.run_steps(2);
}

#[test]
fn single_files_come_back_through_the_window_from_a_video_made_for_it() {
    go_through_the_window(2);
}

#[test]
fn single_files_come_back_through_the_window_from_any_other_video_too() {
    go_through_the_window(1);
}

fn go_through_the_window(format: u8) {
    if !has_ffmpeg() {
        return;
    }
    pellicula::sandbox::set_mode(pellicula::sandbox::Mode::Off);
    let dir = Scratch::new(&format!("window-{format}"));
    let album = dir.0.join("album");
    fs::create_dir_all(album.join("sub")).unwrap();
    let bytes: Vec<u8> =
        (0..300_000_u32).map(|i| i.wrapping_mul(2_654_435_761).to_be_bytes()[0]).collect();
    fs::write(album.join("one.bin"), &bytes).unwrap();
    fs::write(album.join("sub/two.txt"), "two").unwrap();

    let mut harness = window(vec2(1040.0, 1400.0), 1.0, Lang::En, |app| {
        app.tools = crate::app::find_tools();
    });
    let ctx = harness.ctx.clone();
    harness.state_mut().choose_input(&ctx, album.clone());
    wait(&mut harness, "counting", |app| app.make.known.is_some());
    write_in(&mut harness, "Password", "pw");
    write_in(&mut harness, "Password again", "pw");
    if format == 2 {
        press(&mut harness, "Single files can be taken out later");
    }
    press(&mut harness, "Make the video");
    wait(&mut harness, "making", |app| app.job.is_none());
    says(&harness, "The video is ready");
    let done = harness.state().done.as_ref().unwrap();
    assert!(done.cells.is_some() && done.film.seconds() > 1.0);
    assert_eq!(harness.state().make.lock.password, "");

    press(&mut harness, "Get files back");
    wait(&mut harness, "looking", |app| app.videos.peek.is_some());
    assert_eq!(harness.state().videos.peek.as_ref().unwrap().format, Some(format));
    let unnamed = dir.0.join("album.mp4.partial");
    fs::copy(&harness.state().videos.paths[0], &unnamed).unwrap();
    let peek = crate::jobs::look(&crate::app::find_tools(), &[unnamed], &Meter::with_window());
    assert_eq!(peek.format, Some(format), "{:?}", peek.trouble);
    write_in(&mut harness, "Password", "pw");
    press(&mut harness, "Show the files");
    wait(&mut harness, "listing", |app| app.job.is_none());
    press(&mut harness, "album/one.bin, 292.9 KB");
    press(&mut harness, "Get 1 file, 3 B");
    wait(&mut harness, "taking", |app| app.job.is_none());
    says(&harness, "The file is back");
    let back = PathBuf::from(harness.state().back.to.clone());
    assert_ne!(back, album);
    let two = [back.join("sub/two.txt"), back.join("album/sub/two.txt")];
    assert!(two.iter().any(|path| fs::read(path).is_ok_and(|b| b == b"two")));
    let one = [back.join("one.bin"), back.join("album/one.bin")];
    assert!(!one.iter().any(|path| path.exists()));

    press(&mut harness, "Check a video");
    harness.state_mut().done = None;
    press(&mut harness, "Check the video");
    wait(&mut harness, "checking", |app| app.job.is_none());
    says(&harness, "Every file can come back");
}

#[test]
fn files_go_over_places_and_come_back_and_are_mended_through_the_window() {
    let dir = Scratch::new("window-places");
    let album = dir.0.join("album");
    fs::create_dir_all(&album).unwrap();
    fs::write(album.join("two.txt"), "two").unwrap();
    let places: Vec<PathBuf> = ["one", "two", "three"].iter().map(|n| dir.0.join(n)).collect();
    for place in &places {
        fs::create_dir_all(place).unwrap();
    }
    let mut harness = window(vec2(1040.0, 1400.0), 1.0, Lang::En, |_| {});
    let ctx = harness.ctx.clone();
    press(&mut harness, "Many places");
    let mut dropped = vec![album.clone()];
    dropped.extend(places.iter().cloned());
    harness.state_mut().drop_on_places(&ctx, dropped);
    wait(&mut harness, "counting", |app| app.places.known.is_some());
    write_in(&mut harness, "Password", "pw");
    write_in(&mut harness, "Password again", "pw");
    press(&mut harness, "Cut it over the places");
    wait(&mut harness, "cutting", |app| app.job.is_none());
    says(&harness, "It lies in every place");
    assert_eq!(harness.state().places.lock.password, "");

    let share = fs::read_dir(&places[1]).unwrap().next().unwrap().unwrap().path();
    let whole = fs::read(&share).unwrap();
    fs::remove_file(&share).unwrap();
    press(&mut harness, "Do another");
    press(&mut harness, "Bring back");
    harness.state_mut().add_places(&ctx, Vec::new());
    wait(&mut harness, "looking", |app| app.places.looking.is_none());
    let to = dir.0.join("back");
    harness.state_mut().places.to = to.to_string_lossy().into_owned();
    write_in(&mut harness, "Password", "pw");
    press(&mut harness, "Get all files");
    wait(&mut harness, "bringing back", |app| app.job.is_none());
    says(&harness, "The file is back");
    let files = [to.join("two.txt"), to.join("album/two.txt")];
    assert!(files.iter().any(|path| fs::read(path).is_ok_and(|b| b == b"two")));

    press(&mut harness, "Do another");
    press(&mut harness, "Look after");
    press(&mut harness, "Check every byte");
    wait(&mut harness, "checking", |app| app.job.is_none());
    says(&harness, "Some places are not whole, and nothing is lost");
    press(&mut harness, "Mend");
    wait(&mut harness, "mending", |app| app.job.is_none());
    says(&harness, "One part is whole again");
    assert_eq!(fs::read(&share).unwrap(), whole);
}

#[test]
fn a_stopped_job_leaves_nothing_behind() {
    if !has_ffmpeg() {
        return;
    }
    pellicula::sandbox::set_mode(pellicula::sandbox::Mode::Off);
    let dir = Scratch::new("stop");
    let input = dir.0.join("big.bin");
    let mut state = 88_172_645_463_325_252_u64;
    let bytes = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    });
    fs::write(&input, bytes.take(3_000_000).flatten().collect::<Vec<u8>>()).unwrap();
    let mut harness = window(vec2(1040.0, 1400.0), 1.0, Lang::En, |app| {
        app.tools = crate::app::find_tools();
        app.make.speed = pellicula::ops::Preset::Safe;
    });
    let ctx = harness.ctx.clone();
    harness.state_mut().choose_input(&ctx, input.clone());
    write_in(&mut harness, "Password", "pw");
    write_in(&mut harness, "Password again", "pw");
    press(&mut harness, "Make the video");
    wait(&mut harness, "the first frame", |app| {
        app.done.is_some() || app.job.as_ref().is_some_and(|job| job.cells.is_some())
    });
    let ended = harness.state().done.as_ref().map(|done| &done.outcome);
    assert!(ended.is_none(), "{ended:?}");
    press(&mut harness, "Stop");
    wait(&mut harness, "stopping", |app| app.job.is_none());
    says(&harness, "Stopped");
    let left: Vec<_> = fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(left, [input]);
}
