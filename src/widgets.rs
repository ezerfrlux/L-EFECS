//! Custom-painted widgets: the effects chain (pedals, amp, cabinet), patch
//! cables and rotary knobs.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::theme::{self, alpha};

pub const CARD_H: f32 = 178.0;
pub const CARD_GAP: f32 = 26.0;

pub fn card_width(block: usize) -> f32 {
    match block {
        4 => 168.0, // AMP
        5 => 140.0, // CAB
        10 => 92.0, // VOL
        _ => 112.0,
    }
}

pub fn elide(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub struct CardSpec<'a> {
    pub block: usize,
    pub title: &'a str,
    pub model: &'a str,
    pub enabled: bool,
    pub selected: bool,
    pub hovered: bool,
    /// Knob positions, 0.0..=1.0.
    pub knobs: [f32; 3],
}

pub fn draw_card(painter: &egui::Painter, rect: Rect, spec: &CardSpec<'_>) {
    let tone = theme::block_color(spec.block);
    let r = rect.translate(Vec2::new(0.0, if spec.hovered { -4.0 } else { 0.0 }));

    // Drop shadow.
    painter.rect_filled(
        r.translate(Vec2::new(0.0, 7.0)),
        18,
        Color32::from_black_alpha(110),
    );

    if spec.selected {
        painter.rect_stroke(
            r.expand(3.0),
            19,
            Stroke::new(1.0, alpha(tone, 140)),
            StrokeKind::Outside,
        );
    }

    let body = if spec.hovered || spec.selected {
        theme::CARD_HI
    } else {
        theme::CARD
    };
    painter.rect(
        r,
        16,
        body,
        Stroke::new(
            if spec.selected { 1.8 } else { 1.0 },
            if spec.selected { tone } else { theme::BORDER },
        ),
        StrokeKind::Inside,
    );

    // Coloured header strip.
    let strip = Rect::from_min_size(r.min, Vec2::new(r.width(), 30.0));
    let strip_fill = theme::mix(tone, theme::BG, if spec.enabled { 0.10 } else { 0.55 });
    painter.rect_filled(
        strip,
        CornerRadius {
            nw: 16,
            ne: 16,
            sw: 0,
            se: 0,
        },
        strip_fill,
    );
    painter.text(
        strip.center(),
        Align2::CENTER_CENTER,
        spec.title,
        FontId::proportional(12.5),
        if spec.enabled {
            Color32::from_rgb(12, 12, 14)
        } else {
            theme::MUTED
        },
    );

    // LED.
    let led = Pos2::new(r.right() - 14.0, r.top() + 43.0);
    if spec.enabled {
        painter.circle_filled(led, 7.0, alpha(tone, 45));
        painter.circle_filled(led, 3.6, tone);
    } else {
        painter.circle_filled(led, 3.6, Color32::from_rgb(60, 60, 68));
    }

    painter.text(
        Pos2::new(r.center().x, r.top() + 50.0),
        Align2::CENTER_CENTER,
        elide(spec.model, if spec.block == 4 { 24 } else { 15 }),
        FontId::proportional(12.5),
        if spec.enabled {
            theme::TEXT
        } else {
            theme::MUTED
        },
    );

    match spec.block {
        5 => draw_cab(painter, &r, spec, tone),
        4 => draw_amp(painter, &r, spec, tone),
        10 => {
            draw_knob(
                painter,
                Pos2::new(r.center().x, r.top() + 112.0),
                24.0,
                spec.knobs[0],
                tone,
                spec.enabled,
            );
            painter.text(
                Pos2::new(r.center().x, r.bottom() - 16.0),
                Align2::CENTER_CENTER,
                "MASTER",
                FontId::proportional(9.5),
                theme::MUTED,
            );
        }
        _ => draw_pedal(painter, &r, spec, tone),
    }

    if !spec.enabled {
        painter.rect_filled(r, 16, Color32::from_black_alpha(125));
    }
}

fn draw_pedal(painter: &egui::Painter, r: &Rect, spec: &CardSpec<'_>, tone: Color32) {
    let cy = r.top() + 94.0;
    let step = 34.0;
    for (i, ratio) in spec.knobs.iter().enumerate() {
        let x = r.center().x + (i as f32 - 1.0) * step;
        draw_knob(painter, Pos2::new(x, cy), 13.0, *ratio, tone, spec.enabled);
    }

    // Footswitch.
    let sw = Rect::from_center_size(
        Pos2::new(r.center().x, r.bottom() - 20.0),
        Vec2::new(46.0, 10.0),
    );
    let sw_fill = if spec.enabled {
        theme::mix(tone, theme::BG, 0.35)
    } else {
        Color32::from_rgb(32, 32, 38)
    };
    painter.rect(
        sw,
        5,
        sw_fill,
        Stroke::new(1.0, alpha(tone, 120)),
        StrokeKind::Inside,
    );
    for dx in [-1.0, 1.0] {
        painter.circle_filled(
            Pos2::new(sw.center().x + dx * 39.0, sw.center().y),
            1.8,
            Color32::from_rgb(80, 80, 90),
        );
    }
}

