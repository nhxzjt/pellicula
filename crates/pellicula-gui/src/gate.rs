use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui,
    Vec2, WidgetInfo, accesskit::Role, pos2, vec2,
};
use pellicula::film::Cells;

use crate::look::{ACCENT, INK, LIGHT, snail, span, whole};
use crate::places::Bar;

const SQUARE: f32 = 4.0;
const TURN: f32 = 0.6;
const CARD_CHANGES: usize = 30;
const PEEK: u64 = 64 * 1024;

#[derive(Debug, Default)]
pub(crate) struct Bytes {
    pub(crate) name: String,
    pub(crate) start: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Code {
    pub(crate) name: String,
    pub(crate) edge: usize,
    pub(crate) dark: Vec<bool>,
}

#[derive(Clone, Copy)]
pub(crate) enum Picture<'a> {
    Snail,
    Bytes(&'a Bytes),
    Frame(&'a Arc<Cells>),
    Code(&'a Code),
    Bars(&'a [Bar]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    columns: usize,
    rows: usize,
    square: f32,
}

#[derive(Clone, Debug, PartialEq)]
enum Key {
    Bytes(String, usize),
    Frame(u64, usize, usize),
}

#[derive(Default)]
pub(crate) struct Gate {
    texture: Option<TextureHandle>,
    drawn: Option<(Key, Grid)>,
    lit: Vec<bool>,
    before: Vec<bool>,
    turned_at: Option<f64>,
}

pub(crate) fn read_start(input: &Path) -> Bytes {
    let first = first_file(input);
    let mut start = Vec::new();
    if let Some(file) = first.as_deref().and_then(|path| File::open(path).ok()) {
        let _ = file.take(PEEK).read_to_end(&mut start);
    }
    let name = first.as_deref().and_then(Path::file_name);
    Bytes { name: name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), start }
}

fn first_file(input: &Path) -> Option<PathBuf> {
    let mut waiting = vec![input.to_owned()];
    let mut looked = 0;
    while let Some(path) = waiting.pop() {
        looked += 1;
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if meta.is_file() && (meta.len() > 0 || waiting.is_empty()) {
            return Some(path);
        }
        if meta.is_dir() && looked < 1000 {
            let entries = std::fs::read_dir(&path).into_iter().flatten().filter_map(Result::ok);
            let mut inside: Vec<_> = entries.map(|entry| entry.path()).collect();
            inside.sort_by(|a, b| b.cmp(a));
            waiting.extend(inside);
        }
    }
    None
}

fn grid(size: Vec2, scale: f32, of: Option<&Cells>) -> Grid {
    let device = vec2((size.x * scale).floor(), (size.y * scale).floor());
    let least = (SQUARE * scale).round().max(1.0);
    let fit = |square: f32| (whole(device.x / square).max(1), whole(device.y / square).max(1));
    let Some(cells) = of else {
        let (columns, rows) = fit(least);
        return Grid { columns, rows, square: least / scale };
    };
    let filling =
        (device.x / span(cells.columns.max(1))).max(device.y / span(cells.rows.max(1))).ceil();
    let square = filling.max(least);
    let (columns, rows) = fit(square);
    Grid { columns: columns.min(cells.columns), rows: rows.min(cells.rows), square: square / scale }
}

fn bits(bytes: &[u8], grid: Grid) -> Vec<bool> {
    let across = (grid.columns / 8).max(1);
    let mut lit = vec![false; grid.columns * grid.rows];
    for (row, line) in lit.chunks_exact_mut(grid.columns).enumerate() {
        for (column, square) in line.iter_mut().enumerate().take(across * 8) {
            let byte = bytes.get(row * across + column / 8).copied().unwrap_or(0);
            *square = byte >> (7 - column % 8) & 1 == 1;
        }
    }
    lit
}

fn part(cells: &Cells, grid: Grid) -> Vec<bool> {
    (0..grid.rows)
        .flat_map(|row| (0..grid.columns).map(move |column| cells.at(column, row)))
        .collect()
}

fn is_card(cells: &Cells) -> bool {
    cells.changes() < cells.rows * CARD_CHANGES
}

fn order_of(square: usize) -> f32 {
    let mixed = square.wrapping_mul(0x9e37_79b1) ^ (square >> 7).wrapping_mul(0x85eb_ca6b);
    span(mixed >> 5 & 1023) / 1024.0
}

impl Gate {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        picture: Picture<'_>,
        is_still: bool,
        names: (&str, &str),
    ) {
        let response = ui.interact(rect, ui.scope_id().with("frame"), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, names.0));
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_value(names.1));
        match picture {
            Picture::Snail => self.snail(ui, rect),
            Picture::Code(code) => {
                self.forget();
                paint_code(ui, rect, code);
            }
            Picture::Bytes(bytes) => {
                ui.painter().rect_filled(rect, 0.0, INK);
                let grid = grid(rect.size(), ui.ctx().pixels_per_point(), None);
                let key = Key::Bytes(bytes.name.clone(), bytes.start.len());
                if self.drawn.as_ref() != Some(&(key.clone(), grid)) {
                    self.lit = bits(&bytes.start, grid);
                    self.turned_at = None;
                    self.upload(ui, key, grid, TextureOptions::NEAREST);
                }
                self.paint(ui, rect);
            }
            Picture::Frame(cells) => self.frame(ui, rect, cells, is_still),
            Picture::Bars(bars) => {
                self.forget();
                paint_bars(ui, rect, bars);
            }
        }
    }

