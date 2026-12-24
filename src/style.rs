//! Colours and fonts.

use eframe::egui::epaint::text::VariationCoords;
use eframe::egui::{self, Color32, FontFamily, FontId};
use fastframe_fonts::{FontSetup, Monospace, Primary, SYSTEM_MONOSPACE, Weight};
use fastframe_ui::{BaseColors, Colors, Theme};
use std::sync::Arc;

pub const PAGE: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const SIDE: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);
pub const BUBBLE: Color32 = Color32::from_rgb(0x25, 0x25, 0x25);
pub const FIELD: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
pub const EDGE: Color32 = Color32::from_rgb(0x40, 0x40, 0x40);
pub const CODE: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xec, 0xea);
pub const MUTED: Color32 = Color32::from_rgb(0x9d, 0x9c, 0x98);
pub const ACCENT: Color32 = Color32::from_rgb(0xc6, 0x61, 0x3f);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xe0, 0x85, 0x66);
pub const GREEN: Color32 = Color32::from_rgb(0x6c, 0xb8, 0x7a);
pub const RED: Color32 = Color32::from_rgb(0xee, 0x7b, 0x7b);

const HEADING: &str = "heading-serif";

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontSetup::default()
        .primary(Primary::System)
        .monospace(Monospace::System)
        .weights(&[Weight::Regular, Weight::SemiBold, Weight::Bold])
        .definitions();
    // Cascadia Mono draws heavier here than in Windows' own apps.
    if let Some(mono) = fonts.font_data.get_mut(SYSTEM_MONOSPACE) {
        Arc::make_mut(mono).tweak.coords = VariationCoords::new([(b"wght", 330.0)]);
    }
    // The heading falls back to the interface font where Georgia is missing.
    let mut heading = fonts.families[&FontFamily::Proportional].clone();
    if let Ok(georgia) = std::fs::read(r"C:\Windows\Fonts\georgia.ttf") {
        let data = Arc::new(egui::FontData::from_owned(georgia));
        fonts.font_data.insert(HEADING.to_owned(), data);
        heading.insert(0, HEADING.to_owned());
    }
    fonts
        .families
        .insert(FontFamily::Name(HEADING.into()), heading);
    let rendering = fastframe_text::detect();
    rendering.apply_to(&mut fonts);
    ctx.set_fonts(fonts);

    let base = BaseColors {
        window: PAGE,
        panel: SIDE,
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
    ctx.all_styles_mut(|style| rendering.apply_to_visuals(&mut style.visuals));
}

pub fn heading() -> FontId {
    FontId::new(32.0, FontFamily::Name(HEADING.into()))
}
