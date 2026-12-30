use std::path::PathBuf;

use eframe::egui::{
    self, Color32, Galley, Margin, Rect, Response, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
    WidgetInfo,
    accesskit::{Live, Role, Toggled},
    epaint::text::{LayoutJob, TextWrapping},
    pos2, vec2,
};
use std::sync::Arc;

use crate::look::{ACCENT, INK, LARGE, LIGHT, LIGHT_STEP, SMALL, TEXT, plain, strong};

const NOTCH: f32 = 14.0;
const RING: f32 = 2.0;
const MARK: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ground {
    Light,
    Dark,
}

impl Ground {
    fn ink(self) -> Color32 {
        if self == Self::Light { INK } else { LIGHT }
    }
}

fn is_reached(response: &Response) -> bool {
    response.has_focus()
        && response.ctx.input(|i| i.focused)
        && response.ctx.memory(|m| m.focused() == Some(response.id))
}

pub(crate) fn ring(ui: &Ui, response: &Response, color: Color32) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if is_reached(response) {
        ui.painter().rect_stroke(
            response.rect.expand(1.0),
            0.0,
            Stroke::new(RING, color),
            StrokeKind::Outside,
        );
    }
}

fn touch(ui: &mut Ui, size: Vec2, kind: &str, key: &str) -> (Rect, Response) {
    let (_, rect) = ui.allocate_space(size);
    let id = ui.scope_id().with((kind, key));
    (rect, ui.interact(rect, id, Sense::click()))
}

fn describe(
    ui: &Ui,
    response: &Response,
    role: Role,
    name: &str,
    state: Option<(Option<bool>, bool)>,
) {
    let enabled = ui.is_enabled();
    response.widget_info(|| match state {
        Some((Some(on), _)) => WidgetInfo::selected(role, enabled, on, name),
        _ => WidgetInfo::labeled(role, enabled, name),
    });
    if let Some((None, _)) = state {
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_toggled(Toggled::Mixed));
    }
}

fn lay(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32) -> Arc<Galley> {
    ui.painter().layout(text.to_owned(), font, color, width)
}

fn one_line(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

pub(crate) fn title(ui: &mut Ui, text: &str) -> Response {
    say(ui, text, strong(TEXT), Ground::Light, Role::Label)
}

pub(crate) fn line(ui: &mut Ui, text: &str) -> Response {
    say(ui, text, plain(TEXT), Ground::Light, Role::Label)
}

pub(crate) fn note(ui: &mut Ui, text: &str) -> Response {
    say(ui, text, plain(SMALL), Ground::Light, Role::Label)
}

pub(crate) fn say(
    ui: &mut Ui,
    text: &str,
    font: egui::FontId,
    ground: Ground,
    role: Role,
) -> Response {
    let galley = lay(ui, text, font, ground.ink(), ui.available_width());
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(role, true, text));
    ui.painter().galley(rect.min, galley, ground.ink());
    response
}