    fn forget(&mut self) {
        self.drawn = None;
        self.turned_at = None;
    }

    fn snail(&mut self, ui: &Ui, rect: Rect) {
        self.forget();
        ui.painter().rect_filled(rect, 0.0, INK);
        let (columns, rows, lit) = snail();
        let scale = ui.ctx().pixels_per_point();
        let room = (rect.width() / span(columns)).min(rect.height() / span(rows)) * 0.6;
        let square = (room * scale).floor().max(1.0) / scale;
        let size = vec2(span(columns), span(rows)) * square;
        paint_squares(ui, rect.center() - size / 2.0, square, columns, &lit, LIGHT);
    }

    fn frame(&mut self, ui: &Ui, rect: Rect, cells: &Arc<Cells>, is_still: bool) {
        ui.painter().rect_filled(rect, 0.0, INK);
        let is_card = is_card(cells);
        let grid = if is_card {
            let square = (rect.width() / span(cells.columns.max(1)))
                .min(rect.height() / span(cells.rows.max(1)));
            Grid { columns: cells.columns, rows: cells.rows, square }
        } else {
            grid(rect.size(), ui.ctx().pixels_per_point(), Some(cells))
        };
        let now = ui.input(|i| i.time);
        let key = Key::Frame(cells.number, cells.columns, cells.changes());
        let is_new = self.drawn.as_ref() != Some(&(key.clone(), grid));
        if is_new
            && !is_still
            && !is_card
            && let Some((Key::Bytes(..), _)) = self.drawn
        {
            self.before = self.lit.clone();
            self.turned_at = Some(now);
        }
        let past = self.turned_at.map(|at| Duration::between(at, now) / TURN);
        let is_turning =
            past.is_some_and(|past| past < 1.0) && self.before.len() == grid.columns * grid.rows;
        if is_new || past.is_some() {
            self.lit = part(cells, grid);
            if let (true, Some(past)) = (is_turning, past) {
                for (i, square) in self.lit.iter_mut().enumerate() {
                    if order_of(i) > past {
                        *square = self.before.get(i).copied().unwrap_or(false);
                    }
                }
            } else {
                self.turned_at = None;
            }
            let options = if is_card { TextureOptions::LINEAR } else { TextureOptions::NEAREST };
            self.upload(ui, key, grid, options);
        }
        if is_turning {
            ui.ctx().request_repaint();
        }
        self.paint(ui, rect);
    }

    fn upload(&mut self, ui: &Ui, key: Key, grid: Grid, options: TextureOptions) {
        let pixels = self.lit.iter().map(|&on| if on { LIGHT } else { INK }).collect();
        let image = ColorImage::new([grid.columns, grid.rows], pixels);
        match &mut self.texture {
            Some(texture) => texture.set(image, options),
            None => self.texture = Some(ui.ctx().load_texture("gate", image, options)),
        }
        self.drawn = Some((key, grid));
    }

    fn paint(&self, ui: &Ui, rect: Rect) {
        let (Some(texture), Some((_, grid))) = (&self.texture, &self.drawn) else { return };
        let size = vec2(span(grid.columns), span(grid.rows)) * grid.square;
        let scale = ui.ctx().pixels_per_point();
        let free = ((rect.size() - size) / 2.0 * scale).max(Vec2::ZERO).floor() / scale;
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().with_clip_rect(rect).image(
            texture.id(),
            Rect::from_min_size(rect.min + free, size),
            uv,
            Color32::WHITE,
        );
    }
}

struct Duration;

impl Duration {
    #[allow(clippy::as_conversions, clippy::cast_possible_truncation)]
    fn between(from: f64, to: f64) -> f32 {
        (to - from).clamp(0.0, 60.0) as f32
    }
}

