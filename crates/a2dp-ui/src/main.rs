#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod driver_mgr;
mod icons;
mod ipc_client;

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use a2dp_ipc::{
    ApplySettingsRequest, ChannelMode, Codec, DeviceInfo, IpcRequest, IpcResponse,
    SamplingFrequency,
};
use driver_mgr::PnpA2dpDevice;
use eframe::egui::{self, Color32, CornerRadius, Margin, Pos2, Rect, RichText, Stroke, Vec2};

const BG_DARK: Color32 = Color32::from_rgb(15, 17, 21);
const BG_SIDEBAR: Color32 = Color32::from_rgb(12, 14, 18);
const BG_CARD: Color32 = Color32::from_rgb(22, 26, 32);
const BG_CARD_SELECTED: Color32 = Color32::from_rgb(25, 37, 25);
const BG_INPUT: Color32 = Color32::from_rgb(20, 24, 31);
const BG_POPUP: Color32 = Color32::from_rgb(20, 24, 31);
const BG_LOG: Color32 = Color32::from_rgb(16, 19, 24);
const ACCENT_GREEN: Color32 = Color32::from_rgb(140, 233, 86);
const TEXT_MUTED: Color32 = Color32::from_rgb(138, 148, 164);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(40, 46, 56);

const AUTO_REFRESH_INTERVAL: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivePage {
    Device,
    Logs,
}

fn configure_fonts(ctx: &egui::Context) {
    #[cfg(windows)]
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            family.insert(0, "segoe_ui".to_owned());
        }
        ctx.set_fonts(fonts);
    }
    #[cfg(not(windows))]
    let _ = ctx;
}

fn apply_rounded_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_DARK;
    visuals.window_fill = BG_POPUP;
    visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(48, 56, 68));
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD;
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(12);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(135),
    };
    visuals.selection.bg_fill = Color32::from_rgb(28, 44, 26);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_GREEN);

    let r = CornerRadius::same(10);
    visuals.widgets.noninteractive.corner_radius = r;
    visuals.widgets.inactive.corner_radius = r;
    visuals.widgets.hovered.corner_radius = r;
    visuals.widgets.active.corner_radius = r;
    visuals.widgets.open.corner_radius = r;

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(24, 28, 36);
    visuals.widgets.inactive.weak_bg_fill = BG_INPUT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(34, 41, 52);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(28, 34, 44);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(65, 76, 92));

    visuals.widgets.active.bg_fill = Color32::from_rgb(42, 50, 64);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(34, 41, 52);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_GREEN);

    visuals.widgets.open.bg_fill = Color32::from_rgb(24, 29, 38);
    visuals.widgets.open.weak_bg_fill = Color32::from_rgb(24, 29, 38);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(76, 128, 62));

    ctx.style_mut(|style| {
        style.visuals = visuals;
        // Disable text selection everywhere globally (re-enabled only inside the logs view).
        style.interaction.selectable_labels = false;
        // Slim, subtle, solid (non-overlapping) scrollbar.
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.bar_inner_margin = 10.0;
        style.spacing.scroll.bar_outer_margin = 2.0;
        style.spacing.scroll.foreground_color = false;
    });
}

/// Clean, sleek dark dropdown option row with subtle emerald active highlight and checkmark.
fn dropdown_option<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    current: &mut T,
    value: T,
    label: &str,
) -> bool {
    let selected = *current == value;
    let width = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), egui::Sense::click());
    let p = ui.painter();

    let bg = if selected {
        Color32::from_rgb(26, 40, 25)
    } else if resp.hovered() {
        Color32::from_rgb(30, 36, 46)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, CornerRadius::same(8), bg);
    }
    if selected {
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(140, 233, 86, 70)),
            egui::StrokeKind::Inside,
        );
    }

    let text_color = if selected {
        ACCENT_GREEN
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        Color32::from_rgb(210, 216, 226)
    };
    p.text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        text_color,
    );

    if selected {
        let c = Pos2::new(rect.right() - 14.0, rect.center().y);
        let p1 = Pos2::new(c.x - 4.0, c.y + 0.5);
        let p2 = Pos2::new(c.x - 1.0, c.y + 3.5);
        let p3 = Pos2::new(c.x + 4.5, c.y - 3.2);
        p.add(egui::Shape::line(
            vec![p1, p2, p3],
            Stroke::new(1.7_f32, ACCENT_GREEN),
        ));
    }

    if resp.clicked() {
        let changed = *current != value;
        *current = value;
        ui.close_menu();
        return changed;
    }
    false
}

/// Paints an ultra-subtle, buttery-smooth GPU-interpolated radial glow (zero banding/rings).
fn paint_ambient_background(ui: &egui::Ui) {
    let rect = ui.max_rect();
    let center = Pos2::new(rect.left() + rect.width() * 0.45, rect.top() - 30.0);
    let rx = rect.width() * 0.68;
    let ry = rect.height() * 0.52;

    let mut mesh = egui::Mesh::default();
    let center_col = Color32::from_rgb(24, 32, 28);
    let edge_col = BG_DARK;

    mesh.vertices.push(egui::epaint::Vertex {
        pos: center,
        uv: Pos2::ZERO,
        color: center_col,
    });

    let segs: u32 = 48;
    for i in 0..=segs {
        let a = (i as f32 / segs as f32) * TAU;
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(center.x + a.cos() * rx, center.y + a.sin() * ry),
            uv: Pos2::ZERO,
            color: edge_col,
        });
    }
    for i in 1..=segs {
        mesh.indices.push(0);
        mesh.indices.push(i);
        mesh.indices.push(i + 1);
    }

    ui.painter().add(egui::Shape::mesh(mesh));
}

fn status_dot(ui: &mut egui::Ui, color: Color32, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0 + 2.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
}

