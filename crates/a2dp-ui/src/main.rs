#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod driver_mgr;
mod icons;
mod ipc_client;

use std::sync::{mpsc, Arc};
use std::thread;

use a2dp_ipc::{
    ApplySettingsRequest, ChannelMode, Codec, DeviceInfo, IpcRequest, IpcResponse,
    SamplingFrequency,
};
use driver_mgr::PnpA2dpDevice;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};

const BG_DARK: Color32 = Color32::from_rgb(16, 18, 22);
const BG_SIDEBAR: Color32 = Color32::from_rgb(13, 15, 19);
const BG_CARD: Color32 = Color32::from_rgb(24, 28, 34);
const BG_CARD_SELECTED: Color32 = Color32::from_rgb(27, 38, 26);
const ACCENT_GREEN: Color32 = Color32::from_rgb(140, 233, 86);
const TEXT_MUTED: Color32 = Color32::from_rgb(140, 150, 165);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(42, 48, 58);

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

fn status_dot(ui: &mut egui::Ui, color: Color32, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0 + 2.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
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

struct OpenA2dpApp {
    entries: Vec<SidebarEntry>,
    selected_idx: usize,
    service_online: bool,
    mock_mode: bool,
    toast: Option<String>,
    draft_codec: Codec,
    draft_freq: SamplingFrequency,
    draft_channel: ChannelMode,
    draft_bitrate: u32,
    draft_abr: bool,
    switch_busy: bool,
    switch_rx: Option<mpsc::Receiver<Result<String, String>>>,
    pnp_rx: Option<mpsc::Receiver<Result<Vec<PnpA2dpDevice>, String>>>,
    service_devices: Vec<DeviceInfo>,
    pnp_devices: Vec<PnpA2dpDevice>,
}

impl OpenA2dpApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        let mut app = Self {
            entries: Vec::new(),
            selected_idx: 0,
            service_online: false,
            mock_mode: false,
            toast: None,
            draft_codec: Codec::SBC,
            draft_freq: SamplingFrequency::Khz48,
            draft_channel: ChannelMode::Stereo,
            draft_bitrate: 328,
            draft_abr: false,
            switch_busy: false,
            switch_rx: None,
            pnp_rx: None,
            service_devices: Vec::new(),
            pnp_devices: Vec::new(),
        };
        app.refresh();
        app
    }

    fn rebuild_entries(&mut self) {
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

        // Append remaining paired Bluetooth A2DP devices (stock Microsoft driver, or newly switched)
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
        if let Some(key) = prev_key {
            if let Some(pos) = self.entries.iter().position(|e| e.key() == key) {
                self.selected_idx = pos;
            } else {
                self.selected_idx = 0;
            }
        } else {
            self.selected_idx = 0;
        }
        self.sync_draft_from_selected();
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
        }
    }

    fn refresh(&mut self) {
        // Kick off background PnP enumeration so UI never blocks
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(driver_mgr::list_pnp_a2dp_devices());
        });
        self.pnp_rx = Some(rx);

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
                self.rebuild_entries();
                self.toast =
                    Some("Service offline. Start a2dp-service and click Refresh.".into());
                return;
            }
        }

        match ipc_client::send_request(&IpcRequest::ListDevices) {
            Ok(IpcResponse::Devices { mut devices }) => {
                devices.sort_by(|a, b| {
                    b.connected
                        .cmp(&a.connected)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.service_devices = devices;
                self.rebuild_entries();
            }
            Ok(IpcResponse::Error { message }) | Err(message) => {
                self.toast = Some(message);
            }
            _ => {}
        }
    }

    fn trigger_driver_switch(&mut self, instance_id: String, to_opena2dp: bool) {
        if self.switch_busy {
            return;
        }
        self.switch_busy = true;
        self.toast = Some(if to_opena2dp {
            "Switching device to OpenA2DP driver (approve UAC prompt)...".into()
        } else {
            "Restoring Microsoft Stock A2DP driver (approve UAC prompt)...".into()
        });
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
        match ipc_client::send_request(&req) {
            Ok(IpcResponse::Applied { message, .. }) => {
                self.toast = Some(message);
                self.refresh();
            }
            Ok(IpcResponse::Error { message }) | Err(message) => {
                self.toast = Some(message);
            }
            _ => {}
        }
    }
}

