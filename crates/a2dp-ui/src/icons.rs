//! Original clean-room vector icons and procedural window icon for OpenA2DP (Apache-2.0).

use std::f32::consts::PI;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

/// Draws the OpenA2DP brand mark (headphones + wireless arc) at the given size.
pub fn draw_brand_logo(ui: &mut egui::Ui, size: f32, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same((size * 0.24) as u8), Color32::from_rgb(26, 36, 26));
    p.rect_stroke(
        rect,
        CornerRadius::same((size * 0.24) as u8),
        Stroke::new(1.2_f32, accent),
        egui::StrokeKind::Inside,
    );
    draw_headphones_glyph(p, rect.center(), size * 0.34, accent);
}

/// Draws either over-ear headphones or true-wireless earbuds based on device name.
pub fn draw_device_icon(ui: &mut egui::Ui, device_name: &str, connected: bool, accent: Color32) {
    let size = 26.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();

    let bg = if connected {
        Color32::from_rgb(28, 42, 26)
    } else {
        Color32::from_rgb(30, 34, 42)
    };
    let fg = if connected {
        accent
    } else {
        Color32::from_rgb(130, 140, 155)
    };

    p.rect_filled(rect, CornerRadius::same(7), bg);

    let lower = device_name.to_lowercase();
    let is_buds = lower.contains("buds")
        || lower.contains("pods")
        || lower.contains("tws")
        || lower.contains("earbud")
        || lower.contains("freebuds")
        || lower.contains("wf-");

    if is_buds {
        draw_earbuds_glyph(p, rect.center(), size * 0.32, fg);
    } else {
        draw_headphones_glyph(p, rect.center(), size * 0.34, fg);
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
    // Headband arc
    let segs = 14;
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = PI + (i as f32 / segs as f32) * PI;
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r + r * 0.15));
    }
    p.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));

    // Left & right earcups
    let cup_w = r * 0.42;
    let cup_h = r * 0.78;
    let cup_y = c.y + r * 0.05;
    let left_cup = Rect::from_min_size(Pos2::new(c.x - r - cup_w * 0.25, cup_y), Vec2::new(cup_w, cup_h));
    let right_cup = Rect::from_min_size(Pos2::new(c.x + r - cup_w * 0.75, cup_y), Vec2::new(cup_w, cup_h));
    p.rect_filled(left_cup, CornerRadius::same(2), color);
    p.rect_filled(right_cup, CornerRadius::same(2), color);
}

fn draw_earbuds_glyph(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let head_r = r * 0.44;
    let lx = c.x - r * 0.55;
    let rx = c.x + r * 0.55;
    let cy = c.y - r * 0.18;

    // Left bud + stem
    p.circle_filled(Pos2::new(lx, cy), head_r, color);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(lx - head_r * 0.45, cy), Vec2::new(head_r * 0.65, r * 1.1)),
        CornerRadius::same(1),
        color,
    );

    // Right bud + stem
    p.circle_filled(Pos2::new(rx, cy), head_r, color);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(rx - head_r * 0.2, cy), Vec2::new(head_r * 0.65, r * 1.1)),
        CornerRadius::same(1),
        color,
    );
}

/// Generates a clean 64x64 RGBA window/taskbar icon procedurally (no external files).
pub fn app_window_icon() -> egui::IconData {
    let w = 64u32;
    let h = 64u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    let set_px = |buf: &mut [u8], x: i32, y: i32, c: [u8; 4]| {
        if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
            let idx = ((y as u32 * w + x as u32) * 4) as usize;
            buf[idx..idx + 4].copy_from_slice(&c);
        }
    };

    let bg = [18u8, 22, 28, 255];
    let border = [140u8, 233, 86, 255];
    let fg = [140u8, 233, 86, 255];

    // Rounded square background
    for y in 0..64i32 {
        for x in 0..64i32 {
            let dx = if x < 14 { 14 - x } else if x > 49 { x - 49 } else { 0 };
            let dy = if y < 14 { 14 - y } else if y > 49 { y - 49 } else { 0 };
            let d2 = dx * dx + dy * dy;
            if d2 <= 14 * 14 {
                let is_edge = d2 >= 12 * 12 || x < 2 || x > 61 || y < 2 || y > 61;
                set_px(&mut rgba, x, y, if is_edge { border } else { bg });
            }
        }
    }

    // Headphones arc + earcups
    let cx = 32.0_f32;
    let cy = 34.0_f32;
    for y in 12..38i32 {
        for x in 12..52i32 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dy <= 2.0 && (15.5..=20.0).contains(&dist) {
                set_px(&mut rgba, x, y, fg);
            }
        }
    }
    // Left & right earcups
    for y in 33..51i32 {
        for x in 12..21i32 {
            set_px(&mut rgba, x, y, fg);
        }
        for x in 43..52i32 {
            set_px(&mut rgba, x, y, fg);
        }
    }
    // Center audio wave bars
    for &(bx, bh) in &[(26, 8), (30, 14), (34, 10), (38, 16)] {
        for y in (42 - bh / 2)..(42 + bh / 2) {
            for x in bx..(bx + 2) {
                set_px(&mut rgba, x, y, [240, 245, 250, 255]);
            }
        }
    }

    egui::IconData {
        rgba,
        width: w,
        height: h,
    }
}