/// Reference-style sleek pill toggle switch.
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = Vec2::new(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
    let p = ui.painter();
    let bg = if *on {
        ACCENT_GREEN
    } else {
        Color32::from_rgb(46, 53, 66)
    };
    let radius = rect.height() * 0.5;
    p.rect_filled(rect, CornerRadius::same(radius as u8), bg);
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let knob_color = if *on {
        Color32::from_rgb(14, 18, 14)
    } else {
        Color32::from_rgb(205, 212, 222)
    };
    p.circle_filled(Pos2::new(knob_x, rect.center().y), radius - 3.0, knob_color);
    resp
}

/// Reference-style custom green bitrate slider with slim track, green progress bar, and min/max labels.
/// Returns true if the user changed the value.
fn bitrate_slider(ui: &mut egui::Ui, value: &mut u32, min: u32, max: u32, enabled: bool) -> bool {
    let max = max.max(min + 1);
    *value = (*value).clamp(min, max);
    let prev = *value;

    ui.horizontal(|ui| {
        ui.label(RichText::new("Target bitrate").size(12.0).color(TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} kbps", *value))
                    .size(12.5)
                    .strong()
                    .color(if enabled { ACCENT_GREEN } else { TEXT_MUTED }),
            );
        });
    });
    ui.add_space(5.0);

    let width = ui.available_width().max(120.0);
    let sense = if enabled {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 20.0), sense);

    let pad = 8.0;
    let track_left = rect.left() + pad;
    let track_right = (rect.right() - pad).max(track_left + 1.0);

    if enabled && (resp.clicked() || resp.dragged()) {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
            *value = min + ((max - min) as f32 * t).round() as u32;
        }
    }

    let frac = ((*value - min) as f32 / (max - min) as f32).clamp(0.0, 1.0);
    let knob_x = egui::lerp(track_left..=track_right, frac);
    let cy = rect.center().y;
    let p = ui.painter();

    let track_rect = Rect::from_min_max(
        Pos2::new(track_left, cy - 2.0),
        Pos2::new(track_right, cy + 2.0),
    );
    p.rect_filled(track_rect, CornerRadius::same(2), Color32::from_rgb(44, 50, 62));

    let active_color = if enabled {
        ACCENT_GREEN
    } else {
        Color32::from_rgb(80, 92, 82)
    };
    let fill_rect = Rect::from_min_max(
        Pos2::new(track_left, cy - 2.0),
        Pos2::new(knob_x, cy + 2.0),
    );
    p.rect_filled(fill_rect, CornerRadius::same(2), active_color);

    let thumb_r = if enabled && (resp.hovered() || resp.dragged()) {
        7.5_f32
    } else {
        6.5_f32
    };
    p.circle_filled(Pos2::new(knob_x, cy), thumb_r, active_color);
    p.circle_stroke(
        Pos2::new(knob_x, cy),
        thumb_r,
        Stroke::new(1.5_f32, BG_CARD),
    );

    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{min} kbps")).size(11.0).color(TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{max} kbps")).size(11.0).color(TEXT_MUTED));
        });
    });

    *value != prev
}

fn service_log_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("OpenA2DP").join("service.log")
}

fn read_tail_lines(path: &PathBuf, max_lines: usize) -> Result<Vec<String>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut lines: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
    if lines.len() > max_lines {
        lines.drain(..lines.len() - max_lines);
    }
    Ok(lines)
}

#[derive(Clone)]
enum SidebarEntry {
    OpenA2dp {
        service_dev: DeviceInfo,
        pnp: Option<PnpA2dpDevice>,
    },
    StockWindows {
        pnp: PnpA2dpDevice,
    },
}

impl SidebarEntry {
    fn key(&self) -> String {
        match self {
            SidebarEntry::OpenA2dp { service_dev, .. } => service_dev.address.to_lowercase(),
            SidebarEntry::StockWindows { pnp } => pnp.instance_id.to_lowercase(),
        }
    }

    fn name(&self) -> &str {
        match self {
            SidebarEntry::OpenA2dp { service_dev, .. } => &service_dev.name,
            SidebarEntry::StockWindows { pnp } => &pnp.name,
        }
    }
}

struct IpcPollResult {
    service_online: bool,
    mock_mode: bool,
    devices: Vec<DeviceInfo>,
}

struct OpenA2dpApp {
    logo_tex: egui::TextureHandle,
    active_page: ActivePage,
    entries: Vec<SidebarEntry>,
    selected_idx: usize,
    service_online: bool,
    mock_mode: bool,
    draft_codec: Codec,
    draft_freq: SamplingFrequency,
    draft_channel: ChannelMode,
    draft_bitrate: u32,
    draft_abr: bool,
    draft_dirty: bool,
    switch_busy: bool,
    switch_rx: Option<mpsc::Receiver<Result<String, String>>>,
    ipc_rx: Option<mpsc::Receiver<IpcPollResult>>,
    last_auto_refresh: Instant,
    service_devices: Vec<DeviceInfo>,
    pnp_devices: Vec<PnpA2dpDevice>,
    log_lines: Vec<String>,
    log_error: Option<String>,
    log_auto_refresh: bool,
    log_only_warnings: bool,
    log_last_read: Instant,
    log_copied_at: Option<Instant>,
}