impl eframe::App for OpenA2dpApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll async PnP device scan
        if let Some(rx) = &self.pnp_rx {
            if let Ok(res) = rx.try_recv() {
                self.pnp_rx = None;
                match res {
                    Ok(devs) => {
                        self.pnp_devices = devs;
                        self.rebuild_entries();
                    }
                    Err(e) => {
                        self.toast = Some(format!("PnP scan: {e}"));
                    }
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
            }
        }

        // Poll async driver switch task
        if let Some(rx) = &self.switch_rx {
            if let Ok(res) = rx.try_recv() {
                self.switch_rx = None;
                self.switch_busy = false;
                match res {
                    Ok(msg) => {
                        self.toast = Some(format!("Driver switched: {msg}"));
                        self.refresh();
                    }
                    Err(e) => {
                        self.toast = Some(format!("Driver switch failed: {e}"));
                    }
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_DARK;
        visuals.window_fill = BG_DARK;
        ctx.set_visuals(visuals);

        // Bottom live status bar
        egui::TopBottomPanel::bottom("live_status")
            .exact_height(44.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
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
                    if let Some(msg) = &self.toast {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.colored_label(ACCENT_GREEN, msg);
                        });
                    }
                });
            });

        // Left sidebar: unified list of OpenA2DP & Windows Stock Bluetooth A2DP headphones
        egui::SidePanel::left("devices_panel")
            .exact_width(268.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    icons::draw_brand_logo(ui, 32.0, ACCENT_GREEN);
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
                ui.add_space(16.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new("MY DEVICES").size(11.0).color(TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Refresh").clicked() {
                            self.refresh();
                        }
                    });
                });
                ui.add_space(8.0);

                let mut clicked_idx = None;
                for (i, entry) in self.entries.iter().enumerate() {
                    let is_selected = i == self.selected_idx;
                    let fill = if is_selected {
                        BG_CARD
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if is_selected {
                        Stroke::new(1.0_f32, ACCENT_GREEN)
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

                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                icons::draw_device_icon(ui, entry.name(), connected, ACCENT_GREEN);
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
                        })
                        .response
                        .interact(egui::Sense::click());
                    if resp.clicked() {
                        clicked_idx = Some(i);
                    }
                    ui.add_space(6.0);
                }
                if let Some(i) = clicked_idx {
                    self.selected_idx = i;
                    self.sync_draft_from_selected();
                }
            });

        // Main content area (scrollable)
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_DARK)
                    .inner_margin(Margin::same(28)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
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

                    match selected_entry {
                        SidebarEntry::StockWindows { pnp } => {
                            // Stock Microsoft A2DP device view — one-click switch to OpenA2DP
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
                                    .size(28.0)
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

                            ui.add_space(24.0);
                            egui::Frame::new()
                                .fill(BG_CARD)
                                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(12))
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
                                            "This device currently uses Microsoft's built-in A2DP driver (SBC / AAC). Keep it here for standard AAC/SBC earbuds, or switch it to OpenA2DP to unlock aptX / aptX HD / LDAC and Multipoint control.",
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
                                    ui.add_space(16.0);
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
                                    .min_size(Vec2::new(220.0, 38.0));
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
                                            .size(28.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    ui.label(
                                        RichText::new(&dev.address).size(12.0).color(TEXT_MUTED),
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
                                        .min_size(Vec2::new(140.0, 36.0));
                                        if ui.add(apply_btn).clicked() {
                                            self.apply_changes();
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new("Run diagnostics")
                                                    .min_size(Vec2::new(125.0, 36.0)),
                                            )
                                            .clicked()
                                        {
                                            if let Ok(IpcResponse::Diagnostics { summary }) =
                                                ipc_client::send_request(
                                                    &IpcRequest::RunDiagnostics {
                                                        address: dev.address.clone(),
                                                    },
                                                )
                                            {
                                                self.toast = Some(summary);
                                            }
                                        }
                                    },
                                );
                            });

                            // Per-device Driver Control bar
                            if let Some(pnp_info) = pnp {
                                ui.add_space(16.0);
                                egui::Frame::new()
                                    .fill(BG_CARD)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(10))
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
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let restore_btn = egui::Button::new(
                                                        if self.switch_busy {
                                                            "Switching..."
                                                        } else {
                                                            "Restore Microsoft Driver"
                                                        },
                                                    )
                                                    .min_size(Vec2::new(175.0, 28.0));
                                                    if ui
                                                        .add_enabled(!self.switch_busy, restore_btn)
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

                            ui.add_space(20.0);
                            ui.label(
                                RichText::new("Codec")
                                    .size(16.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.label(
                                RichText::new("Select the codec used for audio streaming.")
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(10.0);

                            let avail_w = ui.available_width().max(260.0);
                            let cols = if avail_w >= 760.0 {
                                3
                            } else if avail_w >= 480.0 {
                                2
                            } else {
                                1
                            };
                            let gap = 12.0;
                            let card_w =
                                ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();

                            for row in dev.supports.chunks(cols) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for codec in row {
                                        let selected = *codec == self.draft_codec;
                                        let fill = if selected { BG_CARD_SELECTED } else { BG_CARD };
                                        let stroke = if selected {
                                            Stroke::new(1.5_f32, ACCENT_GREEN)
                                        } else {
                                            Stroke::new(1.0_f32, BORDER_SUBTLE)
                                        };
                                        let resp = egui::Frame::new()
                                            .fill(fill)
                                            .stroke(stroke)
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::same(12))
                                            .show(ui, |ui| {
                                                ui.set_width((card_w - 24.0).max(160.0));
                                                ui.set_min_height(52.0);
                                                ui.horizontal(|ui| {
                                                    egui::Frame::new()
                                                        .fill(if selected {
                                                            ACCENT_GREEN
                                                        } else {
                                                            BORDER_SUBTLE
                                                        })
                                                        .corner_radius(CornerRadius::same(6))
                                                        .inner_margin(Margin::symmetric(8, 6))
                                                        .show(ui, |ui| {
                                                            ui.label(
                                                                RichText::new(codec.badge())
                                                                    .strong()
                                                                    .color(if selected {
                                                                        Color32::BLACK
                                                                    } else {
                                                                        Color32::WHITE
                                                                    }),
                                                            );
                                                        });
                                                    ui.vertical(|ui| {
                                                        ui.label(
                                                            RichText::new(codec.display_name())
                                                                .strong()
                                                                .color(Color32::WHITE),
                                                        );
                                                        ui.label(
                                                            RichText::new(codec.description())
                                                                .size(11.0)
                                                                .color(TEXT_MUTED),
                                                        );
                                                    });
                                                });
                                            })
                                            .response
                                            .interact(egui::Sense::click());

                                        if resp.clicked() {
                                            self.draft_codec = *codec;
                                            if !codec
                                                .supported_frequencies()
                                                .contains(&self.draft_freq)
                                            {
                                                self.draft_freq = codec.supported_frequencies()[0];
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

                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(format!(
                                    "{} settings",
                                    self.draft_codec.display_name()
                                ))
                                .size(16.0)
                                .strong()
                                .color(Color32::WHITE),
                            );
                            ui.add_space(10.0);

                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Channel mode")
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                    egui::ComboBox::from_id_salt("ch_mode")
                                        .selected_text(self.draft_channel.label())
                                        .show_ui(ui, |ui| {
                                            for ch in self.draft_codec.supported_channel_modes() {
                                                ui.selectable_value(
                                                    &mut self.draft_channel,
                                                    *ch,
                                                    ch.label(),
                                                );
                                            }
                                        });
                                });
                                ui.add_space(32.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Sampling frequency")
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                    egui::ComboBox::from_id_salt("sample_freq")
                                        .selected_text(self.draft_freq.label())
                                        .show_ui(ui, |ui| {
                                            for f in self.draft_codec.supported_frequencies() {
                                                ui.selectable_value(
                                                    &mut self.draft_freq,
                                                    *f,
                                                    f.label(),
                                                );
                                            }
                                        });
                                });
                            });

                            ui.add_space(16.0);
                            ui.checkbox(&mut self.draft_abr, "Adaptive Bitrate (ABR)");
                            ui.add_enabled(
                                !self.draft_abr,
                                egui::Slider::new(
                                    &mut self.draft_bitrate,
                                    128..=self.draft_codec.max_bitrate_kbps(),
                                )
                                .text("Target bitrate (kbps)"),
                            );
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
        ..Default::default()
    };
    eframe::run_native(
        "OpenA2DP Dashboard",
        options,
        Box::new(|cc| Ok(Box::new(OpenA2dpApp::new(cc)))),
    )
}
