use eframe::egui::{
    self, EventFilter, Key, Rect, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo,
    accesskit::Role, pos2, vec2,
};
use pellicula::film::{Film, Place, Reel};

use crate::look::{ACCENT, INK, INK_STEP, LIGHT, span, whole};
use crate::texts::Stretch;

const WIDTH: f32 = 26.0;
const GAP: f32 = 4.0;
const BETWEEN: f32 = 14.0;
const HOLE: f32 = 4.0;
const NOTCH: f32 = 8.0;
pub(crate) const HEIGHT: f32 = 58.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Small {
    pub(crate) reel: usize,
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) is_missing: bool,
}

impl Small {
    pub(crate) fn places(&self) -> (Place, Place) {
        let at = |seconds| Place { reel: self.reel, seconds };
        (at(self.from), at(self.to))
    }
}

#[derive(Default)]
pub(crate) struct Strip {
    chosen: Option<usize>,
}

#[allow(clippy::as_conversions, clippy::cast_precision_loss)]
fn parts_of(count: usize) -> f64 {
    count as f64
}

#[allow(clippy::as_conversions, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn up(value: f64) -> usize {
    value.clamp(0.0, 1e6).ceil() as usize
}

pub(crate) fn cut(film: &Film, expected: f64, room: usize) -> Vec<Small> {
    let all = film.seconds().max(expected);
    let spare = room.saturating_sub(film.reels.len().saturating_sub(1)).max(1);
    let each = (all / parts_of(spare)).max(1.0 / 60.0);
    let mut small = Vec::new();
    for (index, reel) in film.reels.iter().enumerate() {
        if reel.is_missing() {
            small.push(Small { reel: index, from: 0.0, to: 0.0, is_missing: true });
            continue;
        }
        let count = up(reel.seconds / each - 0.001).max(1);
        for i in 0..count {
            small.push(Small {
                reel: index,
                from: parts_of(i) * each,
                to: (parts_of(i + 1) * each).min(reel.seconds),
                is_missing: false,
            });
        }
    }
    small
}

pub(crate) fn state(reel: &Reel, small: &Small) -> (Stretch, f32) {
    if small.is_missing {
        return (Stretch::Missing, 0.0);
    }
    let (from, to) = (small.from, small.to);
    let hurt = || reel.damage.iter().filter(|d| d.from < to && d.to > from);
    let lost: u64 = hurt().map(|d| d.lost).sum();
    if lost > 0 {
        return (Stretch::Lost(lost), 1.0);
    }
    let rebuilt: u64 = hurt().map(|d| d.rebuilt).sum();
    if rebuilt > 0 {
        return (Stretch::Rebuilt(rebuilt), 1.0);
    }
    let length = (to - from).max(1e-9);
    let read: f64 = reel.read.iter().map(|s| (s.to.min(to) - s.from.max(from)).max(0.0)).sum();
    match share(read / length) {
        read if read > 0.95 => (Stretch::Read, 1.0),
        read if read > 0.01 => (Stretch::Partly, read),
        _ => (Stretch::Unread, 0.0),
    }
}

#[allow(clippy::as_conversions, clippy::cast_possible_truncation)]
fn share(value: f64) -> f32 {
    value.clamp(0.0, 1.0) as f32
}

fn lay_out(small: &[Small], left: f32, width: f32) -> Vec<f32> {
    let mut at = left;
    let mut last = 0;
    small
        .iter()
        .map(|s| {
            if s.reel != last {
                at += BETWEEN - GAP;
                last = s.reel;
            }
            let here = at;
            at += width + GAP;
            here
        })
        .collect()
}

pub(crate) struct Said<'a> {
    pub(crate) name: &'a str,
    pub(crate) help: &'a str,
    pub(crate) empty: &'a str,
}

