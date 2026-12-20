//! Multi-device bridge + zero-freeze Bluetooth state polling + auto-hide endpoint + AVRCP volume + seamless Multipoint AVDTP recovery.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use a2dp_codecs::{create_encoder, has_native_encoder, linked_native_backends, AudioEncoder, EncoderConfig};
use a2dp_core::rtp::RtpPacketizer;
use a2dp_ipc::{ApplySettingsRequest, ChannelMode, Codec, DeviceInfo, SamplingFrequency};
use tracing::{info, warn};

use crate::audio_stream::AudioStreamer;
use crate::avdtp_session::AvdtpSession;
use crate::avrcp_volume::{send_media_pause, AvrcpVolumeSync};
use crate::bt_state::is_bt_device_connected;
use crate::config::ServiceConfig;
use crate::endpoint_name::{activate_endpoint_for_device, hide_endpoint};
use crate::ioctl::{enumerate_driver_paths, KernelDriverHandle};

fn has_real_encoder(codec: Codec) -> bool {
    has_native_encoder(codec)
}

fn pick_best_codec(supports: &[Codec]) -> Codec {
    const PRIORITY: [Codec; 5] = [
        Codec::LDAC,
        Codec::AptXhd,
        Codec::AptX,
        Codec::SBC,
        Codec::AAC,
    ];
    for c in PRIORITY {
        if supports.contains(&c) {
            return c;
        }
    }
    *supports.first().unwrap_or(&Codec::SBC)
}

fn open_driver_for_address(target_addr: u64) -> Option<KernelDriverHandle> {
    for wide_path in enumerate_driver_paths() {
        if let Ok(drv) = KernelDriverHandle::open_path(&wide_path) {
            if let Ok(info) = drv.get_device_info() {
                if info.bt_address == target_addr {
                    return Some(drv);
                }
            }
        }
    }
    None
}

pub struct DriverBridge {
    mock_mode: bool,
    driver_connected: bool,
    devices: Vec<DeviceInfo>,
    sessions: HashMap<String, AvdtpSession>,
    streamer: Option<AudioStreamer>,
    avrcp_sync: Option<AvrcpVolumeSync>,
    active_bt_address: Option<u64>,
    active_driver: Option<Arc<KernelDriverHandle>>,
    avrcp_hw_vol: Option<Arc<AtomicBool>>,
    avrcp_retry_ticks: u32,
    disconnect_cooldown: Option<(u64, Instant)>,
    last_reconfigure_at: Option<Instant>,
    active_endpoint_name: Option<String>,
    endpoint_visible: Option<bool>,
    idle_poll_ticks: u32,
    active_encoder: Option<Box<dyn AudioEncoder>>,
    rtp: RtpPacketizer,
    config: ServiceConfig,
}