impl OpenA2dpApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        let logo_tex = icons::load_brand_texture(&cc.egui_ctx);
        let mut app = Self {
            logo_tex,
            active_page: ActivePage::Device,
            entries: Vec::new(),
            selected_idx: 0,
            service_online: false,
            mock_mode: false,
            draft_codec: Codec::SBC,
            draft_freq: SamplingFrequency::Khz48,
            draft_channel: ChannelMode::Stereo,
            draft_bitrate: 328,
            draft_abr: false,
            draft_dirty: false,
            switch_busy: false,
            switch_rx: None,
            ipc_rx: None,
            last_auto_refresh: Instant::now(),
            service_devices: Vec::new(),
            pnp_devices: Vec::new(),
            log_lines: Vec::new(),
            log_error: None,
            log_auto_refresh: true,
            log_only_warnings: false,
            log_last_read: Instant::now() - Duration::from_secs(10),
            log_copied_at: None,
        };
        app.refresh();
        app.reload_logs();
        app
    }

    fn reload_logs(&mut self) {
        self.log_last_read = Instant::now();
        let path = service_log_path();
        match read_tail_lines(&path, 400) {
            Ok(lines) => {
                self.log_lines = lines;
                self.log_error = None;
            }
            Err(e) => {
                self.log_lines.clear();
                self.log_error = Some(e);
            }
        }
    }

    fn rebuild_entries(&mut self, force_sync_draft: bool) {
        let prev_key = self.entries.get(self.selected_idx).map(|e| e.key());

        let mut merged = Vec::new();
        let mut matched_pnp = vec![false; self.pnp_devices.len()];

        for dev in &self.service_devices {
            let dev_addr_lc = dev.address.to_lowercase();
            let mut found_pnp = None;
            for (idx, pnp) in self.pnp_devices.iter().enumerate() {
                if !matched_pnp[idx]
                    && ((!pnp.bt_mac.is_empty() && dev_addr_lc.ends_with(&pnp.bt_mac))
                        || pnp.name.eq_ignore_ascii_case(&dev.name))
                {
                    matched_pnp[idx] = true;
                    found_pnp = Some(pnp.clone());
                    break;
                }
            }
            merged.push(SidebarEntry::OpenA2dp {
                service_dev: dev.clone(),
                pnp: found_pnp,
            });
        }

        let mut stock_list: Vec<PnpA2dpDevice> = self
            .pnp_devices
            .iter()
            .enumerate()
            .filter(|(idx, _)| !matched_pnp[*idx])
            .map(|(_, p)| p.clone())
            .collect();
        stock_list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        for pnp in stock_list {
            merged.push(SidebarEntry::StockWindows { pnp });
        }

        self.entries = merged;
        let selected_changed = if let Some(key) = prev_key {
            if let Some(pos) = self.entries.iter().position(|e| e.key() == key) {
                self.selected_idx = pos;
                false
            } else {
                self.selected_idx = 0;
                true
            }
        } else {
            self.selected_idx = 0;
            true
        };

        if force_sync_draft || selected_changed || !self.draft_dirty {
            self.sync_draft_from_selected();
        }
    }

    fn sync_draft_from_selected(&mut self) {
        if let Some(SidebarEntry::OpenA2dp { service_dev: d, .. }) =
            self.entries.get(self.selected_idx)
        {
            self.draft_codec = d.codec;
            self.draft_freq = d.sampling_frequency;
            self.draft_channel = d.channel_mode;
            self.draft_bitrate = d.bitrate_kbps;
            self.draft_abr = d.adaptive_bitrate;
            self.draft_dirty = false;
        }
    }

    /// Lightweight non-blocking background IPC poll for automatic UI refresh.
    fn spawn_background_ipc_poll(&mut self) {
        if self.ipc_rx.is_some() {
            return;
        }
        self.last_auto_refresh = Instant::now();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let (service_online, mock_mode) = match ipc_client::send_request(&IpcRequest::GetStatus)
            {
                Ok(IpcResponse::ServiceStatus {
                    running, mock_mode, ..
                }) => (running, mock_mode),
                _ => {
                    let _ = tx.send(IpcPollResult {
                        service_online: false,
                        mock_mode: false,
                        devices: Vec::new(),
                    });
                    return;
                }
            };

            let devices = match ipc_client::send_request(&IpcRequest::ListDevices) {
                Ok(IpcResponse::Devices { mut devices }) => {
                    devices.sort_by(|a, b| {
                        b.connected
                            .cmp(&a.connected)
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                    devices
                }
                _ => Vec::new(),
            };

            let _ = tx.send(IpcPollResult {
                service_online,
                mock_mode,
                devices,
            });
        });
        self.ipc_rx = Some(rx);
    }

    /// Manual full refresh (PnP scan + immediate IPC refresh + resync draft).
    fn refresh(&mut self) {
        self.last_auto_refresh = Instant::now();
        if let Ok(devs) = driver_mgr::list_pnp_a2dp_devices() {
            self.pnp_devices = devs;
        }

        match ipc_client::send_request(&IpcRequest::GetStatus) {
            Ok(IpcResponse::ServiceStatus {
                running, mock_mode, ..
            }) => {
                self.service_online = running;
                self.mock_mode = mock_mode;
            }
            _ => {
                self.service_online = false;
                self.service_devices.clear();
                self.rebuild_entries(true);
                return;
            }
        }

        if let Ok(IpcResponse::Devices { mut devices }) =
            ipc_client::send_request(&IpcRequest::ListDevices)
        {
            devices.sort_by(|a, b| {
                b.connected
                    .cmp(&a.connected)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            self.service_devices = devices;
            self.rebuild_entries(true);
        }
    }

    fn trigger_driver_switch(&mut self, instance_id: String, to_opena2dp: bool) {
        if self.switch_busy {
            return;
        }
        self.switch_busy = true;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = driver_mgr::switch_device_driver(&instance_id, to_opena2dp);
            let _ = tx.send(res);
        });
        self.switch_rx = Some(rx);
    }

    fn apply_changes(&mut self) {
        let Some(SidebarEntry::OpenA2dp {
            service_dev: dev, ..
        }) = self.entries.get(self.selected_idx)
        else {
            return;
        };
        let req = IpcRequest::ApplySettings(ApplySettingsRequest {
            address: dev.address.clone(),
            codec: self.draft_codec,
            channel_mode: self.draft_channel,
            sampling_frequency: self.draft_freq,
            bitrate_kbps: self.draft_bitrate,
            adaptive_bitrate: self.draft_abr,
        });
        if let Ok(IpcResponse::Applied { .. }) = ipc_client::send_request(&req) {
            self.draft_dirty = false;
            self.refresh();
        }
    }

    fn render_logs_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.log_auto_refresh {
            if self.log_last_read.elapsed() >= Duration::from_secs(2) {
                self.reload_logs();
            }
            ctx.request_repaint_after(Duration::from_secs(2));
        }

        ui.label(
            RichText::new("SYSTEM  /  Service Logs")
                .size(11.5)
                .color(TEXT_MUTED),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Service Logs")
                        .size(26.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.label(
                    RichText::new(service_log_path().display().to_string())
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let refresh_btn = egui::Button::new(
                    RichText::new("Refresh").color(Color32::BLACK).strong(),
                )
                .fill(ACCENT_GREEN)
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(88.0, 34.0));
                if ui.add(refresh_btn).clicked() {
                    self.reload_logs();
                }

                let copy_btn = egui::Button::new("Copy all")
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(84.0, 34.0));
                if ui.add(copy_btn).clicked() {
                    ctx.copy_text(self.log_lines.join("\n"));
                    self.log_copied_at = Some(Instant::now());
                }

                #[cfg(windows)]
                {
                    let folder_btn = egui::Button::new("Open folder")
                        .corner_radius(CornerRadius::same(10))
                        .min_size(Vec2::new(98.0, 34.0));
                    if ui.add(folder_btn).clicked() {
                        if let Some(dir) = service_log_path().parent() {
                            let _ = std::process::Command::new("explorer").arg(dir).spawn();
                        }
                    }
                }
            });
        });

        ui.add_space(14.0);

        egui::Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let all_btn = egui::Button::new(
                        RichText::new("All entries").color(if !self.log_only_warnings {
                            Color32::BLACK
                        } else {
                            Color32::WHITE
                        }),
                    )
                    .fill(if !self.log_only_warnings {
                        ACCENT_GREEN
                    } else {
                        Color32::from_rgb(30, 35, 44)
                    })
                    .corner_radius(CornerRadius::same(16))
                    .min_size(Vec2::new(96.0, 28.0));
                    if ui.add(all_btn).clicked() {
                        self.log_only_warnings = false;
                    }

                    let warn_btn = egui::Button::new(
                        RichText::new("WARN / ERROR").color(if self.log_only_warnings {
                            Color32::BLACK
                        } else {
                            Color32::WHITE
                        }),
                    )
                    .fill(if self.log_only_warnings {
                        Color32::from_rgb(245, 185, 75)
                    } else {
                        Color32::from_rgb(30, 35, 44)
                    })
                    .corner_radius(CornerRadius::same(16))
                    .min_size(Vec2::new(118.0, 28.0));
                    if ui.add(warn_btn).clicked() {
                        self.log_only_warnings = true;
                    }

                    ui.separator();
                    ui.label(RichText::new("Auto-refresh (2s)").size(12.0).color(TEXT_MUTED));
                    toggle_switch(ui, &mut self.log_auto_refresh);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{} lines  •  Right-click copies selection", self.log_lines.len()))
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                        if let Some(t) = self.log_copied_at {
                            if t.elapsed() < Duration::from_millis(1600) {
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new("Copied!")
                                        .size(12.0)
                                        .strong()
                                        .color(ACCENT_GREEN),
                                );
                                ctx.request_repaint_after(Duration::from_millis(200));
                            } else {
                                self.log_copied_at = None;
                            }
                        }
                    });
                });
            });

        ui.add_space(12.0);

        egui::Frame::new()
            .fill(BG_LOG)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height((ui.available_height() - 10.0).max(260.0));

                // Re-enable text selection ONLY inside the logs viewer
                ui.style_mut().interaction.selectable_labels = true;

                if let Some(err) = &self.log_error {
                    ui.colored_label(
                        Color32::from_rgb(235, 110, 110),
                        format!("Cannot read log: {err}"),
                    );
                    return;
                }

                let filtered_text = {
                    let mut out = String::new();
                    for line in &self.log_lines {
                        let is_err = line.contains(" ERROR ");
                        let is_warn = line.contains(" WARN ");
                        if self.log_only_warnings && !is_err && !is_warn {
                            continue;
                        }
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(line);
                    }
                    out
                };

                if filtered_text.is_empty() {
                    ui.label(
                        RichText::new("No matching log entries.")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                    return;
                }

                let mut layouter =
                    |ui: &egui::Ui, buf: &str, wrap_width: f32| {
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap.max_width = wrap_width;
                        let font_id = egui::FontId::monospace(11.5);
                        let full = buf;
                        let lines: Vec<&str> = full.split('\n').collect();
                        for (idx, line) in lines.iter().enumerate() {
                            let color = if line.contains(" ERROR ") {
                                Color32::from_rgb(245, 108, 108)
                            } else if line.contains(" WARN ") {
                                Color32::from_rgb(245, 192, 92)
                            } else if line.contains("Auto-start OK")
                                || line.contains("AVRCP")
                                || line.contains("AVDTP_START")
                            {
                                ACCENT_GREEN
                            } else {
                                Color32::from_rgb(198, 206, 218)
                            };
                            job.append(
                                line,
                                0.0,
                                egui::TextFormat {
                                    font_id: font_id.clone(),
                                    color,
                                    ..Default::default()
                                },
                            );
                            if idx + 1 < lines.len() {
                                job.append(
                                    "\n",
                                    0.0,
                                    egui::TextFormat {
                                        font_id: font_id.clone(),
                                        color,
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                        ui.fonts(|f| f.layout_job(job))
                    };

                egui::ScrollArea::vertical()
                    .id_salt("service_logs_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let mut ro_slice: &str = filtered_text.as_str();
                        let output = egui::TextEdit::multiline(&mut ro_slice)
                            .id_salt("service_logs_text")
                            .frame(false)
                            .desired_width(f32::INFINITY)
                            .layouter(&mut layouter)
                            .show(ui);

                        // Smooth edge auto-scroll when dragging a selection past the visible area
                        if output.response.dragged() {
                            if let Some(pos) = ctx.pointer_interact_pos() {
                                let clip = ui.clip_rect();
                                let edge = 30.0_f32;
                                if pos.y < clip.top() + edge {
                                    let speed =
                                        ((clip.top() + edge - pos.y) / edge).clamp(0.25, 2.5) * 14.0;
                                    ui.scroll_with_delta(Vec2::new(0.0, speed));
                                    ctx.request_repaint();
                                } else if pos.y > clip.bottom() - edge {
                                    let speed =
                                        ((pos.y - (clip.bottom() - edge)) / edge).clamp(0.25, 2.5)
                                            * 14.0;
                                    ui.scroll_with_delta(Vec2::new(0.0, -speed));
                                    ctx.request_repaint();
                                }
                            }
                        }

                        // Terminal-style right-click: copy selected text immediately
                        if output.response.secondary_clicked() {
                            if let Some(range) = output.cursor_range {
                                let a = range.primary.ccursor.index;
                                let b = range.secondary.ccursor.index;
                                let (start, end) = if a <= b { (a, b) } else { (b, a) };
                                if start < end {
                                    let selected: String = filtered_text
                                        .chars()
                                        .skip(start)
                                        .take(end - start)
                                        .collect();
                                    if !selected.is_empty() {
                                        ctx.copy_text(selected);
                                        self.log_copied_at = Some(Instant::now());
                                    }
                                }
                            }
                        }
                    });
            });
    }
}