pub(crate) fn main_button(ui: &mut Ui, text: &str, is_still: bool) -> Response {
    let enabled = ui.is_enabled();
    let width = ui.available_width();
    let room = width - 22.0 - 2.0 * NOTCH - 12.0;
    let galley = lay(ui, text, strong(TEXT), INK, room);
    let size = vec2(
        (galley.size().x + 22.0 + 2.0 * NOTCH + 12.0).clamp(180.0_f32.min(width), width),
        galley.size().y + 30.0,
    );
    let (rect, response) = touch(ui, size, "main", "");
    describe(ui, &response, Role::Button, text, None);
    let is_met = enabled && (response.hovered() || response.has_focus());
    let time = if is_still { 0.0 } else { 0.16 };
    let met = ui.ctx().animate_bool_with_time(response.id.with("square"), is_met, time);
    let fill = if enabled { ACCENT } else { LIGHT_STEP };
    let notch = Rect::from_min_size(pos2(rect.right() - NOTCH, rect.top()), Vec2::splat(NOTCH));
    let painter = ui.painter();
    painter.rect_filled(Rect::from_min_max(rect.min, pos2(notch.left(), rect.bottom())), 0.0, fill);
    painter.rect_filled(
        Rect::from_min_max(pos2(notch.left(), notch.bottom()), rect.max),
        0.0,
        fill,
    );
    if met > 0.0 {
        let filled = NOTCH * met;
        let square = Rect::from_min_max(
            pos2(notch.right() - filled, notch.top()),
            pos2(notch.right(), notch.top() + filled),
        );
        painter.rect_filled(square, 0.0, INK);
    }
    let at = pos2(rect.left() + 22.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(at, galley, INK);
    ring(ui, &response, INK);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn button(ui: &mut Ui, text: &str) -> Response {
    let galley = lay(ui, text, plain(TEXT), INK, ui.available_width() - 24.0);
    let size = galley.size() + vec2(24.0, 14.0);
    let (rect, response) = touch(ui, size, "button", text);
    describe(ui, &response, Role::Button, text, None);
    let is_met = ui.is_enabled() && response.hovered();
    let (fill, ink) = if is_met { (INK, LIGHT) } else { (LIGHT_STEP, INK) };
    ui.painter().rect_filled(rect, 0.0, fill);
    ui.painter().galley_with_override_text_color(rect.min + vec2(12.0, 7.0), galley, ink);
    ring(ui, &response, INK);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn word(ui: &mut Ui, text: &str, is_chosen: bool) -> Response {
    let font = if is_chosen { strong(TEXT) } else { plain(TEXT) };
    let widest = lay(ui, text, strong(TEXT), INK, f32::INFINITY).size();
    let galley = lay(ui, text, font, INK, f32::INFINITY);
    let size = vec2(widest.x + 8.0, 44.0);
    let (rect, response) = touch(ui, size, "word", text);
    describe(ui, &response, Role::Tab, text, Some((Some(is_chosen), true)));
    let at = pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0);
    let under = Rect::from_min_max(pos2(rect.left() + 4.0, rect.bottom() - 4.0), rect.max);
    let under = under.with_max_x(rect.right() - 4.0);
    if is_chosen {
        ui.painter().rect_filled(under, 0.0, INK);
    } else if ui.is_enabled() && response.hovered() {
        ui.painter().rect_filled(under, 0.0, LIGHT_STEP);
    }
    ui.painter().galley(at, galley, INK);
    if is_reached(&response) {
        ui.painter().rect_stroke(rect, 0.0, Stroke::new(RING, INK), StrokeKind::Inside);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn small_word(ui: &mut Ui, key: &str, text: &str, ground: Ground) -> Response {
    let galley = lay(ui, text, plain(SMALL), ground.ink(), f32::INFINITY);
    let (rect, response) = touch(ui, galley.size() + vec2(0.0, 8.0), "small", key);
    describe(ui, &response, Role::Button, text, None);
    let base = rect.bottom() - 3.0;
    let thick = if response.hovered() { 2.0 } else { 1.0 };
    ui.painter().hline(rect.x_range(), base, Stroke::new(thick, ground.ink()));
    ui.painter().galley(rect.min + vec2(0.0, 4.0), galley, ground.ink());
    ring(ui, &response, ground.ink());
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Tick,
    Choice,
}

pub(crate) struct Marked<'a> {
    pub(crate) mark: Mark,
    pub(crate) state: Option<bool>,
    pub(crate) text: &'a str,
    pub(crate) ground: Ground,
    pub(crate) font: egui::FontId,
}

pub(crate) fn marked(ui: &mut Ui, what: Marked<'_>) -> Response {
    let Marked { mark, state, text, ground, font } = what;
    let (ink, paper) = (ground.ink(), if ground == Ground::Light { LIGHT } else { INK });
    let galley = lay(ui, text, font, ink, ui.available_width() - MARK - 8.0);
    let size = vec2(galley.size().x + MARK + 8.0, galley.size().y.max(MARK) + 6.0);
    let (rect, response) = touch(ui, size, "mark", text);
    let role = if mark == Mark::Tick { Role::CheckBox } else { Role::RadioButton };
    describe(ui, &response, role, text, Some((state, true)));
    let square = Rect::from_min_size(pos2(rect.left(), rect.top() + 3.0), Vec2::splat(MARK));
    paint_mark(ui, square, mark, state, ink, paper);
    ui.painter().galley(pos2(square.right() + 8.0, rect.top() + 3.0), galley, ink);
    ring(ui, &response, ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn paint_mark(
    ui: &Ui,
    square: Rect,
    mark: Mark,
    state: Option<bool>,
    ink: Color32,
    paper: Color32,
) {
    let painter = ui.painter();
    painter.rect_stroke(square, 0.0, Stroke::new(2.0, ink), StrokeKind::Inside);
    match (mark, state) {
        (_, Some(false)) => {}
        (Mark::Choice, _) => {
            painter.rect_filled(square.shrink(4.0), 0.0, ink);
        }
        (Mark::Tick, None) => {
            painter.rect_filled(square.shrink2(vec2(4.0, 6.5)), 0.0, ink);
        }
        (Mark::Tick, Some(true)) => {
            painter.rect_filled(square, 0.0, ink);
            let stroke = Stroke::new(2.0, paper);
            let at = |x: f32, y: f32| square.min + vec2(x, y);
            painter.line_segment([at(3.5, 8.0), at(6.7, 11.4)], stroke);
            painter.line_segment([at(6.7, 11.4), at(12.5, 4.4)], stroke);
        }
    }
}

pub(crate) fn tick(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let response = marked(
        ui,
        Marked {
            mark: Mark::Tick,
            state: Some(*on),
            text,
            ground: Ground::Light,
            font: plain(TEXT),
        },
    );
    if response.clicked() {
        *on = !*on;
    }
    response
}

pub(crate) fn choice<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        for (option, text) in options {
            let response = marked(
                ui,
                Marked {
                    mark: Mark::Choice,
                    state: Some(value == option),
                    text,
                    ground: Ground::Light,
                    font: plain(TEXT),
                },
            );
            if response.clicked() {
                *value = *option;
            }
        }
    });
}

pub(crate) fn field(ui: &mut Ui, name: &str, text: &mut String, is_secret: bool) -> Response {
    let label = title(ui, name);
    let width = ui.available_width();
    entry(ui, name, text, is_secret, width).labelled_by(label.id)
}

pub(crate) fn two_fields(ui: &mut Ui, names: (&str, &str), texts: (&mut String, &mut String)) {
    let gap = 12.0;
    let width = (ui.available_width() - gap) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (name, text) in [(names.0, texts.0), (names.1, texts.1)] {
            ui.vertical(|ui| {
                ui.set_width(width);
                field(ui, name, text, true);
            });
        }
    });
}

