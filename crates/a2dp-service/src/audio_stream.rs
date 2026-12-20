//! Native PortCls WaveRT (\\.\OpenA2dpAudio) -> Codec Encoder -> RTP -> OpenA2dp.sys L2CAP streamer.
//! On-demand AVDTP START (0x07) / SUSPEND (0x09) + incoming AVDTP command ACK (DELAYREPORT/SUSPEND/CLOSE)
//! + automatic Multipoint AVDTP recovery when headset invalidates/closes the SEID.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use a2dp_codecs::{create_encoder, EncoderConfig};
use a2dp_core::rtp::RtpPacketizer;
use a2dp_ipc::{ChannelMode, Codec, SamplingFrequency};
use tracing::{info, warn};

use crate::endpoint_name::get_endpoint_volume;
use crate::ioctl::{AudioCaptureHandle, KernelDriverHandle};

const CHUNK_STEREO_FRAMES: usize = 480;
/// 108 aptX HD blocks * 4 stereo frames = 432 frames (9.0 ms @ 48 kHz) -> 648 B + 12 B RTP = 660 B/pkt.
/// Fits inside a single Bluetooth 2-DH5 (679 B) baseband packet, preventing 2-packet fragmentation
/// and micro-crackles when 2.4 GHz Wi-Fi or Multipoint drops the link from 3-EDR to 2-EDR.
const APTX_HD_CHUNK_STEREO_FRAMES: usize = 432;
const IDLE_SUSPEND_SECS: u64 = 2;
const MAX_START_REJECTS_BEFORE_RECONF: u32 = 4;

#[cfg(windows)]
struct HighResTimerGuard {
    active: bool,
}

#[cfg(windows)]
impl HighResTimerGuard {
    fn acquire() -> Self {
        #[link(name = "winmm")]
        extern "system" {
            fn timeBeginPeriod(uPeriod: u32) -> u32;
        }
        let ok = unsafe { timeBeginPeriod(1) } == 0;
        Self { active: ok }
    }
}

#[cfg(windows)]
impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        if self.active {
            #[link(name = "winmm")]
            extern "system" {
                fn timeEndPeriod(uPeriod: u32) -> u32;
            }
            unsafe {
                timeEndPeriod(1);
            }
        }
    }
}

#[cfg(windows)]
fn boost_audio_thread_priority() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    };
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    }
}

#[cfg(not(windows))]
fn boost_audio_thread_priority() {}