impl eframe::App for OpenA2dpApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Periodic automatic background UI refresh (device connect/disconnect, codec/bitrate live state)
        if self.last_auto_refresh.elapsed() >= AUTO_REFRESH_INTERVAL {
            self.spawn_background_ipc_poll();
        }
        ctx.request_repaint_after(AUTO_REFRESH_INTERVAL);

        if let Some(rx) = &self.ipc_rx {
            if let Ok(res) = rx.try_recv() {
                self.ipc_rx = None;
                self.service_online = res.service_online;
                self.mock_mode = res.mock_mode;
                self.service_devices = res.devices;
                self.rebuild_entries(false);
            } else {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        }

        if let Some(rx) = &self.switch_rx {
            if let Ok(res) = rx.try_recv() {
                self.switch_rx = None;
                self.switch_busy = false;
                if res.is_ok() {
                    self.refresh();
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }

        apply_rounded_dark_theme(ctx);

        // Clean bottom live status bar (metrics on left, Service Logs toggle on right)
        egui::TopBottomPanel::bottom("live_status")
            .exact_height(44.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(26, 30, 38)))
                    .inner_margin(Margin::symmetric(16, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let status_color = if self.service_online {
                        ACCENT_GREEN
                    } else {
                        Color32::from_rgb(235, 87, 87)
                    };
                    status_dot(ui, status_color, 4.0);
                    ui.colored_label(
                        status_color,
                        if self.service_online {
                            "Driver active"
                        } else {
                            "Service offline"
                        },
                    );
                    ui.separator();
                    if let Some(SidebarEntry::OpenA2dp { service_dev: d, .. }) =
                        self.entries.get(self.selected_idx)
                    {
                        if d.connected {
                            icons::draw_wave_icon(ui, ACCENT_GREEN);
                        }
                        ui.label(
                            RichText::new(format!("CODEC: {}", d.codec.display_name())).strong(),
                        );
                        ui.separator();
                        ui.label(format!("BITRATE: {} kbps", d.bitrate_kbps));
                        ui.separator();
                        ui.label(format!("FREQ: {}", d.sampling_frequency.label()));
                    } else if let Some(SidebarEntry::StockWindows { pnp }) =
                        self.entries.get(self.selected_idx)
                    {
                        ui.label(
                            RichText::new(format!(
                                "DRIVER: {} (Windows Stock)",
                                if pnp.provider.is_empty() {
                                    "Microsoft"
                                } else {
                                    &pnp.provider
                                }
                            ))
                            .color(TEXT_MUTED),
                        );
                    }

                    // Right side: compact Service Logs button
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let logs_active = self.active_page == ActivePage::Logs;
                        let fill = if logs_active {
                            Color32::from_rgb(25, 37, 25)
                        } else {
                            Color32::from_rgb(20, 24, 31)
                        };
                        let stroke = if logs_active {
                            Stroke::new(1.0_f32, ACCENT_GREEN)
                        } else {
                            Stroke::new(1.0_f32, Color32::from_rgb(38, 44, 54))
                        };
                        let logs_resp = egui::Frame::new()
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 3))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                // Inherit right_to_left layout so Frame shrinks tightly to content:
                                // label goes on the right, icon immediately to its left.
                                ui.label(
                                    RichText::new("Service Logs")
                                        .size(12.0)
                                        .strong()
                                        .color(if logs_active {
                                            ACCENT_GREEN
                                        } else {
                                            Color32::from_rgb(210, 216, 226)
                                        }),
                                );
                                icons::draw_logs_icon_small(ui, logs_active, ACCENT_GREEN);
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if logs_resp.clicked() {
                            if self.active_page == ActivePage::Logs {
                                self.active_page = ActivePage::Device;
                            } else {
                                self.active_page = ActivePage::Logs;
                                self.reload_logs();
                            }
                        }
                    });
                });
            });

        // Left sidebar
        egui::SidePanel::left("devices_panel")
            .exact_width(270.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(24, 28, 36)))
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.image((self.logo_tex.id(), Vec2::splat(38.0)));
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("OpenA2DP")
                                    .size(18.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            if self.mock_mode {
                                ui.colored_label(TEXT_MUTED, "(mock)");
                            }
                        });
                        ui.label(
                            RichText::new("Native A2DP Driver")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(18.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new("MY DEVICES").size(11.0).strong().color(TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icons::refresh_icon_button(ui, TEXT_MUTED, Color32::WHITE) {
                            self.refresh();
                        }
                    });
                });
                ui.add_space(10.0);

                let mut clicked_idx = None;
                for (i, entry) in self.entries.iter().enumerate() {
                    let is_selected = self.active_page == ActivePage::Device && i == self.selected_idx;
                    let fill = if is_selected {
                        Color32::from_rgb(26, 31, 38)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if is_selected {
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(140, 233, 86, 120))
                    } else {
                        Stroke::new(1.0_f32, Color32::TRANSPARENT)
                    };

                    let (connected, subtitle, sub_color, dot_color) = match entry {
                        SidebarEntry::OpenA2dp { service_dev: dev, .. } => {
                            let sub = if dev.connected {
                                format!("OpenA2DP • {}", dev.codec.display_name())
                            } else {
                                format!("OpenA2DP • Offline ({})", dev.codec.display_name())
                            };
                            let col = if dev.connected { ACCENT_GREEN } else { TEXT_MUTED };
                            (dev.connected, sub, col, col)
                        }
                        SidebarEntry::StockWindows { pnp } => {
                            let sub = if pnp.is_opena2dp {
                                "OpenA2DP • Reconnecting...".to_string()
                            } else {
                                "Microsoft Stock (SBC/AAC)".to_string()
                            };
                            (false, sub, TEXT_MUTED, Color32::from_rgb(90, 100, 115))
                        }
                    };

                    let frame_resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                icons::draw_device_icon(ui, entry.name(), connected, ACCENT_GREEN);
                                ui.add_space(2.0);
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(entry.name())
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                status_dot(ui, dot_color, 3.5);
                                            },
                                        );
                                    });
                                    ui.label(RichText::new(subtitle).size(11.0).color(sub_color));
                                });
                            });
                        });

                    if is_selected {
                        let r = frame_resp.response.rect;
                        let pill = Rect::from_min_size(
                            Pos2::new(r.left() + 2.0, r.top() + 10.0),
                            Vec2::new(3.0, (r.height() - 20.0).max(12.0)),
                        );
                        ui.painter()
                            .rect_filled(pill, CornerRadius::same(2), ACCENT_GREEN);
                    }

                    if frame_resp.response.interact(egui::Sense::click()).clicked() {
                        clicked_idx = Some(i);
                    }
                    ui.add_space(6.0);
                }

                if let Some(i) = clicked_idx {
                    self.selected_idx = i;
                    self.active_page = ActivePage::Device;
                    self.sync_draft_from_selected();
                }
            });

        // Main content area with ultra-subtle GPU-smoothed ambient glow
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_DARK)
                    .inner_margin(Margin {
                        left: 26,
                        right: 16,
                        top: 20,
                        bottom: 16,
                    }),
            )
            .show(ctx, |ui| {
                paint_ambient_background(ui);

                if self.active_page == ActivePage::Logs {
                    self.render_logs_page(ui, ctx);
                    return;
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let Some(selected_entry) = self.entries.get(self.selected_idx).cloned() else {
                            ui.heading("No Bluetooth A2DP devices detected");
                            ui.label(
                                RichText::new(
                                    "Pair your Bluetooth headphones in Windows Settings and click Refresh.",
                                )
                                .color(TEXT_MUTED),
                            );
                            return;
                        };

                        ui.label(
                            RichText::new(format!("DEVICES  /  {}", selected_entry.name()))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(6.0);

                        match selected_entry {
                            SidebarEntry::StockWindows { pnp } => {
                                ui.horizontal(|ui| {
                                    status_dot(ui, TEXT_MUTED, 3.5);
                                    ui.colored_label(
                                        TEXT_MUTED,
                                        RichText::new("MICROSOFT STOCK DRIVER (SBC / AAC)")
                                            .size(11.0)
                                            .strong(),
                                    );
                                });
                                ui.label(
                                    RichText::new(&pnp.name)
                                        .size(26.0)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                                if !pnp.bt_mac.is_empty() {
                                    ui.label(
                                        RichText::new(pnp.bt_mac.to_uppercase())
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                }

                                ui.add_space(18.0);
                                egui::Frame::new()
                                    .fill(BG_CARD)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(14))
                                    .inner_margin(Margin::same(20))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new("Standard Windows Bluetooth A2DP Driver")
                                                .size(16.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(
                                                "This device currently uses Microsoft's built-in A2DP driver (SBC / AAC). Keep it here for standard AAC/SBC earbuds, or switch it to OpenA2DP to unlock aptX / aptX HD / LDAC / SBC XQ and Multipoint control.",
                                            )
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "Current provider: {}  •  AVRCP: {}",
                                                if pnp.provider.is_empty() {
                                                    "Microsoft"
                                                } else {
                                                    &pnp.provider
                                                },
                                                pnp.avrcp_state
                                            ))
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(14.0);
                                        let btn = egui::Button::new(
                                            RichText::new(if self.switch_busy {
                                                "Switching driver..."
                                            } else {
                                                "Switch to OpenA2DP Driver"
                                            })
                                            .color(Color32::BLACK)
                                            .strong(),
                                        )
                                        .fill(ACCENT_GREEN)
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(Vec2::new(220.0, 36.0));
                                        if ui.add_enabled(!self.switch_busy, btn).clicked() {
                                            self.trigger_driver_switch(pnp.instance_id.clone(), true);
                                        }
                                    });
                            }
                            SidebarEntry::OpenA2dp {
                                service_dev: dev,
                                pnp,
                            } => {
                                // Header row
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            let color = if dev.connected {
                                                ACCENT_GREEN
                                            } else {
                                                TEXT_MUTED
                                            };
                                            status_dot(ui, color, 3.5);
                                            let status = if dev.connected {
                                                "CONNECTED • OPENA2DP DRIVER"
                                            } else {
                                                "DISCONNECTED • OPENA2DP DRIVER"
                                            };
                                            ui.colored_label(
                                                color,
                                                RichText::new(status).size(11.0).strong(),
                                            );
                                        });
                                        ui.label(
                                            RichText::new(&dev.name)
                                                .size(26.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        ui.label(
                                            RichText::new(&dev.address)
                                                .size(12.0)
                                                .color(TEXT_MUTED),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let apply_btn = egui::Button::new(
                                                RichText::new("Apply changes  >")
                                                    .color(Color32::BLACK)
                                                    .strong(),
                                            )
                                            .fill(ACCENT_GREEN)
                                            .corner_radius(CornerRadius::same(10))
                                            .min_size(Vec2::new(142.0, 36.0));
                                            if ui.add(apply_btn).clicked() {
                                                self.apply_changes();
                                            }
                                            let diag_btn = egui::Button::new("Run diagnostics")
                                                .corner_radius(CornerRadius::same(10))
                                                .min_size(Vec2::new(126.0, 36.0));
                                            if ui.add(diag_btn).clicked() {
                                                let _ = ipc_client::send_request(
                                                    &IpcRequest::RunDiagnostics {
                                                        address: dev.address.clone(),
                                                    },
                                                );
                                                self.active_page = ActivePage::Logs;
                                                self.reload_logs();
                                            }
                                        },
                                    );
                                });

                                // Per-device Driver Control bar
                                if let Some(pnp_info) = pnp {
                                    ui.add_space(12.0);
                                    egui::Frame::new()
                                        .fill(BG_CARD)
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .corner_radius(CornerRadius::same(14))
                                        .inner_margin(Margin::symmetric(14, 10))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Driver: OpenA2DP v{}  •  AVRCP: {}",
                                                        if pnp_info.version.is_empty() {
                                                            "0.26"
                                                        } else {
                                                            &pnp_info.version
                                                        },
                                                        pnp_info.avrcp_state
                                                    ))
                                                    .size(12.0)
                                                    .color(TEXT_MUTED),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let restore_btn = egui::Button::new(
                                                            if self.switch_busy {
                                                                "Switching..."
                                                            } else {
                                                                "Restore Microsoft Driver"
                                                            },
                                                        )
                                                        .corner_radius(CornerRadius::same(10))
                                                        .min_size(Vec2::new(176.0, 28.0));
                                                        if ui
                                                            .add_enabled(
                                                                !self.switch_busy,
                                                                restore_btn,
                                                            )
                                                            .clicked()
                                                        {
                                                            self.trigger_driver_switch(
                                                                pnp_info.instance_id.clone(),
                                                                false,
                                                            );
                                                        }
                                                    },
                                                );
                                            });
                                        });
                                }

                                ui.add_space(16.0);
                                ui.label(
                                    RichText::new("Codec")
                                        .size(15.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                                ui.label(
                                    RichText::new("Select the codec used for audio streaming.")
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(10.0);

                                // Strictly equal-size codec cards spanning full content width
                                let avail_w = ui.available_width().max(260.0);
                                let cols = if avail_w >= 680.0 {
                                    3
                                } else if avail_w >= 440.0 {
                                    2
                                } else {
                                    1
                                };
                                let gap = 12.0;
                                let card_margin = 12_i8;
                                let card_w =
                                    ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                                let card_inner_w = (card_w - (card_margin as f32 * 2.0)).max(140.0);
                                let card_inner_h = 46.0;

                                for row in dev.supports.chunks(cols) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap;
                                        for codec in row {
                                            let is_disabled = *codec == Codec::AAC;
                                            let selected = !is_disabled && *codec == self.draft_codec;
                                            let fill = if is_disabled {
                                                Color32::from_rgb(18, 21, 26)
                                            } else if selected {
                                                BG_CARD_SELECTED
                                            } else {
                                                BG_CARD
                                            };
                                            let stroke = if is_disabled {
                                                Stroke::new(1.0_f32, Color32::from_rgb(30, 34, 42))
                                            } else if selected {
                                                Stroke::new(1.5_f32, ACCENT_GREEN)
                                            } else {
                                                Stroke::new(1.0_f32, BORDER_SUBTLE)
                                            };
                                            let badge_fill = if is_disabled {
                                                Color32::from_rgb(28, 32, 40)
                                            } else if selected {
                                                ACCENT_GREEN
                                            } else {
                                                Color32::from_rgb(38, 44, 54)
                                            };
                                            let badge_text = if is_disabled {
                                                Color32::from_rgb(88, 96, 108)
                                            } else if selected {
                                                Color32::BLACK
                                            } else {
                                                Color32::WHITE
                                            };
                                            let title_color = if is_disabled {
                                                Color32::from_rgb(95, 103, 116)
                                            } else {
                                                Color32::WHITE
                                            };
                                            let desc_color = if is_disabled {
                                                Color32::from_rgb(76, 83, 95)
                                            } else {
                                                TEXT_MUTED
                                            };
                                            let desc_text = if is_disabled {
                                                "Disabled (Windows Stock)"
                                            } else {
                                                codec.description()
                                            };
                                            let sense = if is_disabled {
                                                egui::Sense::hover()
                                            } else {
                                                egui::Sense::click()
                                            };

                                            let resp = egui::Frame::new()
                                                .fill(fill)
                                                .stroke(stroke)
                                                .corner_radius(CornerRadius::same(14))
                                                .inner_margin(Margin::same(card_margin))
                                                .show(ui, |ui| {
                                                    ui.set_min_size(Vec2::new(
                                                        card_inner_w,
                                                        card_inner_h,
                                                    ));
                                                    ui.set_max_size(Vec2::new(
                                                        card_inner_w,
                                                        card_inner_h,
                                                    ));
                                                    ui.horizontal_centered(|ui| {
                                                        icons::draw_tilted_codec_badge(
                                                            ui,
                                                            codec.badge(),
                                                            28.0,
                                                            badge_fill,
                                                            badge_text,
                                                        );
                                                        ui.add_space(4.0);
                                                        let text_w = (card_inner_w - 46.0).max(80.0);
                                                        ui.vertical(|ui| {
                                                            ui.set_width(text_w);
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    RichText::new(
                                                                        codec.display_name(),
                                                                    )
                                                                    .strong()
                                                                    .color(title_color),
                                                                );
                                                                if selected {
                                                                    ui.with_layout(
                                                                        egui::Layout::right_to_left(
                                                                            egui::Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            icons::draw_checkmark(
                                                                                ui,
                                                                                ACCENT_GREEN,
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                            });
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(desc_text)
                                                                        .size(11.0)
                                                                        .color(desc_color),
                                                                )
                                                                .truncate(),
                                                            );
                                                        });
                                                    });
                                                })
                                                .response
                                                .interact(sense);

                                            if is_disabled {
                                                resp.on_hover_text("AAC is disabled in OpenA2DP — use Microsoft Stock Driver for AAC headphones");
                                                continue;
                                            }

                                            if resp.clicked() {
                                                self.draft_codec = *codec;
                                                self.draft_dirty = true;
                                                if !codec
                                                    .supported_frequencies()
                                                    .contains(&self.draft_freq)
                                                {
                                                    self.draft_freq =
                                                        codec.supported_frequencies()[0];
                                                }
                                                if !codec
                                                    .supported_channel_modes()
                                                    .contains(&self.draft_channel)
                                                {
                                                    self.draft_channel =
                                                        codec.supported_channel_modes()[0];
                                                }
                                                self.draft_bitrate = codec.max_bitrate_kbps();
                                            }
                                        }
                                    });
                                    ui.add_space(gap);
                                }

                                ui.add_space(6.0);
                                egui::Frame::new()
                                    .fill(BG_CARD)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(14))
                                    .inner_margin(Margin::same(16))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(format!(
                                                "{} settings",
                                                self.draft_codec.display_name()
                                            ))
                                            .size(15.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "Fine-tune how {} receives audio.",
                                                dev.name
                                            ))
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(12.0);

                                        // Reference-style 2-column full-width dropdowns with custom dark popup rows
                                        let inner_w = ui.available_width().max(320.0);
                                        let col_gap = 20.0;
                                        let col_w = ((inner_w - col_gap) * 0.5).floor();

                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = col_gap;
                                            ui.vertical(|ui| {
                                                ui.set_width(col_w);
                                                ui.label(
                                                    RichText::new("Channel mode")
                                                        .size(12.0)
                                                        .color(TEXT_MUTED),
                                                );
                                                ui.add_space(4.0);
                                                ui.spacing_mut().button_padding =
                                                    Vec2::new(10.0, 6.0);
                                                egui::ComboBox::from_id_salt("ch_mode")
                                                    .width(col_w)
                                                    .selected_text(self.draft_channel.label())
                                                    .show_ui(ui, |ui| {
                                                        ui.spacing_mut().item_spacing.y = 4.0;
                                                        for ch in
                                                            self.draft_codec
                                                                .supported_channel_modes()
                                                        {
                                                            if dropdown_option(
                                                                ui,
                                                                &mut self.draft_channel,
                                                                *ch,
                                                                ch.label(),
                                                            ) {
                                                                self.draft_dirty = true;
                                                            }
                                                        }
                                                    });
                                            });
                                            ui.vertical(|ui| {
                                                ui.set_width(col_w);
                                                ui.label(
                                                    RichText::new("Sampling frequency")
                                                        .size(12.0)
                                                        .color(TEXT_MUTED),
                                                );
                                                ui.add_space(4.0);
                                                ui.spacing_mut().button_padding =
                                                    Vec2::new(10.0, 6.0);
                                                egui::ComboBox::from_id_salt("sample_freq")
                                                    .width(col_w)
                                                    .selected_text(self.draft_freq.label())
                                                    .show_ui(ui, |ui| {
                                                        ui.spacing_mut().item_spacing.y = 4.0;
                                                        for f in
                                                            self.draft_codec.supported_frequencies()
                                                        {
                                                            if dropdown_option(
                                                                ui,
                                                                &mut self.draft_freq,
                                                                *f,
                                                                f.label(),
                                                            ) {
                                                                self.draft_dirty = true;
                                                            }
                                                        }
                                                    });
                                            });
                                        });

                                        ui.add_space(16.0);

                                        // Reference-style 2-column row: custom green bitrate slider + ABR pill switch
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = col_gap;
                                            ui.vertical(|ui| {
                                                ui.set_width(col_w);
                                                if bitrate_slider(
                                                    ui,
                                                    &mut self.draft_bitrate,
                                                    128,
                                                    self.draft_codec.max_bitrate_kbps(),
                                                    !self.draft_abr,
                                                ) {
                                                    self.draft_dirty = true;
                                                }
                                            });
                                            ui.vertical(|ui| {
                                                ui.set_width(col_w);
                                                ui.add_space(4.0);
                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        ui.label(
                                                            RichText::new("Adaptive bitrate")
                                                                .size(13.0)
                                                                .strong()
                                                                .color(Color32::WHITE),
                                                        );
                                                        ui.label(
                                                            RichText::new(
                                                                "Lets the driver manage bitrate stability",
                                                            )
                                                            .size(11.0)
                                                            .color(TEXT_MUTED),
                                                        );
                                                    });
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if toggle_switch(
                                                                ui,
                                                                &mut self.draft_abr,
                                                            )
                                                            .changed()
                                                            {
                                                                self.draft_dirty = true;
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        });
                                    });
                            }
                        }
                    });
            });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 680.0])
            .with_min_inner_size([840.0, 540.0])
            .with_title("OpenA2DP Dashboard")
            .with_icon(Arc::new(icons::app_window_icon())),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "OpenA2DP Dashboard",
        options,
        Box::new(|cc| Ok(Box::new(OpenA2dpApp::new(cc)))),
    )
}
