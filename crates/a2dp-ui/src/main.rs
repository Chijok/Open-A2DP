#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons;
mod ipc_client;

use std::sync::Arc;

use a2dp_ipc::{
    ApplySettingsRequest, ChannelMode, Codec, DeviceInfo, IpcRequest, IpcResponse,
    SamplingFrequency,
};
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

struct OpenA2dpApp {
    devices: Vec<DeviceInfo>,
    selected_idx: usize,
    service_online: bool,
    mock_mode: bool,
    toast: Option<String>,
    draft_codec: Codec,
    draft_freq: SamplingFrequency,
    draft_channel: ChannelMode,
    draft_bitrate: u32,
    draft_abr: bool,
}

impl OpenA2dpApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        let mut app = Self {
            devices: Vec::new(),
            selected_idx: 0,
            service_online: false,
            mock_mode: false,
            toast: None,
            draft_codec: Codec::SBC,
            draft_freq: SamplingFrequency::Khz48,
            draft_channel: ChannelMode::Stereo,
            draft_bitrate: 328,
            draft_abr: false,
        };
        app.refresh();
        app
    }

    fn sync_draft_from_selected(&mut self) {
        if let Some(d) = self.devices.get(self.selected_idx) {
            self.draft_codec = d.codec;
            self.draft_freq = d.sampling_frequency;
            self.draft_channel = d.channel_mode;
            self.draft_bitrate = d.bitrate_kbps;
            self.draft_abr = d.adaptive_bitrate;
        }
    }

    fn refresh(&mut self) {
        let prev_addr = self.devices.get(self.selected_idx).map(|d| d.address.clone());

        match ipc_client::send_request(&IpcRequest::GetStatus) {
            Ok(IpcResponse::ServiceStatus {
                running, mock_mode, ..
            }) => {
                self.service_online = running;
                self.mock_mode = mock_mode;
            }
            _ => {
                self.service_online = false;
                self.toast =
                    Some("Service offline. Start a2dp-service and click Refresh.".into());
                return;
            }
        }

        match ipc_client::send_request(&IpcRequest::ListDevices) {
            Ok(IpcResponse::Devices { mut devices }) => {
                // Guarantee active/connected devices stay at the very top of the list
                devices.sort_by(|a, b| {
                    b.connected
                        .cmp(&a.connected)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.devices = devices;

                // Keep previous selection if still present, otherwise select top active device
                if let Some(addr) = prev_addr {
                    if let Some(pos) = self
                        .devices
                        .iter()
                        .position(|d| d.address.eq_ignore_ascii_case(&addr))
                    {
                        self.selected_idx = pos;
                    } else {
                        self.selected_idx = 0;
                    }
                } else {
                    self.selected_idx = 0;
                }
                self.sync_draft_from_selected();
            }
            Ok(IpcResponse::Error { message }) | Err(message) => {
                self.toast = Some(message);
            }
            _ => {}
        }
    }

    fn apply_changes(&mut self) {
        let Some(dev) = self.devices.get(self.selected_idx) else {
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
                    if let Some(d) = self.devices.get(self.selected_idx) {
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
                    }
                    if let Some(msg) = &self.toast {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.colored_label(ACCENT_GREEN, msg);
                        });
                    }
                });
            });

        // Left sidebar: device list (active/connected pinned at top)
        egui::SidePanel::left("devices_panel")
            .exact_width(256.0)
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
                for (i, dev) in self.devices.iter().enumerate() {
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
                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                icons::draw_device_icon(ui, &dev.name, dev.connected, ACCENT_GREEN);
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&dev.name).strong().color(Color32::WHITE),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let dot = if dev.connected {
                                                    ACCENT_GREEN
                                                } else {
                                                    TEXT_MUTED
                                                };
                                                status_dot(ui, dot, 3.5);
                                            },
                                        );
                                    });
                                    let subtitle = if dev.connected {
                                        format!("Connected • {}", dev.codec.display_name())
                                    } else {
                                        format!("Disconnected • {}", dev.codec.display_name())
                                    };
                                    ui.label(
                                        RichText::new(subtitle)
                                            .size(11.0)
                                            .color(if dev.connected { ACCENT_GREEN } else { TEXT_MUTED }),
                                    );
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
                    let Some(dev) = self.devices.get(self.selected_idx).cloned() else {
                        ui.heading("No A2DP devices detected");
                        ui.label(
                            RichText::new("Start a2dp-service and click Refresh.")
                                .color(TEXT_MUTED),
                        );
                        return;
                    };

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
                                    "CONNECTED"
                                } else {
                                    "DISCONNECTED"
                                };
                                ui.colored_label(color, RichText::new(status).size(11.0).strong());
                            });
                            ui.label(
                                RichText::new(&dev.name)
                                    .size(28.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.label(RichText::new(&dev.address).size(12.0).color(TEXT_MUTED));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                                    ipc_client::send_request(&IpcRequest::RunDiagnostics {
                                        address: dev.address.clone(),
                                    })
                                {
                                    self.toast = Some(summary);
                                }
                            }
                        });
                    });

                    ui.add_space(24.0);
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
                    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();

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
                                    if !codec.supported_frequencies().contains(&self.draft_freq) {
                                        self.draft_freq = codec.supported_frequencies()[0];
                                    }
                                    if !codec
                                        .supported_channel_modes()
                                        .contains(&self.draft_channel)
                                    {
                                        self.draft_channel = codec.supported_channel_modes()[0];
                                    }
                                    self.draft_bitrate = codec.max_bitrate_kbps();
                                }
                            }
                        });
                        ui.add_space(gap);
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(format!("{} settings", self.draft_codec.display_name()))
                            .size(16.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Channel mode").size(12.0).color(TEXT_MUTED));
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
                                        ui.selectable_value(&mut self.draft_freq, *f, f.label());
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