fn draw_amp(painter: &egui::Painter, r: &Rect, spec: &CardSpec<'_>, tone: Color32) {
    // Control knobs.
    let cy = r.top() + 90.0;
    for (i, ratio) in spec.knobs.iter().enumerate() {
        let x = r.center().x + (i as f32 - 1.0) * 40.0;
        draw_knob(painter, Pos2::new(x, cy), 13.5, *ratio, tone, spec.enabled);
    }

    // Speaker grille.
    let grille = Rect::from_min_max(
        Pos2::new(r.left() + 14.0, r.top() + 116.0),
        Pos2::new(r.right() - 14.0, r.bottom() - 14.0),
    );
    painter.rect(
        grille,
        8,
        Color32::from_rgb(11, 11, 14),
        Stroke::new(1.0, Color32::from_rgb(45, 45, 52)),
        StrokeKind::Inside,
    );
    let mut y = grille.top() + 6.0;
    while y < grille.bottom() - 2.0 {
        painter.line_segment(
            [
                Pos2::new(grille.left() + 5.0, y),
                Pos2::new(grille.right() - 5.0, y),
            ],
            Stroke::new(1.0, Color32::from_rgb(28, 28, 34)),
        );
        y += 7.0;
    }
    painter.text(
        Pos2::new(grille.center().x, grille.bottom() - 9.0),
        Align2::CENTER_CENTER,
        "M-VAVE",
        FontId::proportional(8.5),
        alpha(tone, 170),
    );
}

fn draw_cab(painter: &egui::Painter, r: &Rect, spec: &CardSpec<'_>, tone: Color32) {
    let top = r.top() + 70.0;
    for (row, y) in [top + 12.0, top + 52.0].iter().enumerate() {
        for (col, x) in [r.center().x - 30.0, r.center().x + 30.0]
            .iter()
            .enumerate()
        {
            let center = Pos2::new(*x, *y);
            painter.circle_filled(center, 20.0, Color32::from_rgb(12, 12, 16));
            painter.circle_stroke(
                center,
                20.0,
                Stroke::new(1.2, Color32::from_rgb(60, 60, 70)),
            );
            painter.circle_stroke(
                center,
                13.0,
                Stroke::new(1.0, alpha(tone, if spec.enabled { 110 } else { 45 })),
            );
            painter.circle_filled(center, 5.0, Color32::from_rgb(30, 30, 36));
            if row == 1 && col == 1 {
                // Small tone LED on the last speaker.
                painter.circle_filled(center, 2.0, alpha(tone, 200));
            }
        }
    }
}

pub fn draw_knob(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    ratio: f32,
    accent: Color32,
    on: bool,
) {
    let ratio = ratio.clamp(0.0, 1.0);
    let start = -2.356_f32;
    let full = 4.712_f32;

    painter.circle_filled(center, radius + 2.0, Color32::from_black_alpha(70));
    painter.circle_filled(center, radius, Color32::from_rgb(15, 15, 19));
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(1.0, Color32::from_rgb(58, 58, 68)),
    );

    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        let steps = 20;
        (0..=steps)
            .map(|i| {
                let a = from + (to - from) * i as f32 / steps as f32;
                center + Vec2::new(a.cos(), a.sin()) * radius
            })
            .collect()
    };

    painter.add(egui::Shape::line(
        arc(start, start + full),
        Stroke::new(2.0, Color32::from_rgb(45, 45, 54)),
    ));
    if ratio > 0.002 {
        let color = if on { accent } else { theme::MUTED };
        painter.add(egui::Shape::line(
            arc(start, start + full * ratio),
            Stroke::new(2.2, color),
        ));
    }

    let a = start + full * ratio;
    let dir = Vec2::new(a.cos(), a.sin());
    painter.line_segment(
        [center + dir * radius * 0.28, center + dir * radius * 0.82],
        Stroke::new(2.0, if on { theme::TEXT } else { theme::MUTED }),
    );
    painter.circle_filled(center, 1.8, if on { accent } else { theme::MUTED });
}

pub fn draw_cable(painter: &egui::Painter, from: Pos2, to: Pos2, tone: Color32) {
    let c1 = from + Vec2::new(28.0, 10.0);
    let c2 = to + Vec2::new(-28.0, 10.0);
    painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [from, c1, c2, to],
        false,
        Color32::TRANSPARENT,
        Stroke::new(3.0, alpha(tone, 150)),
    ));
    for p in [from, to] {
        painter.circle_filled(p, 4.0, Color32::from_rgb(12, 12, 16));
        painter.circle_stroke(p, 4.0, Stroke::new(1.2, alpha(tone, 200)));
    }
}

/// A large interactive rotary knob. Drag vertically to change, double-click to
/// reset to `default`. Returns true when the value changed.
pub fn knob_widget(
    ui: &mut Ui,
    value: &mut i32,
    min: i32,
    max: i32,
    default: i32,
    label: &str,
    suffix: &str,
    accent: Color32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(104.0, 124.0), Sense::click_and_drag());
    let mut changed = false;

    if resp.dragged() {
        let span = (max - min).max(1) as f32;
        let step = (span / 170.0).max(1.0);
        let delta = (-resp.drag_delta().y * step).round() as i32;
        if delta != 0 {
            let next = (*value + delta).clamp(min, max);
            if next != *value {
                *value = next;
                changed = true;
            }
        }
    }
    if resp.double_clicked() {
        let next = default.clamp(min, max);
        if next != *value {
            *value = next;
            changed = true;
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }

    let painter = ui.painter();
    let center = Pos2::new(rect.center().x, rect.top() + 38.0);
    let ratio = (*value - min) as f32 / (max - min).max(1) as f32;

    if resp.hovered() || resp.dragged() {
        painter.circle_filled(center, 36.0, alpha(accent, 18));
    }
    draw_knob(painter, center, 28.0, ratio, accent, true);

    painter.text(
        Pos2::new(rect.center().x, rect.top() + 84.0),
        Align2::CENTER_CENTER,
        elide(label, 13),
        FontId::proportional(11.5),
        theme::MUTED,
    );
    let shown = if suffix.is_empty() {
        format!("{value}")
    } else {
        format!("{value}{suffix}")
    };
    painter.text(
        Pos2::new(rect.center().x, rect.top() + 103.0),
        Align2::CENTER_CENTER,
        shown,
        FontId::proportional(13.5),
        theme::TEXT,
    );

    changed
}