pub struct AudioStreamer {
    stop_flag: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    actively_playing: Arc<AtomicBool>,
    needs_reconfigure: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct IncomingSignalState {
    remote_suspended: bool,
    remote_closed: bool,
}

fn handle_incoming_avdtp_cmd(
    driver: &KernelDriverHandle,
    sig_handle: u64,
    pkt: &[u8],
    state: &mut IncomingSignalState,
) {
    if pkt.len() < 2 {
        return;
    }
    let sig_id = pkt[1] & 0x3F;
    let ack = [(pkt[0] & 0xF0) | 0x02, pkt[1]];
    let _ = driver.send_l2cap(sig_handle, &ack);
    match sig_id {
        0x09 => {
            info!("Headset sent AVDTP_SUSPEND ({:02X?}) — ACKed", pkt);
            state.remote_suspended = true;
        }
        0x08 | 0x0A => {
            info!("Headset sent AVDTP_CLOSE/ABORT 0x{:02X} ({:02X?}) — ACKed, will reconfigure", sig_id, pkt);
            state.remote_suspended = true;
            state.remote_closed = true;
        }
        0x0D => {
            // AVDTP_DELAYREPORT — silent ACK to keep AVDTP 1.3 state machine happy
        }
        _ => {
            info!("Headset sent AVDTP cmd 0x{:02X} ({:02X?}) — ACKed", sig_id, pkt);
        }
    }
}

fn drain_incoming_avdtp(
    driver: &KernelDriverHandle,
    sig_handle: u64,
    state: &mut IncomingSignalState,
) {
    for _ in 0..4 {
        match driver.recv_l2cap(sig_handle, 1) {
            Ok(pkt) if pkt.len() >= 2 && (pkt[0] & 0x03) == 0x00 => {
                handle_incoming_avdtp_cmd(driver, sig_handle, &pkt, state);
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

fn send_avdtp_signal(
    driver: &KernelDriverHandle,
    sig_handle: u64,
    tx_label: &mut u8,
    signal_id: u8,
    acp_seid: u8,
    state: &mut IncomingSignalState,
) -> Result<(), String> {
    drain_incoming_avdtp(driver, sig_handle, state);

    let tx = *tx_label & 0x0F;
    *tx_label = (*tx_label + 1) & 0x0F;
    let cmd = [(tx << 4), signal_id, acp_seid << 2];
    driver.send_l2cap(sig_handle, &cmd)?;

    for _ in 0..8 {
        let resp = driver.recv_l2cap(sig_handle, 1500)?;
        if resp.len() < 2 {
            return Err(format!("AVDTP signal 0x{signal_id:02X} short response ({resp:02X?})"));
        }
        let msg_type = resp[0] & 0x03;
        if msg_type == 0x00 {
            handle_incoming_avdtp_cmd(driver, sig_handle, &resp, state);
            continue;
        }
        if (resp[0] >> 4) != tx {
            continue;
        }
        if msg_type == 0x03 {
            // For START (0x07) and SUSPEND (0x09), AVDTP 1.3 Reject is 4 bytes: [hdr, sig, acp_seid, error_code]
            let code = if (signal_id == 0x07 || signal_id == 0x09) && resp.len() >= 4 {
                resp[3]
            } else {
                *resp.get(2).unwrap_or(&0xFF)
            };
            return Err(format!(
                "AVDTP signal 0x{signal_id:02X} rejected (error=0x{code:02X}, raw={resp:02X?})"
            ));
        }
        if msg_type == 0x01 {
            return Err(format!(
                "AVDTP signal 0x{signal_id:02X} general reject (raw={resp:02X?})"
            ));
        }
        return Ok(());
    }
    Err(format!("AVDTP signal 0x{signal_id:02X} no matching response"))
}

impl AudioStreamer {
    pub fn start(
        driver: Arc<KernelDriverHandle>,
        media_handle: u64,
        signaling_handle: u64,
        acp_seid: u8,
        codec: Codec,
        sample_rate: SamplingFrequency,
        channel_mode: ChannelMode,
        bitrate_kbps: u32,
        avrcp_hw_volume: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let audio_capture = AudioCaptureHandle::open()?;
        let mut encoder = create_encoder(EncoderConfig {
            codec,
            sample_rate,
            channel_mode,
            bitrate_kbps,
        })?;

        info!(
            "AudioStreamer ready on \\\\.\\OpenA2dpAudio (48 kHz stereo) -> {} [{}] (media=0x{:X}, sig=0x{:X}, SEID={}, Multipoint on-demand)",
            codec.display_name(),
            encoder.backend_name(),
            media_handle,
            signaling_handle,
            acp_seid
        );

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_tx = Arc::clone(&stop_flag);
        let alive = Arc::new(AtomicBool::new(true));
        let alive_tx = Arc::clone(&alive);
        let actively_playing = Arc::new(AtomicBool::new(false));
        let playing_tx = Arc::clone(&actively_playing);
        let needs_reconfigure = Arc::new(AtomicBool::new(false));
        let reconf_tx = Arc::clone(&needs_reconfigure);

        let worker = thread::spawn(move || {
            boost_audio_thread_priority();
            #[cfg(windows)]
            let _timer_guard = HighResTimerGuard::acquire();

            let chunk_stereo_frames: usize = match codec {
                Codec::AptXhd => APTX_HD_CHUNK_STEREO_FRAMES,
                _ => CHUNK_STEREO_FRAMES,
            };
            let chunk_samples = chunk_stereo_frames * 2;
            let chunk_bytes = chunk_samples * 2;

            let mut accum: Vec<i16> = Vec::with_capacity(chunk_samples * 2);
            let mut encoded_packets: Vec<Vec<u8>> = Vec::with_capacity(4);
            let mut rtp = RtpPacketizer::new(0x0000_0001, 96);
            let mut packets_sent: u64 = 0;
            let mut sw_gain: f32 = 1.0;
            let mut avdtp_started = false;
            let mut sig_tx: u8 = 8;
            let mut last_audio_at: Option<Instant> = None;
            let mut last_sig_poll = Instant::now();
            let mut consecutive_start_rejects: u32 = 0;

            while !stop_tx.load(Ordering::Relaxed) {
                // Poll incoming AVDTP commands (DELAYREPORT / SUSPEND / CLOSE).
                // Use a wider interval while actively streaming so signaling IOCTLs don't add jitter.
                let sig_poll_interval = if avdtp_started {
                    Duration::from_millis(1500)
                } else {
                    Duration::from_millis(400)
                };
                if last_sig_poll.elapsed() >= sig_poll_interval {
                    last_sig_poll = Instant::now();
                    let mut st = IncomingSignalState::default();
                    drain_incoming_avdtp(&driver, signaling_handle, &mut st);
                    if st.remote_suspended {
                        avdtp_started = false;
                        accum.clear();
                    }
                    if st.remote_closed {
                        reconf_tx.store(true, Ordering::Relaxed);
                        alive_tx.store(false, Ordering::Relaxed);
                        return;
                    }
                }

                match audio_capture.read_pcm(chunk_bytes as u32, 50) {
                    Ok((pcm_bytes, running)) => {
                        let has_signal = running && !pcm_bytes.is_empty() && pcm_bytes
                            .chunks_exact(2)
                            .any(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs() > 16);

                        if has_signal {
                            last_audio_at = Some(Instant::now());
                            playing_tx.store(true, Ordering::Relaxed);
                        }

                        // Suspend AVDTP after 2s of silence / stopped stream so Multipoint & Smart Control are free
                        if avdtp_started {
                            let idle_expired = !running
                                || last_audio_at
                                    .map(|t| t.elapsed() >= Duration::from_secs(IDLE_SUSPEND_SECS))
                                    .unwrap_or(true);
                            if idle_expired {
                                let mut st = IncomingSignalState::default();
                                match send_avdtp_signal(&driver, signaling_handle, &mut sig_tx, 0x09, acp_seid, &mut st) {
                                    Ok(()) => info!("AVDTP_SUSPEND sent (idle {}s — headset released for Multipoint)", IDLE_SUSPEND_SECS),
                                    Err(e) => warn!("AVDTP_SUSPEND note: {e}"),
                                }
                                avdtp_started = false;
                                playing_tx.store(false, Ordering::Relaxed);
                                accum.clear();
                                if st.remote_closed {
                                    reconf_tx.store(true, Ordering::Relaxed);
                                    alive_tx.store(false, Ordering::Relaxed);
                                    return;
                                }
                                continue;
                            }
                        } else {
                            if !has_signal {
                                consecutive_start_rejects = 0;
                                playing_tx.store(false, Ordering::Relaxed);
                                accum.clear();
                                continue;
                            }
                            let mut st = IncomingSignalState::default();
                            match send_avdtp_signal(&driver, signaling_handle, &mut sig_tx, 0x07, acp_seid, &mut st) {
                                Ok(()) => {
                                    avdtp_started = true;
                                    consecutive_start_rejects = 0;
                                    info!("AVDTP_START sent — streaming {} live", codec.display_name());
                                }
                                Err(e) => {
                                    consecutive_start_rejects += 1;
                                    warn!("AVDTP_START failed ({}/{}): {e}", consecutive_start_rejects, MAX_START_REJECTS_BEFORE_RECONF);
                                    if e.contains("error 1167") || e.contains("error 1168") {
                                        alive_tx.store(false, Ordering::Relaxed);
                                        return;
                                    }
                                    if st.remote_closed || consecutive_start_rejects >= MAX_START_REJECTS_BEFORE_RECONF {
                                        warn!("AVDTP_START persistently rejected — triggering seamless AVDTP reconfigure");
                                        reconf_tx.store(true, Ordering::Relaxed);
                                        alive_tx.store(false, Ordering::Relaxed);
                                        return;
                                    }
                                    thread::sleep(Duration::from_millis(350));
                                    continue;
                                }
                            }
                        }

                        if pcm_bytes.is_empty() {
                            continue;
                        }
                        for pair in pcm_bytes.chunks_exact(2) {
                            accum.push(i16::from_le_bytes([pair[0], pair[1]]));
                        }
                        while accum.len() >= chunk_samples {
                            let mut pcm_block: Vec<i16> = accum.drain(..chunk_samples).collect();

                            if !avrcp_hw_volume.load(Ordering::Relaxed) {
                                if packets_sent % 10 == 0 {
                                    if let Some((scalar, muted)) = get_endpoint_volume() {
                                        sw_gain = if muted { 0.0 } else { scalar * scalar };
                                    }
                                }
                                if (sw_gain - 1.0).abs() > 0.001 {
                                    for s in &mut pcm_block {
                                        *s = ((*s as f32) * sw_gain).clamp(-32768.0, 32767.0) as i16;
                                    }
                                }
                            }

                            encoded_packets.clear();
                            if let Ok(()) = encoder.encode_packets_i16(&pcm_block, &mut encoded_packets) {
                                let ldac_frame_samples: u32 = match sample_rate {
                                    SamplingFrequency::Khz88_2 | SamplingFrequency::Khz96 => 256,
                                    _ => 128,
                                };
                                for payload in &encoded_packets {
                                    if payload.is_empty() {
                                        continue;
                                    }
                                    let packet = match codec {
                                        Codec::AptX => payload.clone(),
                                        Codec::LDAC => {
                                            let frames = ((payload[0] & 0x0F) as u32).max(1);
                                            rtp.build_packet(frames * ldac_frame_samples, payload)
                                        }
                                        Codec::SBC => {
                                            let frames = ((payload[0] & 0x0F) as u32).max(1);
                                            rtp.build_packet(frames * 128, payload)
                                        }
                                        _ => rtp.build_packet(chunk_stereo_frames as u32, payload),
                                    };
                                    if let Err(e) = driver.send_l2cap(media_handle, &packet) {
                                        warn!("L2CAP media send failed (device disconnected?): {e}");
                                        alive_tx.store(false, Ordering::Relaxed);
                                        return;
                                    }
                                    packets_sent += 1;
                                    if packets_sent == 1 || packets_sent % 500 == 0 {
                                        info!(
                                            "Streaming {} native PortCls live: {} packets sent ({} B/pkt)",
                                            codec.display_name(),
                                            packets_sent,
                                            packet.len()
                                        );
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        warn!("IOCTL_OPENA2DP_READ_PCM failed: {e}");
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }

            if avdtp_started {
                let mut st = IncomingSignalState::default();
                let _ = send_avdtp_signal(&driver, signaling_handle, &mut sig_tx, 0x09, acp_seid, &mut st);
            }
            playing_tx.store(false, Ordering::Relaxed);
            alive_tx.store(false, Ordering::Relaxed);
            info!("AudioStreamer stopped ({} packets sent)", packets_sent);
        });

        Ok(Self {
            stop_flag,
            alive,
            actively_playing,
            needs_reconfigure,
            worker: Some(worker),
        })
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    pub fn is_actively_playing(&self) -> bool {
        self.actively_playing.load(Ordering::Relaxed)
    }

    pub fn needs_reconfigure(&self) -> bool {
        self.needs_reconfigure.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.actively_playing.store(false, Ordering::Relaxed);
        self.alive.store(false, Ordering::Relaxed);
    }
}

impl Drop for AudioStreamer {
    fn drop(&mut self) {
        self.stop();
    }
}