impl DriverBridge {
    pub fn new(mock_mode: bool) -> Self {
        let config = ServiceConfig::load();
        if mock_mode {
            let devices = vec![
                DeviceInfo {
                    id: "000080c3ba968f37".into(),
                    name: "ACCENTUM Plus".into(),
                    address: "000080c3ba968f37".into(),
                    connected: true,
                    driver_active: true,
                    codec: Codec::AptXhd,
                    channel_mode: ChannelMode::Stereo,
                    sampling_frequency: SamplingFrequency::Khz48,
                    bitrate_kbps: 576,
                    latency_ms: 42,
                    connection_quality: 94,
                    sco_active: false,
                    adaptive_bitrate: false,
                    supports: vec![Codec::SBC, Codec::AAC, Codec::AptX, Codec::AptXhd],
                },
                DeviceInfo {
                    id: "00009c4952fc06e2".into(),
                    name: "Redmi Buds 5".into(),
                    address: "00009c4952fc06e2".into(),
                    connected: false,
                    driver_active: true,
                    codec: Codec::AAC,
                    channel_mode: ChannelMode::Stereo,
                    sampling_frequency: SamplingFrequency::Khz48,
                    bitrate_kbps: 256,
                    latency_ms: 0,
                    connection_quality: 0,
                    sco_active: false,
                    adaptive_bitrate: false,
                    supports: vec![Codec::SBC, Codec::AAC],
                },
            ];
            let active_encoder = create_encoder(EncoderConfig {
                codec: Codec::AptXhd,
                sample_rate: SamplingFrequency::Khz48,
                channel_mode: ChannelMode::Stereo,
                bitrate_kbps: 576,
            })
            .ok();

            return Self {
                mock_mode: true,
                driver_connected: true,
                devices,
                sessions: HashMap::new(),
                streamer: None,
                avrcp_sync: None,
                active_bt_address: None,
                active_driver: None,
                avrcp_hw_vol: None,
                avrcp_retry_ticks: 0,
                disconnect_cooldown: None,
                last_reconfigure_at: None,
                active_endpoint_name: None,
                endpoint_visible: None,
                idle_poll_ticks: 0,
                active_encoder,
                rtp: RtpPacketizer::new(0xA2D0_0001, 96),
                config,
            };
        }

        let mut bridge = Self {
            mock_mode: false,
            driver_connected: false,
            devices: Vec::new(),
            sessions: HashMap::new(),
            streamer: None,
            avrcp_sync: None,
            active_bt_address: None,
            active_driver: None,
            avrcp_hw_vol: None,
            avrcp_retry_ticks: 0,
            disconnect_cooldown: None,
            last_reconfigure_at: None,
            active_endpoint_name: None,
            endpoint_visible: None,
            idle_poll_ticks: 0,
            active_encoder: None,
            rtp: RtpPacketizer::new(0xA2D0_0001, 96),
            config,
        };
        bridge.refresh_kernel_devices();
        bridge.auto_start_preferred();
        bridge
    }

    fn ensure_endpoint_visible(&mut self, device_name: &str) {
        if self.endpoint_visible != Some(true)
            || self.active_endpoint_name.as_deref() != Some(device_name)
        {
            activate_endpoint_for_device(device_name);
            self.endpoint_visible = Some(true);
            self.active_endpoint_name = Some(device_name.to_string());
        }
    }

    fn ensure_endpoint_hidden(&mut self) {
        if self.endpoint_visible != Some(false) {
            hide_endpoint();
            self.endpoint_visible = Some(false);
            self.active_endpoint_name = None;
        }
    }

    fn stop_active_streaming(&mut self) {
        self.avrcp_sync = None;
        self.streamer = None;
        self.active_bt_address = None;
        self.active_driver = None;
        self.avrcp_hw_vol = None;
        self.avrcp_retry_ticks = 0;
    }