impl Strip {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        film: &Film,
        expected: f64,
        said: &Said<'_>,
        describe: impl Fn(&Small, &Stretch) -> String,
    ) -> Option<String> {
        let width = ui.available_width();
        let sense = if film.reels.is_empty() { Sense::hover() } else { Sense::click() };
        let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), sense);
        let gaps = span(film.reels.len().saturating_sub(1)) * (BETWEEN - GAP);
        let room = whole((width - gaps + GAP) / (WIDTH + GAP)).max(1);
        let small = cut(film, expected, room);
        let tight = small.len() > room;
        let each = if tight { ((width - gaps) / span(small.len()) - GAP).max(1.0) } else { WIDTH };
        let left = lay_out(&small, rect.left(), each);
        perforate(ui, rect);
        for (s, &x) in small.iter().zip(&left) {
            let frame = Rect::from_min_size(pos2(x, rect.top() + 11.0), vec2(each, HEIGHT - 22.0));
            if let Some(reel) = film.reels.get(s.reel) {
                paint(ui, frame, &state(reel, s));
            }
        }
        self.keys(ui, &response, small.len());
        let pointed = response.hover_pos().and_then(|p| {
            left.iter().rposition(|&x| x <= p.x).filter(|&i| p.x <= left[i] + each + GAP)
        });
        if response.clicked() {
            self.chosen = pointed;
            response.request_focus();
        }
        if !response.has_focus() {
            self.chosen = None;
        }
        let shown = pointed.or(self.chosen).filter(|&i| i < small.len());
        if let Some(i) = shown {
            let frame =
                Rect::from_min_size(pos2(left[i], rect.top() + 11.0), vec2(each, HEIGHT - 22.0));
            let stroke = Stroke::new(2.0, LIGHT);
            ui.painter().rect_stroke(frame.expand(2.0), 0.0, stroke, StrokeKind::Outside);
        }
        if response.has_focus() && self.chosen.is_none() {
            let stroke = Stroke::new(2.0, LIGHT);
            ui.painter().rect_stroke(rect.shrink(1.0), 0.0, stroke, StrokeKind::Inside);
        }
        let text = shown.and_then(|i| small.get(i)).and_then(|s| {
            let reel = film.reels.get(s.reel)?;
            Some(describe(s, &state(reel, s).0))
        });
        let value = text.clone().unwrap_or_else(|| said.empty.to_owned());
        response.widget_info(|| WidgetInfo::labeled(Role::Slider, true, said.name));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_value(value);
            if !film.reels.is_empty() {
                node.set_description(said.help);
            }
        });
        text
    }

    fn keys(&mut self, ui: &Ui, response: &egui::Response, count: usize) {
        if !response.has_focus() || count == 0 {
            return;
        }
        let filter = EventFilter { horizontal_arrows: true, ..EventFilter::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        let last = count - 1;
        let here = self.chosen.map(|i| i.min(last));
        ui.input(|i| {
            if i.key_pressed(Key::ArrowRight) {
                self.chosen = Some(here.map_or(0, |at| (at + 1).min(last)));
            }
            if i.key_pressed(Key::ArrowLeft) {
                self.chosen = Some(here.map_or(last, |at| at.saturating_sub(1)));
            }
            if i.key_pressed(Key::Home) {
                self.chosen = Some(0);
            }
            if i.key_pressed(Key::End) {
                self.chosen = Some(last);
            }
        });
    }
}

fn perforate(ui: &Ui, rect: Rect) {
    let step = 15.0;
    let count = whole(rect.width() / step);
    for i in 0..count {
        let x = rect.left() + span(i) * step + (step - HOLE) / 2.0;
        for y in [rect.top() + 2.0, rect.bottom() - 2.0 - HOLE] {
            let hole = Rect::from_min_size(pos2(x, y), vec2(HOLE * 1.6, HOLE));
            ui.painter().rect_filled(hole, 0.0, INK_STEP);
        }
    }
}

