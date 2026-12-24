//! Colours and fonts.

use eframe::egui::epaint::text::VariationCoords;
use eframe::egui::{self, Color32, FontId};
use fastframe_fonts::{FontSetup, Monospace, Primary, SYSTEM_MONOSPACE, Weight};
use fastframe_ui::{BaseColors, Colors, Theme, motion::Motion};
use std::sync::Arc;

pub const PAGE: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
/// Light over whatever is behind.
pub const SIDE: Color32 = Color32::from_rgba_premultiplied(0x07, 0x07, 0x07, 0x07);
pub const BUBBLE: Color32 = Color32::from_rgba_premultiplied(0x14, 0x14, 0x14, 0x14);
/// The tint of glass, and its colour where it cannot be drawn.
pub const PANE: Color32 = Color32::from_rgb(0x22, 0x22, 0x24);
pub const FIELD: Color32 = Color32::from_rgb(0x27, 0x27, 0x27);
pub const EDGE: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
pub const CODE: Color32 = Color32::from_rgb(0x10, 0x10, 0x10);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xec, 0xea);
pub const MUTED: Color32 = Color32::from_rgb(0x9d, 0x9c, 0x98);
pub const ACCENT: Color32 = Color32::from_rgb(0xc6, 0x61, 0x3f);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xe0, 0x85, 0x66);
pub const GREEN: Color32 = Color32::from_rgb(0x6c, 0xb8, 0x7a);
pub const RED: Color32 = Color32::from_rgb(0xee, 0x7b, 0x7b);

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontSetup::default()
        .primary(Primary::Inter)
        .monospace(Monospace::System)
        .weights(&[
            Weight::Regular,
            Weight::Medium,
            Weight::SemiBold,
            Weight::Bold,
        ])
        .definitions();
    // Cascadia Mono draws heavier here than in Windows' own apps.
    if let Some(mono) = fonts.font_data.get_mut(SYSTEM_MONOSPACE) {
        Arc::make_mut(mono).tweak.coords = VariationCoords::new([(b"wght", 330.0)]);
    }
    // The library picks Inter's cut for headlines, which is narrow and tight in small text.
    for weight in Weight::ALL {
        if let Some(inter) = fonts.font_data.get_mut(weight.name()) {
            let coords = [(b"wght", weight.value()), (b"opsz", 14.0)];
            Arc::make_mut(inter).tweak.coords = VariationCoords::new(coords);
        }
    }
    let rendering = fastframe_text::detect();
    rendering.apply_to(&mut fonts);
    ctx.set_fonts(fonts);

    let base = BaseColors {
        window: PAGE,
        panel: PAGE,
        surface: FIELD,
        surface_hover: EDGE,
        surface_active: Color32::from_rgb(0x4a, 0x4a, 0x4a),
        outline: EDGE,
        text: TEXT,
        secondary: MUTED,
        accent: ACCENT,
        accent_hover: Color32::from_rgb(0xb3, 0x55, 0x36),
        on_accent: Color32::WHITE,
        popover: FIELD,
        ..BaseColors::neutral(true)
    };
    let colors = Colors::from_base("Claude Native", true, &base);
    ctx.set_theme(egui::Theme::Dark);
    fastframe_ui::set_theme(ctx, Theme::uniform("Claude Native", colors));
    // Menus open at once. Only the mark for a working Claude moves.
    let look = fastframe_ui::Look::clone(&fastframe_ui::look(ctx));
    let still = Motion {
        quick: 0.0,
        standard: 0.0,
        slow: 0.0,
        ..Motion::default()
    };
    fastframe_ui::set_look(ctx, look.with_shape(|shape| shape.motion = still));
    ctx.all_styles_mut(|style| rendering.apply_to_visuals(&mut style.visuals));
}

pub fn heading() -> FontId {
    FontId::new(28.0, Weight::Medium.family())
}
