//! OpenA2DP icons: embedded app icon + signature slightly-tilted rounded-square badges + vector UI controls (Apache-2.0).

use std::f32::consts::PI;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

const ICON_64_RGBA: &[u8] = include_bytes!("../assets/icon_64.rgba");
/// Signature tilt angle (~11 deg counter-clockwise) matching the OpenA2DP app icon.
const TILT_RAD: f32 = -11.0 * PI / 180.0;

/// Loads the embedded 64x64 RGBA OpenA2DP app icon as an egui TextureHandle for in-app branding.
pub fn load_brand_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], ICON_64_RGBA);
    ctx.load_texture("opena2dp_brand_icon", img, egui::TextureOptions::LINEAR)
}

/// Draws a smooth anti-aliased rounded square tilted by `TILT_RAD` around `center`.
pub fn draw_tilted_badge(
    p: &egui::Painter,
    center: Pos2,
    side: f32,
    radius: f32,
    fill: Color32,
    stroke: Stroke,
) {
    let half = side * 0.5;
    let r = radius.min(half * 0.9);
    let inner = half - r;
    let (sin_a, cos_a) = TILT_RAD.sin_cos();

    let corners = [
        (inner, -inner, -PI * 0.5, 0.0),
        (inner, inner, 0.0, PI * 0.5),
        (-inner, inner, PI * 0.5, PI),
        (-inner, -inner, PI, PI * 1.5),
    ];

    let segs_per_corner = 5;
    let mut pts = Vec::with_capacity(4 * (segs_per_corner + 1));
    for (cx, cy, a0, a1) in corners {
        for i in 0..=segs_per_corner {
            let a = a0 + (a1 - a0) * (i as f32 / segs_per_corner as f32);
            let lx = cx + a.cos() * r;
            let ly = cy + a.sin() * r;
            let rx = lx * cos_a - ly * sin_a;
            let ry = lx * sin_a + ly * cos_a;
            pts.push(Pos2::new(center.x + rx, center.y + ry));
        }
    }

    p.add(egui::Shape::convex_polygon(pts, fill, stroke));
}

/// Draws a tilted rounded-square codec badge ("SB", "XQ", "AP", "LD", etc.) inside codec cards.
pub fn draw_tilted_codec_badge(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    bg: Color32,
    fg: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size + 6.0), egui::Sense::hover());
    let p = ui.painter();
    draw_tilted_badge(p, rect.center(), size, size * 0.28, bg, Stroke::NONE);
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        fg,
    );
}

/// Draws a crisp vector checkmark (avoids missing Unicode glyph boxes on Windows fonts).
pub fn draw_checkmark(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let p1 = Pos2::new(c.x - 4.5, c.y + 0.5);
    let p2 = Pos2::new(c.x - 1.2, c.y + 3.8);
    let p3 = Pos2::new(c.x + 5.0, c.y - 3.5);
    p.add(egui::Shape::line(vec![p1, p2, p3], Stroke::new(1.8_f32, color)));
}

/// Draws a clean circular refresh arrow icon button (no text), returning true when clicked.
pub fn refresh_icon_button(ui: &mut egui::Ui, color: Color32, hover_color: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(7), Color32::from_rgb(30, 35, 44));
    }
    let col = if resp.hovered() { hover_color } else { color };
    let c = rect.center();
    let r = 6.2_f32;
    let segs = 16;
    let start_a = -PI * 0.25;
    let end_a = PI * 1.45;
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = start_a + (end_a - start_a) * (i as f32 / segs as f32);
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    p.add(egui::Shape::line(pts, Stroke::new(1.6_f32, col)));

    // Arrowhead at the start of the arc (top-right)
    let tip = Pos2::new(c.x + start_a.cos() * r, c.y + start_a.sin() * r);
    p.line_segment(
        [tip, Pos2::new(tip.x - 3.5, tip.y - 0.8)],
        Stroke::new(1.6_f32, col),
    );
    p.line_segment(
        [tip, Pos2::new(tip.x + 0.5, tip.y - 3.6)],
        Stroke::new(1.6_f32, col),
    );

    resp.on_hover_text("Refresh devices").clicked()
}