fn entry(ui: &mut Ui, name: &str, text: &mut String, is_secret: bool, width: f32) -> Response {
    let id = ui.scope_id().with(("entry", name));
    let response = ui.add(
        TextEdit::singleline(text)
            .id(id)
            .password(is_secret)
            .font(plain(TEXT))
            .text_color(INK)
            .margin(Margin::symmetric(10, 8))
            .desired_width(width - 20.0),
    );
    ring(ui, &response, INK);
    response
}

pub(crate) fn place(
    ui: &mut Ui,
    name: &str,
    text: &mut String,
    choose: &str,
    ask: impl FnOnce() -> Option<PathBuf>,
) {
    let label = title(ui, name);
    ui.horizontal(|ui| {
        let galley = lay(ui, choose, plain(TEXT), INK, f32::INFINITY);
        let width = ui.available_width() - galley.size().x - 24.0 - ui.spacing().item_spacing.x;
        entry(ui, name, text, false, width).labelled_by(label.id);
        if button(ui, choose).clicked()
            && let Some(path) = ask()
        {
            *text = path.to_string_lossy().into_owned();
        }
    });
}

pub(crate) struct Row<'a> {
    pub(crate) depth: usize,
    pub(crate) state: Option<bool>,
    pub(crate) name: &'a str,
    pub(crate) whole_name: &'a str,
    pub(crate) detail: &'a str,
    pub(crate) is_folder: bool,
}

pub(crate) const ROW: f32 = 26.0;

pub(crate) fn row(ui: &mut Ui, id: egui::Id, what: &Row<'_>) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let response = ui.interact(rect, id, Sense::click());
    let said = if what.detail.is_empty() {
        what.whole_name.to_owned()
    } else {
        format!("{}, {}", what.whole_name, what.detail)
    };
    describe(ui, &response, Role::CheckBox, &said, Some((what.state, true)));
    if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, LIGHT_STEP);
    }
    let indent = crate::look::span(what.depth.min(6)) * 14.0;
    let square = Rect::from_min_size(
        pos2(rect.left() + 2.0 + indent, rect.center().y - MARK / 2.0),
        Vec2::splat(MARK),
    );
    paint_mark(ui, square, Mark::Tick, what.state, INK, LIGHT);
    let detail = lay(ui, what.detail, plain(SMALL), INK, f32::INFINITY);
    let right = rect.right() - 4.0 - detail.size().x;
    let font = if what.is_folder { strong(SMALL) } else { plain(SMALL) };
    let room = (right - square.right() - 16.0).max(20.0);
    let name = one_line(ui, what.name, font, INK, room);
    let middle = |galley: &Galley| rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(square.right() + 8.0, middle(&name)), name, INK);
    ui.painter().galley(pos2(right, middle(&detail)), detail, INK);
    if is_reached(&response) {
        ui.painter().rect_stroke(rect, 0.0, Stroke::new(RING, INK), StrokeKind::Inside);
    }
    response
}