fn paint_bars(ui: &Ui, rect: Rect, bars: &[Bar]) {
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, INK);
    if bars.is_empty() {
        return;
    }
    let inner = rect.shrink2(rect.size() * vec2(0.08, 0.12));
    let step = inner.width() / crate::look::span(bars.len());
    let width = (step * 0.72).min(inner.height() * 0.42);
    let left = inner.center().x - step.min(width / 0.72) * crate::look::span(bars.len()) / 2.0;
    let step = step.min(width / 0.72);
    let square = (inner.height() / 24.0).max(3.0);
    for (at, bar) in bars.iter().enumerate() {
        let x = left + step * crate::look::span(at) + (step - width) / 2.0;
        let whole = Rect::from_min_size(pos2(x, inner.top()), vec2(width, inner.height()));
        let edge = Stroke::new(2.0, LIGHT);
        match bar {
            Bar::Waiting => {
                painter.rect_stroke(whole, 0.0, edge, StrokeKind::Inside);
            }
            Bar::Filling(share) => {
                let high = whole.height() * share.clamp(0.0, 1.0);
                painter.rect_filled(whole.with_min_y(whole.bottom() - high), 0.0, LIGHT);
                painter.rect_stroke(whole, 0.0, edge, StrokeKind::Inside);
            }
            Bar::Whole => {
                painter.rect_filled(whole, 0.0, LIGHT);
            }
            Bar::Hurt => {
                painter.rect_filled(whole, 0.0, LIGHT);
                for line in [0.3, 0.62] {
                    let top = whole.top() + whole.height() * line;
                    let band = Rect::from_min_size(pos2(x, top), vec2(width, square * 1.6));
                    painter.rect_filled(band, 0.0, ACCENT);
                    let notch = Rect::from_min_size(band.min, vec2(square, band.height()));
                    painter.rect_filled(notch, 0.0, INK);
                }
            }
            Bar::Gone => {
                let faint = Stroke::new(2.0, LIGHT.gamma_multiply(0.45));
                painter.rect_stroke(whole, 0.0, faint, StrokeKind::Inside);
                painter.line_segment([whole.left_bottom(), whole.right_top()], faint);
            }
        }
    }
}

fn paint_code(ui: &Ui, rect: Rect, code: &Code) {
    ui.painter().rect_filled(rect, 0.0, LIGHT);
    let scale = ui.ctx().pixels_per_point();
    let room = rect.width().min(rect.height()) * scale;
    let square = (room / span(code.edge + 8)).floor().max(1.0) / scale;
    let size = Vec2::splat(span(code.edge) * square);
    let start = rect.center() - size / 2.0;
    paint_squares(ui, start, square, code.edge, &code.dark, INK);
}

fn paint_squares(
    ui: &Ui,
    start: egui::Pos2,
    square: f32,
    columns: usize,
    lit: &[bool],
    color: Color32,
) {
    use eframe::egui::emath::GuiRounding as _;
    let start = start.round_to_pixels(ui.ctx().pixels_per_point());
    for (row, line) in lit.chunks_exact(columns.max(1)).enumerate() {
        let mut column = 0;
        while column < line.len() {
            let run = line.iter().skip(column).take_while(|&&on| on).count();
            if run > 0 {
                let at = start + vec2(span(column), span(row)) * square;
                let size = vec2(span(run), 1.0) * square;
                ui.painter().rect_filled(Rect::from_min_size(at, size), 0.0, color);
            }
            column += run.max(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_drawn_bit_by_bit_from_its_first_byte() {
        let grid = Grid { columns: 20, rows: 3, square: 4.0 };
        let lit = bits(&[0b1000_0001, 0xff, 0b0100_0000], grid);
        assert_eq!(lit.len(), 60);
        assert_eq!(lit[..8], [true, false, false, false, false, false, false, true]);
        assert!(lit[8..16].iter().all(|&on| on));
        assert!(lit[16..20].iter().all(|&on| !on));
        assert!(!lit[20] && lit[21]);
        assert!(lit[40..].iter().all(|&on| !on));
    }

    #[test]
    fn squares_stay_whole_pixels_and_large_enough_to_see() {
        let cells = |columns, rows| Cells { columns, rows, lit: Vec::new(), number: 0 };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for size in [vec2(648.0, 364.0), vec2(302.0, 170.0), vec2(1400.0, 787.0)] {
                for of in [None, Some(cells(480, 270)), Some(cells(240, 135)), Some(cells(120, 67))]
                {
                    let grid = grid(size, scale, of.as_ref());
                    let pixels = grid.square * scale;
                    assert!((pixels - pixels.round()).abs() < 0.001, "{grid:?}");
                    assert!(grid.square > 3.5, "{grid:?}");
                    if let Some(of) = of {
                        assert!(grid.columns <= of.columns && grid.rows <= of.rows);
                    }
                }
            }
        }
    }

    #[test]
    fn the_first_file_of_a_folder_is_the_one_shown() {
        let dir = std::env::temp_dir().join(format!("pellicula-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/empty"), b"").unwrap();
        std::fs::write(dir.join("a/first"), b"one").unwrap();
        std::fs::write(dir.join("b"), b"two").unwrap();
        let found = read_start(&dir);
        assert_eq!((found.name.as_str(), found.start.as_slice()), ("first", &b"one"[..]));
        assert_eq!(read_start(&dir.join("nothing")).start, b"");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