/// Draws a tilted rounded-square device icon (headphones or earbuds) for the sidebar.
pub fn draw_device_icon(ui: &mut egui::Ui, device_name: &str, connected: bool, accent: Color32) {
    let box_size = 34.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(box_size), egui::Sense::hover());
    let p = ui.painter();

    let bg = if connected {
        Color32::from_rgb(32, 48, 28)
    } else {
        Color32::from_rgb(32, 36, 44)
    };
    let border = if connected {
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(140, 233, 86, 95))
    } else {
        Stroke::NONE
    };
    let fg = if connected {
        accent
    } else {
        Color32::from_rgb(138, 148, 164)
    };

    draw_tilted_badge(p, rect.center(), 28.0, 8.0, bg, border);

    let lower = device_name.to_lowercase();
    let is_buds = lower.contains("buds")
        || lower.contains("pods")
        || lower.contains("tws")
        || lower.contains("earbud")
        || lower.contains("freebuds")
        || lower.contains("wf-");

    if is_buds {
        draw_earbuds_glyph(p, rect.center(), 8.2, fg);
    } else {
        draw_headphones_glyph(p, rect.center(), 8.4, fg);
    }
}

/// Draws a compact tilted rounded-square log icon for the bottom status bar button.
pub fn draw_logs_icon_small(ui: &mut egui::Ui, active: bool, accent: Color32) {
    let box_size = 20.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(box_size), egui::Sense::hover());
    let p = ui.painter();

    let bg = if active {
        accent
    } else {
        Color32::from_rgb(34, 40, 50)
    };
    let fg = if active {
        Color32::from_rgb(14, 18, 14)
    } else {
        Color32::from_rgb(175, 184, 198)
    };

    draw_tilted_badge(p, rect.center(), 16.0, 4.5, bg, Stroke::NONE);

    let c = rect.center();
    let widths = [7.0_f32, 5.0, 6.5];
    for (i, w) in widths.iter().enumerate() {
        let y = c.y - 2.6 + i as f32 * 2.6;
        p.line_segment(
            [Pos2::new(c.x - 3.5, y), Pos2::new(c.x - 3.5 + *w, y)],
            Stroke::new(1.3_f32, fg),
        );
    }
}

/// Draws a live equalizer / waveform glyph next to active codec info.
pub fn draw_wave_icon(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(16.0, 14.0), egui::Sense::hover());
    let p = ui.painter();
    let heights = [0.40_f32, 0.85, 0.55, 1.0, 0.50];
    let bar_w = 2.0;
    let gap = 1.4;
    let start_x = rect.left() + 1.0;
    for (i, h) in heights.iter().enumerate() {
        let x = start_x + i as f32 * (bar_w + gap);
        let bh = rect.height() * h;
        let r = Rect::from_min_size(
            Pos2::new(x, rect.center().y - bh * 0.5),
            Vec2::new(bar_w, bh),
        );
        p.rect_filled(r, CornerRadius::same(1), color);
    }
}

fn draw_headphones_glyph(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let segs = 14;
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = PI + (i as f32 / segs as f32) * PI;
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r + r * 0.15));
    }
    p.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));

    let cup_w = r * 0.42;
    let cup_h = r * 0.78;
    let cup_y = c.y + r * 0.05;
    let left_cup = Rect::from_min_size(
        Pos2::new(c.x - r - cup_w * 0.25, cup_y),
        Vec2::new(cup_w, cup_h),
    );
    let right_cup = Rect::from_min_size(
        Pos2::new(c.x + r - cup_w * 0.75, cup_y),
        Vec2::new(cup_w, cup_h),
    );
    p.rect_filled(left_cup, CornerRadius::same(2), color);
    p.rect_filled(right_cup, CornerRadius::same(2), color);
}

fn draw_earbuds_glyph(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let head_r = r * 0.44;
    let lx = c.x - r * 0.55;
    let rx = c.x + r * 0.55;
    let cy = c.y - r * 0.18;

    p.circle_filled(Pos2::new(lx, cy), head_r, color);
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(lx - head_r * 0.45, cy),
            Vec2::new(head_r * 0.65, r * 1.1),
        ),
        CornerRadius::same(1),
        color,
    );

    p.circle_filled(Pos2::new(rx, cy), head_r, color);
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(rx - head_r * 0.2, cy),
            Vec2::new(head_r * 0.65, r * 1.1),
        ),
        CornerRadius::same(1),
        color,
    );
}

/// Loads the embedded 64x64 RGBA OpenA2DP app icon (tilted green square + headphones).
pub fn app_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: ICON_64_RGBA.to_vec(),
        width: 64,
        height: 64,
    }
}