    fn sort_devices_active_first(&mut self) {
        let last_active = self.config.last_active_address.clone();
        self.devices.sort_by(|a, b| {
            let a_last = last_active
                .as_deref()
                .map(|l| a.address.eq_ignore_ascii_case(l))
                .unwrap_or(false);
            let b_last = last_active
                .as_deref()
                .map(|l| b.address.eq_ignore_ascii_case(l))
                .unwrap_or(false);
            b.connected
                .cmp(&a.connected)
                .then_with(|| b_last.cmp(&a_last))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }

    pub fn refresh_kernel_devices(&mut self) {
        if self.mock_mode {
            return;
        }
        self.stop_active_streaming();
        self.sessions.clear();
        self.devices.clear();

        let paths = enumerate_driver_paths();
        if paths.is_empty() {
            self.driver_connected = false;
            return;
        }
        self.driver_connected = true;

        for wide_path in paths {
            let driver = match KernelDriverHandle::open_path(&wide_path) {
                Ok(h) => h,
                Err(_) => continue,
            };
            let dev_info = match driver.get_device_info() {
                Ok(info) => info,
                Err(_) => continue,
            };

            let addr_hex = format!("{:016x}", dev_info.bt_address);
            let saved = self.config.get_profile(&addr_hex).cloned();

            // ZERO-FREEZE CHECK: only open L2CAP if Windows reports the Bluetooth ACL link is ACTUALLY connected!
            let bt_online = is_bt_device_connected(dev_info.bt_address);

            let (connected, supports) = if bt_online {
                info!(
                    "Bluetooth device '{}' (0x{:012X}) is ONLINE — connecting AVDTP...",
                    dev_info.name, dev_info.bt_address
                );
                match AvdtpSession::connect(driver, dev_info.bt_address) {
                    Ok(sess) => {
                        let caps = sess.supported_codecs();
                        self.sessions.insert(addr_hex.clone(), sess);
                        (true, caps)
                    }
                    Err(e) => {
                        warn!("AVDTP connect for '{}' failed: {e}", dev_info.name);
                        let cached_caps = saved
                            .as_ref()
                            .filter(|p| !p.supports.is_empty())
                            .map(|p| p.supports.clone())
                            .unwrap_or_else(|| vec![Codec::SBC]);
                        (false, cached_caps)
                    }
                }
            } else {
                // Offline: do NOT call OPEN_L2CAP (avoids 5s Bluetooth radio paging & Control Center freeze!)
                let cached_caps = saved
                    .as_ref()
                    .filter(|p| !p.supports.is_empty())
                    .map(|p| p.supports.clone())
                    .unwrap_or_else(|| vec![Codec::SBC]);
                (false, cached_caps)
            };

            let has_any_real = supports.iter().any(|c| has_real_encoder(*c));
            let chosen_codec = saved
                .as_ref()
                .map(|p| p.codec)
                .filter(|c| supports.contains(c) && (!has_any_real || has_real_encoder(*c)))
                .unwrap_or_else(|| pick_best_codec(&supports));

            let (channel_mode, sampling_frequency, bitrate_kbps, adaptive_bitrate) = match saved {
                Some(ref p) if p.codec == chosen_codec => (
                    p.channel_mode,
                    p.sampling_frequency,
                    p.bitrate_kbps,
                    p.adaptive_bitrate,
                ),
                _ => (
                    ChannelMode::Stereo,
                    SamplingFrequency::Khz48,
                    chosen_codec.max_bitrate_kbps(),
                    false,
                ),
            };

            if connected {
                self.config.record_discovered(
                    &addr_hex,
                    &dev_info.name,
                    &supports,
                    chosen_codec,
                    channel_mode,
                    sampling_frequency,
                    bitrate_kbps,
                    adaptive_bitrate,
                );
            }

            self.devices.push(DeviceInfo {
                id: addr_hex.clone(),
                name: dev_info.name,
                address: addr_hex,
                connected,
                driver_active: true,
                codec: chosen_codec,
                channel_mode,
                sampling_frequency,
                bitrate_kbps,
                latency_ms: 0,
                connection_quality: if connected { 95 } else { 0 },
                sco_active: false,
                adaptive_bitrate,
                supports,
            });
        }
        self.sort_devices_active_first();
    }

    pub fn auto_start_preferred(&mut self) {
        if self.mock_mode {
            return;
        }
        let target = self
            .config
            .last_active_address
            .as_deref()
            .and_then(|last| {
                self.devices
                    .iter()
                    .find(|d| d.connected && d.address.eq_ignore_ascii_case(last))
            })
            .or_else(|| self.devices.iter().find(|d| d.connected))
            .cloned();

        let Some(dev) = target else {
            self.ensure_endpoint_hidden();
            return;
        };

        let req = ApplySettingsRequest {
            address: dev.address.clone(),
            codec: dev.codec,
            channel_mode: dev.channel_mode,
            sampling_frequency: dev.sampling_frequency,
            bitrate_kbps: dev.bitrate_kbps,
            adaptive_bitrate: dev.adaptive_bitrate,
        };

        info!(
            "Auto-starting '{}' with {} @ {}...",
            dev.name,
            dev.codec.display_name(),
            dev.sampling_frequency.label()
        );
        match self.apply_settings_internal(req, false) {
            Ok((msg, _)) => info!("Auto-start OK: {msg}"),
            Err(e) => warn!("Auto-start failed for '{}': {e}", dev.name),
        }
    }

    fn seamless_reconfigure_avdtp(&mut self, active_addr: u64) -> bool {
        let addr_hex = format!("{:016x}", active_addr);
        let Some(dev) = self
            .devices
            .iter()
            .find(|d| d.address.eq_ignore_ascii_case(&addr_hex))
            .cloned()
        else {
            return false;
        };

        info!(
            "Seamless AVDTP recovery for '{}' (0x{:012X}) — keeping Windows audio output active...",
            dev.name, active_addr
        );
        // Tear down old streamer & AVDTP session (closes L2CAP channels) without hiding endpoint or pausing playback
        self.stop_active_streaming();
        self.sessions.remove(&addr_hex);
        std::thread::sleep(Duration::from_millis(200));

        let Some(drv) = open_driver_for_address(active_addr) else {
            warn!("Seamless recovery: driver handle for '{}' not found", dev.name);
            return false;
        };
        match AvdtpSession::connect(drv, active_addr) {
            Ok(sess) => {
                self.sessions.insert(addr_hex.clone(), sess);
            }
            Err(e) => {
                warn!("Seamless AVDTP reconnect for '{}' failed: {e}", dev.name);
                return false;
            }
        }

        let req = ApplySettingsRequest {
            address: dev.address.clone(),
            codec: dev.codec,
            channel_mode: dev.channel_mode,
            sampling_frequency: dev.sampling_frequency,
            bitrate_kbps: dev.bitrate_kbps,
            adaptive_bitrate: dev.adaptive_bitrate,
        };
        match self.apply_settings_internal(req, false) {
            Ok((msg, _)) => {
                info!("Seamless AVDTP recovery OK: {msg}");
                true
            }
            Err(e) => {
                warn!("Seamless AVDTP reconfigure failed: {e}");
                false
            }
        }
    }

    /// Lightweight zero-freeze background monitor (runs every 1.5 s):
    /// - If streaming: verifies ACL link via BluetoothGetDeviceInfo (<0.1 ms, zero RF traffic).
    ///   If Multipoint invalidated the AVDTP stream while BT is still connected, seamlessly re-establishes AVDTP!
    ///   If headphones powered off, immediately tears down L2CAP, auto-pauses active playback & hides Windows output!
    /// - If idle: checks if any known Bluetooth device became online via BluetoothGetDeviceInfo;
    ///   only touches OpenA2dp.sys when a device actually connects!
    pub fn poll_auto_reconnect(&mut self) {
        if self.mock_mode {
            return;
        }

        // Case 1: Currently streaming — check instant BT ACL link + streamer/AVRCP liveness
        if let Some(active_addr) = self.active_bt_address {
            let bt_still_connected = is_bt_device_connected(active_addr);
            let stream_alive = self.streamer.as_ref().map(|s| s.is_alive()).unwrap_or(false);
            let wants_reconf = self
                .streamer
                .as_ref()
                .map(|s| s.needs_reconfigure())
                .unwrap_or(false);
            let avrcp_alive = self.avrcp_sync.as_ref().map(|a| a.is_alive()).unwrap_or(true);

            if bt_still_connected && stream_alive && avrcp_alive {
                if self.avrcp_sync.is_none() && self.avrcp_retry_ticks < 40 {
                    self.avrcp_retry_ticks = self.avrcp_retry_ticks.wrapping_add(1);
                    if self.avrcp_retry_ticks % 2 == 0 {
                        if let Some(drv) = self.active_driver.as_ref().map(Arc::clone) {
                            if let Some(sync) = AvrcpVolumeSync::start(drv, active_addr) {
                                if let Some(ref flag) = self.avrcp_hw_vol {
                                    flag.store(true, Ordering::Relaxed);
                                }
                                self.avrcp_sync = Some(sync);
                                info!("AVRCP Absolute Volume attached on background retry!");
                            }
                        }
                    }
                }
                return;
            }

            // Multipoint seamless AVDTP recovery (headset is still connected, only AVDTP stream was invalidated/closed)
            if bt_still_connected && !stream_alive && wants_reconf {
                let can_retry = self
                    .last_reconfigure_at
                    .map(|t| t.elapsed() >= Duration::from_secs(5))
                    .unwrap_or(true);
                if !can_retry {
                    return;
                }
                self.last_reconfigure_at = Some(Instant::now());
                if self.seamless_reconfigure_avdtp(active_addr) {
                    return;
                }
            }

            let was_playing = self.streamer.as_ref().map(|s| s.is_actively_playing()).unwrap_or(false);
            info!(
                "Headphones (0x{:012X}) disconnected (bt={}, stream={}, avrcp={}, playing={}) — releasing L2CAP & hiding audio output",
                active_addr, bt_still_connected, stream_alive, avrcp_alive, was_playing
            );
            if was_playing && !bt_still_connected {
                send_media_pause();
                info!("Auto-paused active Windows media playback on headphone disconnect");
            }
            // Release all L2CAP channels immediately so Windows Bluetooth UI updates cleanly
            self.stop_active_streaming();
            self.sessions.clear();
            for d in &mut self.devices {
                d.connected = false;
                d.connection_quality = 0;
            }
            self.disconnect_cooldown = Some((active_addr, Instant::now()));
            self.ensure_endpoint_hidden();
            return;
        }

        // Case 2: Idle — check if any device is online WITHOUT calling OPEN_L2CAP
        if self.devices.is_empty() {
            self.refresh_kernel_devices();
            if self.devices.iter().any(|d| d.connected) {
                self.auto_start_preferred();
            } else {
                self.ensure_endpoint_hidden();
            }
            return;
        }

        self.idle_poll_ticks = self.idle_poll_ticks.wrapping_add(1);
        let new_iface_detected = if self.idle_poll_ticks % 10 == 0 {
            enumerate_driver_paths().len() != self.devices.len()
        } else {
            false
        };

        // Clear disconnect cooldown as soon as Windows clears the stale BT ACL state (or after 8s)
        if let Some((cd_addr, cd_time)) = self.disconnect_cooldown {
            if !is_bt_device_connected(cd_addr) || cd_time.elapsed().as_secs() >= 8 {
                self.disconnect_cooldown = None;
            }
        }

        let cooldown_addr = self.disconnect_cooldown.map(|(a, _)| a);
        let any_online = self.devices.iter().any(|d| {
            u64::from_str_radix(&d.address, 16)
                .map(|addr| cooldown_addr != Some(addr) && is_bt_device_connected(addr))
                .unwrap_or(false)
        });

        if any_online || new_iface_detected {
            self.refresh_kernel_devices();
            if self.devices.iter().any(|d| d.connected) {
                self.auto_start_preferred();
            } else {
                self.ensure_endpoint_hidden();
            }
        } else {
            self.ensure_endpoint_hidden();
        }
    }

    pub fn is_mock(&self) -> bool {
        self.mock_mode
    }

    pub fn is_driver_connected(&self) -> bool {
        self.driver_connected
    }

    pub fn list_devices(&mut self) -> Vec<DeviceInfo> {
        if !self.mock_mode && self.devices.is_empty() {
            self.refresh_kernel_devices();
            self.auto_start_preferred();
        }
        self.devices.clone()
    }

    pub fn apply_settings(&mut self, req: ApplySettingsRequest) -> Result<(String, bool), String> {
        self.apply_settings_internal(req, true)
    }

    fn apply_settings_internal(
        &mut self,
        req: ApplySettingsRequest,
        persist: bool,
    ) -> Result<(String, bool), String> {
        let dev_idx = self
            .devices
            .iter()
            .position(|d| d.address.eq_ignore_ascii_case(&req.address))
            .ok_or_else(|| format!("Device {} not found", req.address))?;

        if !self.devices[dev_idx].supports.contains(&req.codec) {
            return Err(format!(
                "Codec {} is not supported by {}",
                req.codec.display_name(),
                self.devices[dev_idx].name
            ));
        }

        self.stop_active_streaming();

        let effective_bitrate = if req.adaptive_bitrate {
            req.codec.max_bitrate_kbps()
        } else {
            req.bitrate_kbps.min(req.codec.max_bitrate_kbps())
        };

        let encoder = create_encoder(EncoderConfig {
            codec: req.codec,
            sample_rate: req.sampling_frequency,
            channel_mode: req.channel_mode,
            bitrate_kbps: effective_bitrate,
        })?;
        let backend = encoder.backend_name();
        self.active_encoder = Some(encoder);

        let dev_name = self.devices[dev_idx].name.clone();
        let dev_supports = self.devices[dev_idx].supports.clone();
        let key = req.address.to_lowercase();
        let mut stream_status = String::new();
        let mut started_ok = false;

        let avdtp_note = if let Some(sess) = self.sessions.get_mut(&key) {
            let note = sess.configure_and_start(
                req.codec,
                req.sampling_frequency,
                req.channel_mode,
                effective_bitrate,
            )?;
            if let Some((drv, media_h, sig_h, acp_seid)) = sess.media_transport() {
                let avrcp_hw_vol = Arc::new(AtomicBool::new(false));
                let drv_avrcp = Arc::clone(&drv);
                self.avrcp_hw_vol = Some(Arc::clone(&avrcp_hw_vol));
                self.active_driver = Some(Arc::clone(&drv));
                self.avrcp_retry_ticks = 0;
                if let Ok(bt_addr) = u64::from_str_radix(&req.address, 16) {
                    self.active_bt_address = Some(bt_addr);
                    self.avrcp_sync = AvrcpVolumeSync::start(drv_avrcp, bt_addr);
                    if self.avrcp_sync.is_some() {
                        avrcp_hw_vol.store(true, Ordering::Relaxed);
                    }
                }
                match AudioStreamer::start(
                    drv,
                    media_h,
                    sig_h,
                    acp_seid,
                    req.codec,
                    req.sampling_frequency,
                    req.channel_mode,
                    effective_bitrate,
                    avrcp_hw_vol,
                ) {
                    Ok(s) => {
                        self.streamer = Some(s);
                        started_ok = true;
                        stream_status = format!(" | LIVE AUDIO ON ({dev_name})");
                    }
                    Err(e) => {
                        warn!("AudioStreamer did not start: {e}");
                        stream_status = format!(" | Audio note: {e}");
                    }
                }
            }
            Some(note)
        } else {
            None
        };

        if started_ok {
            self.ensure_endpoint_visible(&dev_name);
        }

        let dev = &mut self.devices[dev_idx];
        dev.codec = req.codec;
        dev.channel_mode = req.channel_mode;
        dev.sampling_frequency = req.sampling_frequency;
        dev.adaptive_bitrate = req.adaptive_bitrate;
        dev.bitrate_kbps = effective_bitrate;

        if persist {
            self.config
                .save_profile(&req, &dev_name, &dev_supports, effective_bitrate);
        }
        let dev_connected = dev.connected;
        let dev_codec = dev.codec;
        let dev_freq = dev.sampling_frequency;
        let dev_bitrate = dev.bitrate_kbps;
        self.sort_devices_active_first();

        if let Some(note) = avdtp_note {
            Ok((format!("{note} [{backend}]{stream_status}"), true))
        } else if dev_connected {
            Ok((
                format!(
                    "Active: {} @ {} ({} kbps) [{}]",
                    dev_codec.display_name(),
                    dev_freq.label(),
                    dev_bitrate,
                    backend
                ),
                true,
            ))
        } else {
            Ok((
                format!("Saved next-connection profile for {dev_name} [{backend}]"),
                false,
            ))
        }
    }

    pub fn run_diagnostics(&mut self, address: &str) -> String {
        let Some(dev) = self
            .devices
            .iter()
            .find(|d| d.address.eq_ignore_ascii_case(address))
            .cloned()
        else {
            return format!("Device {address} not found");
        };

        let pcm = vec![4096i16; 960];
        let mut payload = Vec::new();
        let bench = if let Some(enc) = self.active_encoder.as_mut() {
            let t0 = Instant::now();
            match enc.encode_pcm_i16(&pcm, &mut payload) {
                Ok(bytes) => {
                    let rtp_pkt = self.rtp.build_packet(480, &payload);
                    let key = dev.address.to_lowercase();
                    let tx_note = if let Some(sess) = self.sessions.get(&key) {
                        match sess.send_media_rtp(&rtp_pkt) {
                            Ok(()) => " + sent 1 RTP pkt over L2CAP",
                            Err(_) => " (media channel idle)",
                        }
                    } else {
                        ""
                    };
                    format!(
                        "{}: {} B -> {} B RTP in {} us{}",
                        enc.backend_name(),
                        bytes,
                        rtp_pkt.len(),
                        t0.elapsed().as_micros(),
                        tx_note
                    )
                }
                Err(e) => format!("Encode error: {e}"),
            }
        } else {
            "No active encoder".into()
        };

        format!(
            "{} | {} | Backends: {}",
            dev.name,
            bench,
            linked_native_backends().join(", ")
        )
    }
}