fn paint(ui: &Ui, frame: Rect, (state, share): &(Stretch, f32)) {
    let painter = ui.painter();
    match state {
        Stretch::Missing => {}
        Stretch::Unread => {
            painter.rect_filled(frame, 0.0, INK_STEP);
        }
        Stretch::Partly => {
            painter.rect_filled(frame, 0.0, INK_STEP);
            let part = frame.with_max_x(frame.left() + frame.width() * share);
            painter.rect_filled(part, 0.0, LIGHT);
        }
        Stretch::Read => {
            painter.rect_filled(frame, 0.0, LIGHT);
        }
        Stretch::Rebuilt(_) => {
            let notch = NOTCH.min(frame.width() / 2.0);
            painter.rect_filled(frame.with_max_x(frame.right() - notch), 0.0, ACCENT);
            painter.rect_filled(frame.with_min_y(frame.top() + notch), 0.0, ACCENT);
        }
        Stretch::Lost(_) => {
            let slant = (frame.width() * 0.5).min(12.0);
            let middle = frame.center();
            let open = 3.0;
            let points = |points: Vec<egui::Pos2>| {
                Shape::convex_polygon(points, INK_STEP, Stroke::new(1.0, LIGHT))
            };
            painter.add(points(vec![
                frame.left_top(),
                pos2(middle.x + slant - open, frame.top()),
                pos2(middle.x - slant - open, frame.bottom()),
                frame.left_bottom(),
            ]));
            painter.add(points(vec![
                pos2(middle.x + slant + open, frame.top()),
                frame.right_top(),
                frame.right_bottom(),
                pos2(middle.x - slant + open, frame.bottom()),
            ]));
        }
    }
}

pub(crate) fn legend(ui: &mut Ui, is_lost: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
    let state = if is_lost { Stretch::Lost(1) } else { Stretch::Rebuilt(1) };
    ui.painter().rect_filled(rect, 0.0, INK);
    paint(ui, rect, &(state, 1.0));
}

#[cfg(test)]
mod tests {
    use pellicula::film::{Damage, Stretch as Seen};

    use super::*;

    fn reel(seconds: f64) -> Reel {
        Reel { path: Some("a".into()), seconds, ..Reel::default() }
    }

    #[test]
    fn the_film_is_cut_into_as_many_small_frames_as_fit() {
        let film = Film { reels: vec![reel(60.0), Reel::default(), reel(30.0)], files: Vec::new() };
        let small = cut(&film, 0.0, 33);
        assert!(small.len() <= 33 && small.len() >= 30, "{}", small.len());
        assert_eq!(small.iter().filter(|s| s.is_missing).count(), 1);
        let ends: Vec<f64> = small.iter().filter(|s| s.reel == 2).map(|s| s.to).collect();
        assert!((ends.last().unwrap() - 30.0).abs() < 1e-9);
        assert_eq!(cut(&Film::default(), 10.0, 30), []);
    }

    #[test]
    fn a_film_being_written_grows_without_changing_its_scale() {
        let of = |seconds| Film { reels: vec![reel(seconds)], files: Vec::new() };
        let (early, late) = (cut(&of(10.0), 100.0, 31), cut(&of(90.0), 100.0, 31));
        assert!(early.len() < late.len());
        assert_eq!(early[0], late[0]);
    }

    #[test]
    fn a_loss_is_shown_before_a_repair_and_a_repair_before_what_was_read() {
        let mut reel = reel(10.0);
        reel.read = vec![Seen { from: 0.0, to: 5.0 }];
        let small = |from, to| Small { reel: 0, from, to, is_missing: false };
        let is = |reel: &Reel, s: Small| state(reel, &s).0;
        assert!(matches!(is(&reel, small(0.0, 2.0)), Stretch::Read));
        assert!(matches!(is(&reel, small(4.0, 6.0)), Stretch::Partly));
        assert!(matches!(is(&reel, small(6.0, 8.0)), Stretch::Unread));
        reel.damage = vec![Damage { from: 1.0, to: 1.5, rebuilt: 2, lost: 0 }];
        assert!(matches!(is(&reel, small(0.0, 2.0)), Stretch::Rebuilt(2)));
        reel.damage.push(Damage { from: 1.8, to: 1.9, rebuilt: 0, lost: 1 });
        assert!(matches!(is(&reel, small(0.0, 2.0)), Stretch::Lost(1)));
    }
}
