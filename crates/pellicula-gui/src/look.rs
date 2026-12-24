use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, IconData,
    Margin, Stroke, TextStyle, Theme, Vec2, Visuals,
    epaint::Shadow,
    style::{ScrollFadeStyle, ScrollStyle},
    vec2,
};

pub(crate) const INK: Color32 = Color32::from_rgb(0x18, 0x18, 0x18);
pub(crate) const INK_STEP: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub(crate) const LIGHT: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
pub(crate) const LIGHT_STEP: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
pub(crate) const ACCENT: Color32 = Color32::from_rgb(0xff, 0xc4, 0x00);

pub(crate) const SMALL: f32 = 14.0;
pub(crate) const TEXT: f32 = 16.0;
pub(crate) const LARGE: f32 = 26.0;

const STRONG: &str = "strong";
const TOUCH: f32 = 34.0;

const REGULAR_FACE: &[u8] = include_bytes!("../assets/LeagueSpartan-Regular.ttf");
const STRONG_FACE: &[u8] = include_bytes!("../assets/LeagueSpartan-SemiBold.ttf");

const SNAIL: [&str; 17] = [
    "      ######                ",
    "     ########       %%% %%% ",
    "    ####  ####      %x% %x% ",
    "   #####  #####     %%% %%% ",
    "  ##  ######  ##     #   #  ",
    "  ##  ######  ##     #   #  ",
    "  ######  ######     ## ##  ",
    "  ######  ######    ####### ",
    "  ##  ######  ##   #########",
    "  ##  ######  ##   #########",
    "   #####  #####    ######   ",
    "    ####  ####     #########",
    "     ########      ######## ",
    "      ######      ########  ",
    "  #######################   ",
    " ## ## ## ## ## ## ## ##    ",
    "#######################     ",
];

pub(crate) fn plain(size: f32) -> FontId {
    FontId::proportional(size)
}

pub(crate) fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

pub(crate) fn snail() -> (usize, usize, Vec<bool>) {
    let lit = SNAIL.iter().flat_map(|row| row.bytes().map(|c| c == b'#' || c == b'%')).collect();
    (SNAIL[0].len(), SNAIL.len(), lit)
}

pub(crate) fn icon() -> IconData {
    const EDGE: usize = 64;
    let (columns, rows, lit) = snail();
    let square = EDGE / columns;
    let (left, top) = ((EDGE - columns * square) / 2, (EDGE - rows * square) / 2);
    let mut rgba = Vec::with_capacity(EDGE * EDGE * 4);
    for y in 0..EDGE {
        for x in 0..EDGE {
            let cell = (x.checked_sub(left), y.checked_sub(top));
            let is_lit = match cell {
                (Some(x), Some(y)) if x / square < columns => {
                    lit.get(y / square * columns + x / square).copied().unwrap_or(false)
                }
                _ => false,
            };
            rgba.extend(if is_lit { LIGHT } else { INK }.to_array());
        }
    }
    IconData { rgba, width: 64, height: 64 }
}

#[allow(clippy::as_conversions, clippy::cast_precision_loss)]
pub(crate) fn span(count: usize) -> f32 {
    count as f32
}

#[allow(clippy::as_conversions, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn whole(length: f32) -> usize {
    length.max(0.0) as usize
}

pub(crate) fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    for (name, face) in [("regular", REGULAR_FACE), (STRONG, STRONG_FACE)] {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(face)));
    }
    let regular = || vec!["regular".to_owned()];
    fonts.families.insert(FontFamily::Proportional, regular());
    fonts.families.insert(FontFamily::Monospace, regular());
    fonts.families.insert(FontFamily::Name(STRONG.into()), vec![STRONG.to_owned()]);
    fonts
}

pub(crate) fn dress(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(Theme::Light);
    ctx.all_styles_mut(|style| {
        for (name, font) in &mut style.text_styles {
            *font = match name {
                TextStyle::Heading => strong(LARGE),
                TextStyle::Small => plain(SMALL),
                _ => plain(TEXT),
            };
        }
        style.visuals = visuals();
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.6;
        let spacing = &mut style.spacing;
        spacing.item_spacing = vec2(8.0, 8.0);
        spacing.interact_size = Vec2::splat(TOUCH);
        spacing.button_padding = vec2(12.0, 7.0);
        spacing.window_margin = Margin::same(12);
        spacing.scroll = ScrollStyle {
            bar_width: 6.0,
            floating: false,
            bar_inner_margin: 10.0,
            bar_outer_margin: 0.0,
            handle_min_length: 32.0,
            foreground_color: false,
            fade: ScrollFadeStyle { strength: 0.0, size: 0.0 },
            ..ScrollStyle::solid()
        };
    });
}

fn visuals() -> Visuals {
    let mut look = Visuals::light();
    look.override_text_color = None;
    look.panel_fill = LIGHT;
    look.window_fill = LIGHT;
    look.window_stroke = Stroke::new(2.0, INK);
    look.window_corner_radius = CornerRadius::ZERO;
    look.menu_corner_radius = CornerRadius::ZERO;
    look.window_shadow = Shadow::NONE;
    look.popup_shadow = Shadow::NONE;
    look.extreme_bg_color = LIGHT_STEP;
    look.text_edit_bg_color = Some(LIGHT_STEP);
    look.faint_bg_color = LIGHT_STEP;
    look.selection.bg_fill = INK;
    look.selection.stroke = Stroke::new(1.0, LIGHT);
    look.text_cursor.stroke = Stroke::new(2.0, INK);
    look.text_cursor.blink = false;
    for state in [
        &mut look.widgets.noninteractive,
        &mut look.widgets.inactive,
        &mut look.widgets.hovered,
        &mut look.widgets.active,
        &mut look.widgets.open,
    ] {
        state.corner_radius = CornerRadius::ZERO;
        state.expansion = 0.0;
        state.fg_stroke = Stroke::new(1.0, INK);
        state.bg_stroke = Stroke::NONE;
        state.bg_fill = LIGHT_STEP;
        state.weak_bg_fill = LIGHT_STEP;
    }
    look.widgets.inactive.bg_fill = INK;
    look.widgets.hovered.bg_fill = INK;
    look.widgets.active.bg_fill = INK;
    look
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snail_is_a_full_grid_and_makes_an_icon() {
        let (columns, rows, lit) = snail();
        assert_eq!(lit.len(), columns * rows);
        assert!(SNAIL.iter().all(|row| row.len() == columns));
        let icon = icon();
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert!(icon.rgba.as_chunks::<4>().0.contains(&LIGHT.to_array()));
    }
}
