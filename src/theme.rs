//! Palette and global egui styling inspired by tone3000.com: near-black
//! surfaces, zinc cards and a few saturated accents.

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(9, 9, 11);
pub const PANEL: Color32 = Color32::from_rgb(13, 13, 17);
pub const CARD: Color32 = Color32::from_rgb(24, 24, 27);
pub const CARD_HI: Color32 = Color32::from_rgb(35, 35, 41);
pub const BORDER: Color32 = Color32::from_rgb(58, 58, 68);
pub const TEXT: Color32 = Color32::from_rgb(244, 244, 245);
pub const MUTED: Color32 = Color32::from_rgb(161, 161, 170);

pub const BLUE: Color32 = Color32::from_rgb(59, 130, 246);
pub const ORANGE: Color32 = Color32::from_rgb(249, 115, 22);
pub const RED: Color32 = Color32::from_rgb(239, 68, 68);
pub const GREEN: Color32 = Color32::from_rgb(34, 197, 94);
#[allow(dead_code)]
pub const YELLOW: Color32 = Color32::from_rgb(250, 204, 21);
pub const VIOLET: Color32 = Color32::from_rgb(139, 92, 246);
pub const AMBER: Color32 = Color32::from_rgb(245, 158, 11);
pub const TEAL: Color32 = Color32::from_rgb(20, 184, 166);
pub const PINK: Color32 = Color32::from_rgb(236, 72, 153);
pub const CYAN: Color32 = Color32::from_rgb(6, 182, 212);
pub const INDIGO: Color32 = Color32::from_rgb(99, 102, 241);

pub fn block_color(block: usize) -> Color32 {
    match block {
        0 => AMBER,
        1 => VIOLET,
        2 => TEAL,
        3 => RED,
        4 => ORANGE,
        5 => BLUE,
        6 => GREEN,
        7 => PINK,
        8 => CYAN,
        9 => INDIGO,
        _ => MUTED,
    }
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(7, 7, 9);
    v.faint_bg_color = Color32::from_rgb(20, 20, 24);
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = BLUE;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.selection.bg_fill = alpha(BLUE, 90);
    v.selection.stroke = Stroke::new(1.0, BLUE);

    v.widgets.noninteractive.bg_fill = CARD;
    v.widgets.noninteractive.weak_bg_fill = CARD;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    v.widgets.inactive.bg_fill = CARD;
    v.widgets.inactive.weak_bg_fill = CARD;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.corner_radius = CornerRadius::same(10);

    v.widgets.hovered.bg_fill = CARD_HI;
    v.widgets.hovered.weak_bg_fill = CARD_HI;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, BLUE);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.corner_radius = CornerRadius::same(10);

    v.widgets.active.bg_fill = alpha(BLUE, 70);
    v.widgets.active.weak_bg_fill = alpha(BLUE, 55);
    v.widgets.active.bg_stroke = Stroke::new(1.0, BLUE);
    v.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.active.corner_radius = CornerRadius::same(10);

    v.widgets.open.bg_fill = CARD_HI;
    v.widgets.open.weak_bg_fill = CARD_HI;
    v.widgets.open.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.open.corner_radius = CornerRadius::same(10);

    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.slider_width = 150.0;

    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(25.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(14.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(13.5));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.5));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(13.0));

    ctx.set_global_style(style);
}