pub(crate) fn names(ui: &mut Ui, id: &str, lines: &[(String, String)], height: f32) {
    let text = lay(ui, "A", plain(SMALL), INK, f32::INFINITY).size().y + 3.0;
    let has_details = lines.iter().any(|(_, detail)| !detail.is_empty());
    let row = if has_details { 2.0 * text + 4.0 } else { text };
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, row, lines.len(), |ui, range| {
            for (name, detail) in lines.get(range).unwrap_or_default() {
                let width = ui.available_width();
                let font = if has_details { strong(SMALL) } else { plain(SMALL) };
                let galley = one_line(ui, name, font, INK, width);
                let (rect, response) = ui.allocate_exact_size(vec2(width, row), Sense::hover());
                let said =
                    if detail.is_empty() { name.clone() } else { format!("{name}, {detail}") };
                response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
                let is_cut = galley.elided;
                ui.painter().galley(rect.min, galley, INK);
                if !detail.is_empty() {
                    let galley = one_line(ui, detail, plain(SMALL), INK, width);
                    ui.painter().galley(rect.min + vec2(0.0, text), galley, INK);
                }
                if is_cut {
                    response.on_hover_text(name);
                }
            }
        });
}

pub(crate) fn command(ui: &mut Ui, text: &str) {
    let galley = lay(ui, text, plain(SMALL), LIGHT, ui.available_width() - 24.0);
    let size = vec2(ui.available_width(), galley.size().y + 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().rect_filled(rect, 0.0, INK);
    ui.painter().galley(rect.min + vec2(12.0, 10.0), galley, LIGHT);
}

pub(crate) fn small_line(ui: &mut Ui, text: &str) {
    let galley = one_line(ui, text, plain(SMALL), LIGHT, ui.available_width());
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let is_cut = galley.elided;
    ui.painter().galley(rect.min, galley, LIGHT);
    if is_cut {
        response.on_hover_text(text);
    }
}

pub(crate) fn line_cut(ui: &mut Ui, text: &str) -> Response {
    let galley = one_line(ui, text, plain(TEXT), INK, ui.available_width());
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let is_cut = galley.elided;
    ui.painter().galley(rect.min, galley, INK);
    if is_cut { response.on_hover_text(text) } else { response }
}

pub(crate) fn line_short(ui: &mut Ui, text: &str) -> Response {
    let galley = lay(ui, text, plain(TEXT), INK, ui.available_width() - 90.0);
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(rect.min, galley, INK);
    response
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Whole,
    Cut,
    Neither,
}

pub(crate) fn verdict(ui: &mut Ui, text: &str, verdict: Verdict) -> Response {
    const SIDE: f32 = 22.0;
    let indent = if verdict == Verdict::Neither { 0.0 } else { SIDE + 12.0 };
    let width = ui.available_width();
    let galley = lay(ui, text, strong(LARGE), INK, width - indent);
    let size = vec2(width, galley.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Heading, true, text));
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_live(Live::Polite));
    let square = Rect::from_min_size(rect.min + vec2(0.0, 3.0), Vec2::splat(SIDE));
    let painter = ui.painter();
    match verdict {
        Verdict::Neither => {}
        Verdict::Whole => {
            painter.rect_filled(square, 0.0, INK);
        }
        Verdict::Cut => {
            let points = |points: [egui::Pos2; 3]| {
                egui::Shape::convex_polygon(points.to_vec(), INK, Stroke::NONE)
            };
            let open = 5.0;
            painter.add(points([
                square.left_top(),
                square.right_top() - vec2(open, 0.0),
                square.left_bottom() - vec2(0.0, open),
            ]));
            painter.add(points([
                square.right_top() + vec2(0.0, open),
                square.right_bottom(),
                square.left_bottom() + vec2(open, 0.0),
            ]));
        }
    }
    painter.galley(rect.min + vec2(indent, 0.0), galley, INK);
    response
}
