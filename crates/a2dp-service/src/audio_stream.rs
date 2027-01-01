//! Native PortCls WaveRT (\\.\OpenA2dpAudio, native 44.1/48/88.2/96 kHz stereo)
//! -> Dedicated Capture Thread -> Drop-Oldest Ring Queue
//! -> Zero-Copy Pass-Through (when capture_hz == target_hz) or Exact-Ratio Cubic Hermite Resampler
//! -> Codec Encoder -> RTP -> OpenA2dp.sys L2CAP streamer.
//! Decoupling WaveRT capture from synchronous L2CAP TX prevents kernel ring-buffer overruns
//! whenever Bluetooth HCI or AVDTP signaling briefly stalls.
//! Drop-oldest queue semantics + post-AVDTP_START queue trim keep audio locked to real time
//! after any RF/controller hiccup without replaying stale queued audio.
//! Includes on-demand AVDTP START (0x07) / SUSPEND (0x09) + incoming AVDTP command ACK
//! + automatic Multipoint AVDTP recovery when headset invalidates/closes the SEID.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use a2dp_codecs::{create_encoder, EncoderConfig};
use a2dp_core::rtp::RtpPacketizer;
use a2dp_ipc::{ChannelMode, Codec, SamplingFrequency};
use tracing::{info, warn};

use crate::endpoint_name::{get_endpoint_volume, set_endpoint_sample_rate};
use crate::ioctl::{AudioCaptureHandle, KernelDriverHandle};

const CHUNK_STEREO_FRAMES: usize = 480;
/// 108 aptX HD blocks * 4 stereo frames = 432 frames (9.0 ms @ 48 kHz / 9.8 ms @ 44.1 kHz) -> 648 B + 12 B RTP = 660 B/pkt.
/// Fits inside a single Bluetooth 2-DH5 (679 B) baseband packet, preventing 2-packet fragmentation
/// and micro-crackles when 2.4 GHz Wi-Fi or Multipoint drops the link from 3-EDR to 2-EDR.
const APTX_HD_CHUNK_STEREO_FRAMES: usize = 432;
/// 2 * 128 LDAC LSU frames = 256 stereo frames (5.33 ms @ 48 kHz) -> exact 1 HQ packet (673 B <= 2-DH5 679 B),
/// eliminating uneven 1/2-packet burst pacing caused by non-LSU-aligned 480-frame reads.
const LDAC_CHUNK_STEREO_FRAMES: usize = 256;
/// ~235 ms (aptX HD @ 9.8 ms) / ~240 ms (480-frame codecs @ 10 ms) drop-oldest shock absorber
/// to absorb brief 2.4 GHz RF / Multipoint L2CAP TX stalls without dropping audio chunks.
const CAPTURE_QUEUE_CHUNKS: usize = 24;
/// Max chunks retained immediately after AVDTP_START handshake completes (~18 ms).
const POST_START_MAX_QUEUED_CHUNKS: usize = 2;
/// Log a warning whenever a single synchronous L2CAP media send blocks at or above this threshold.
const SLOW_L2CAP_SEND_WARN_MS: u128 = 65;
const IDLE_SUSPEND_SECS: u64 = 2;
const MAX_START_REJECTS_BEFORE_RECONF: u32 = 4;

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

/// Zero-drift exact-rational 4-point Catmull-Rom cubic Hermite stereo resampler.
/// Runs as a zero-overhead 1:1 passthrough whenever `in_hz == out_hz` (native 44.1 / 48 / 88.2 / 96 kHz),
/// and engages automatically with exact integer rational stepping if Windows capture rate differs.
struct StereoResampler {
    passthrough: bool,
    step_num: u64,
    step_den: u64,
    phase_num: u64,
    skip_frames: u64,
    hist: [[f32; 2]; 4],
}

impl StereoResampler {
    fn new(in_hz: u64, out_hz: u64) -> Self {
        let in_hz = in_hz.max(8_000);
        let out_hz = out_hz.max(8_000);
        if in_hz == out_hz {
            return Self {
                passthrough: true,
                step_num: 1,
                step_den: 1,
                phase_num: 0,
                skip_frames: 0,
                hist: [[0.0; 2]; 4],
            };
        }
        let g = gcd_u64(in_hz, out_hz);
        Self {
            passthrough: false,
            step_num: in_hz / g,
            step_den: out_hz / g,
            phase_num: 0,
            skip_frames: 0,
            hist: [[0.0; 2]; 4],
        }
    }

    fn reset(&mut self) {
        self.phase_num = 0;
        self.skip_frames = 0;
        self.hist = [[0.0; 2]; 4];
    }

    #[inline]
    fn catmull_rom(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> i16 {
        let a0 = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
        let a1 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let a2 = -0.5 * y0 + 0.5 * y2;
        let a3 = y1;
        (((a0 * t + a1) * t + a2) * t + a3)
            .round()
            .clamp(-32768.0, 32767.0) as i16
    }

    fn push_pcm_le_bytes(&mut self, pcm_bytes: &[u8], out: &mut Vec<i16>) {
        if self.passthrough {
            for pair in pcm_bytes.chunks_exact(2) {
                out.push(i16::from_le_bytes([pair[0], pair[1]]));
            }
            return;
        }

        let inv_den = 1.0_f32 / self.step_den as f32;
        for frame in pcm_bytes.chunks_exact(4) {
            let l = i16::from_le_bytes([frame[0], frame[1]]) as f32;
            let r = i16::from_le_bytes([frame[2], frame[3]]) as f32;
            self.hist[0] = self.hist[1];
            self.hist[1] = self.hist[2];
            self.hist[2] = self.hist[3];
            self.hist[3] = [l, r];

            if self.skip_frames > 0 {
                self.skip_frames -= 1;
                continue;
            }

            while self.phase_num < self.step_den {
                let t = self.phase_num as f32 * inv_den;
                let out_l = Self::catmull_rom(
                    self.hist[0][0],
                    self.hist[1][0],
                    self.hist[2][0],
                    self.hist[3][0],
                    t,
                );
                let out_r = Self::catmull_rom(
                    self.hist[0][1],
                    self.hist[1][1],
                    self.hist[2][1],
                    self.hist[3][1],
                    t,
                );
                out.push(out_l);
                out.push(out_r);
                self.phase_num += self.step_num;
            }

            let advance = self.phase_num / self.step_den;
            self.phase_num %= self.step_den;
            self.skip_frames = advance.saturating_sub(1);
        }
    }
}

struct PcmQueueState {
    buf: VecDeque<(Vec<u8>, bool, u32)>,
    closed: bool,
    dropped_oldest: u64,
}

enum QueuePop {
    Item {
        pcm_bytes: Vec<u8>,
        running: bool,
        capture_hz: u32,
        dropped_oldest: u64,
    },
    Timeout,
    Closed,
}

/// Bounded drop-oldest ring queue between real-time WaveRT capture and Bluetooth L2CAP TX.
struct PcmRingQueue {
    capacity: usize,
    state: Mutex<PcmQueueState>,
    not_empty: Condvar,
}

impl PcmRingQueue {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            state: Mutex::new(PcmQueueState {
                buf: VecDeque::with_capacity(capacity.max(1)),
                closed: false,
                dropped_oldest: 0,
            }),
            not_empty: Condvar::new(),
        }
    }

    fn push(&self, pcm_bytes: Vec<u8>, running: bool, capture_hz: u32) -> bool {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if st.closed {
            return false;
        }
        while st.buf.len() >= self.capacity {
            st.buf.pop_front();
            st.dropped_oldest = st.dropped_oldest.saturating_add(1);
        }
        st.buf.push_back((pcm_bytes, running, capture_hz));
        self.not_empty.notify_one();
        true
    }

    fn pop_timeout(&self, timeout: Duration) -> QueuePop {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if st.buf.is_empty() && !st.closed {
            let (guard, _) = match self.not_empty.wait_timeout(st, timeout) {
                Ok(r) => r,
                Err(poisoned) => poisoned.into_inner(),
            };
            st = guard;
        }
        if let Some((pcm_bytes, running, capture_hz)) = st.buf.pop_front() {
            let dropped_oldest = st.dropped_oldest;
            st.dropped_oldest = 0;
            QueuePop::Item {
                pcm_bytes,
                running,
                capture_hz,
                dropped_oldest,
            }
        } else if st.closed {
            QueuePop::Closed
        } else {
            QueuePop::Timeout
        }
    }

    fn trim_to_latest(&self, keep: usize) -> usize {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut trimmed = 0;
        while st.buf.len() > keep {
            st.buf.pop_front();
            trimmed += 1;
        }
        st.dropped_oldest = 0;
        trimmed
    }

    fn len(&self) -> usize {
        let st = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        st.buf.len()
    }

    fn close(&self) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        st.closed = true;
        self.not_empty.notify_all();
    }
}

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
    queue: Arc<PcmRingQueue>,
    capture_worker: Option<JoinHandle<()>>,
    tx_worker: Option<JoinHandle<()>>,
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
            info!(
                "Headset sent AVDTP_CLOSE/ABORT 0x{:02X} ({:02X?}) — ACKed, will reconfigure",
                sig_id, pkt
            );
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
            return Err(format!(
                "AVDTP signal 0x{signal_id:02X} short response ({resp:02X?})"
            ));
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

        let target_hz = if codec == Codec::Opus {
            48_000
        } else {
            sample_rate.hz()
        };
        // Automatically align Windows endpoint sample rate (44.1/48/88.2/96 kHz) for native 1:1 passthrough
        let _ = set_endpoint_sample_rate(target_hz);

        info!(
            "AudioStreamer ready on \\\\.\\OpenA2dpAudio -> {} @ {} [{}] (media=0x{:X}, sig=0x{:X}, SEID={}, Multipoint on-demand)",
            codec.display_name(),
            sample_rate.label(),
            encoder.backend_name(),
            media_handle,
            signaling_handle,
            acp_seid
        );

        let chunk_stereo_frames: usize = match codec {
            Codec::AptXhd => APTX_HD_CHUNK_STEREO_FRAMES,
            Codec::LDAC | Codec::AptXll => LDAC_CHUNK_STEREO_FRAMES,
            _ => CHUNK_STEREO_FRAMES,
        };
        let chunk_samples = chunk_stereo_frames * 2;
        let chunk_bytes = chunk_samples * 2;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_cap = Arc::clone(&stop_flag);
        let stop_tx = Arc::clone(&stop_flag);
        let alive = Arc::new(AtomicBool::new(true));
        let alive_tx = Arc::clone(&alive);
        let actively_playing = Arc::new(AtomicBool::new(false));
        let playing_tx = Arc::clone(&actively_playing);
        let needs_reconfigure = Arc::new(AtomicBool::new(false));
        let reconf_tx = Arc::clone(&needs_reconfigure);

        let queue = Arc::new(PcmRingQueue::new(CAPTURE_QUEUE_CHUNKS));
        let queue_cap = Arc::clone(&queue);
        let queue_tx = Arc::clone(&queue);

        // Dedicated real-time WaveRT capture thread
        let capture_worker = thread::spawn(move || {
            boost_audio_thread_priority();
            while !stop_cap.load(Ordering::Relaxed) {
                match audio_capture.read_pcm(chunk_bytes as u32, 25) {
                    Ok((pcm_bytes, running, capture_hz)) => {
                        if !queue_cap.push(pcm_bytes, running, capture_hz) {
                            break;
                        }
                    }
                    Err(e) => {
                        warn!("IOCTL_OPENA2DP_READ_PCM failed: {e}");
                        thread::sleep(Duration::from_millis(25));
                    }
                }
            }
            queue_cap.close();
        });

        // Dedicated Bluetooth passthrough/resample + encode + L2CAP TX thread
        let tx_worker = thread::spawn(move || {
            boost_audio_thread_priority();
            #[cfg(windows)]
            let _timer_guard = HighResTimerGuard::acquire();

            let target_hz_u64 = target_hz as u64;
            let mut current_in_hz: u64 = 0; // 0 forces initial mode log on first captured chunk
            let mut resampler = StereoResampler::new(target_hz_u64, target_hz_u64);
            let mut accum: Vec<i16> = Vec::with_capacity(chunk_samples * 4);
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
                let sig_poll_interval = if avdtp_started {
                    Duration::from_millis(3000)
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
                        resampler.reset();
                        queue_tx.trim_to_latest(0);
                    }
                    if st.remote_closed {
                        reconf_tx.store(true, Ordering::Relaxed);
                        alive_tx.store(false, Ordering::Relaxed);
                        return;
                    }
                }

                match queue_tx.pop_timeout(Duration::from_millis(50)) {
                    QueuePop::Item {
                        pcm_bytes,
                        running,
                        capture_hz,
                        dropped_oldest,
                    } => {
                        let in_hz = (capture_hz as u64).max(8_000);
                        if in_hz != current_in_hz {
                            current_in_hz = in_hz;
                            resampler = StereoResampler::new(current_in_hz, target_hz_u64);
                            accum.clear();
                            if current_in_hz == target_hz_u64 {
                                info!(
                                    "Native 1:1 passthrough active: {} Hz -> {} @ {} (zero resampling)",
                                    current_in_hz,
                                    codec.display_name(),
                                    sample_rate.label()
                                );
                            } else {
                                info!(
                                    "Dynamic resampler active: {} Hz -> {} ({})",
                                    current_in_hz,
                                    sample_rate.label(),
                                    codec.display_name()
                                );
                            }
                        }

                        if dropped_oldest > 0 && avdtp_started {
                            let approx_ms = ((dropped_oldest * chunk_stereo_frames as u64) * 1000)
                                / current_in_hz.max(1);
                            warn!(
                                "Audio capture queue overflow: dropped {} oldest chunk(s) (~{} ms) to stay live",
                                dropped_oldest, approx_ms
                            );
                        }

                        let has_signal = running
                            && !pcm_bytes.is_empty()
                            && pcm_bytes
                                .chunks_exact(2)
                                .any(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs() > 16);

                        if has_signal {
                            last_audio_at = Some(Instant::now());
                            playing_tx.store(true, Ordering::Relaxed);
                        }

                        if avdtp_started {
                            let idle_expired = !running
                                || last_audio_at
                                    .map(|t| t.elapsed() >= Duration::from_secs(IDLE_SUSPEND_SECS))
                                    .unwrap_or(true);
                            if idle_expired {
                                let mut st = IncomingSignalState::default();
                                match send_avdtp_signal(
                                    &driver,
                                    signaling_handle,
                                    &mut sig_tx,
                                    0x09,
                                    acp_seid,
                                    &mut st,
                                ) {
                                    Ok(()) => info!(
                                        "AVDTP_SUSPEND sent (idle {}s — headset released for Multipoint)",
                                        IDLE_SUSPEND_SECS
                                    ),
                                    Err(e) => warn!("AVDTP_SUSPEND note: {e}"),
                                }
                                avdtp_started = false;
                                playing_tx.store(false, Ordering::Relaxed);
                                accum.clear();
                                resampler.reset();
                                queue_tx.trim_to_latest(0);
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
                                resampler.reset();
                                continue;
                            }
                            let mut st = IncomingSignalState::default();
                            match send_avdtp_signal(
                                &driver,
                                signaling_handle,
                                &mut sig_tx,
                                0x07,
                                acp_seid,
                                &mut st,
                            ) {
                                Ok(()) => {
                                    avdtp_started = true;
                                    consecutive_start_rejects = 0;
                                    let trimmed = queue_tx.trim_to_latest(POST_START_MAX_QUEUED_CHUNKS);
                                    if trimmed > 0 {
                                        info!(
                                            "AVDTP_START sent — streaming {} @ {} live (trimmed {} stale queued chunk(s))",
                                            codec.display_name(),
                                            sample_rate.label(),
                                            trimmed
                                        );
                                    } else {
                                        info!(
                                            "AVDTP_START sent — streaming {} @ {} live",
                                            codec.display_name(),
                                            sample_rate.label()
                                        );
                                    }
                                }
                                Err(e) => {
                                    consecutive_start_rejects += 1;
                                    warn!(
                                        "AVDTP_START failed ({}/{}): {e}",
                                        consecutive_start_rejects, MAX_START_REJECTS_BEFORE_RECONF
                                    );
                                    if e.contains("error 1167") || e.contains("error 1168") {
                                        alive_tx.store(false, Ordering::Relaxed);
                                        return;
                                    }
                                    if st.remote_closed
                                        || consecutive_start_rejects >= MAX_START_REJECTS_BEFORE_RECONF
                                    {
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
                        resampler.push_pcm_le_bytes(&pcm_bytes, &mut accum);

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
                                        Codec::AptX | Codec::AptXll => payload.clone(),
                                        Codec::LDAC => {
                                            let frames = ((payload[0] & 0x0F) as u32).max(1);
                                            rtp.build_packet(frames * ldac_frame_samples, payload)
                                        }
                                        Codec::SBC | Codec::SbcXq => {
                                            let frames = ((payload[0] & 0x0F) as u32).max(1);
                                            rtp.build_packet(frames * 128, payload)
                                        }
                                        Codec::Opus => rtp.build_packet(960, payload),
                                        Codec::LHDC => {
                                            let step = (target_hz / 50).max(240);
                                            rtp.build_packet(step, payload)
                                        }
                                        _ => rtp.build_packet(chunk_stereo_frames as u32, payload),
                                    };
                                    let send_started = Instant::now();
                                    if let Err(e) = driver.send_l2cap(media_handle, &packet) {
                                        warn!("L2CAP media send failed (device disconnected?): {e}");
                                        alive_tx.store(false, Ordering::Relaxed);
                                        return;
                                    }
                                    let send_ms = send_started.elapsed().as_millis();
                                    packets_sent += 1;
                                    if send_ms >= SLOW_L2CAP_SEND_WARN_MS {
                                        warn!(
                                            "Bluetooth L2CAP TX stall: send_l2cap blocked for {} ms (pkt #{}, queued={})",
                                            send_ms,
                                            packets_sent,
                                            queue_tx.len()
                                        );
                                    }
                                    if packets_sent == 1 || packets_sent % 500 == 0 {
                                        info!(
                                            "Streaming {} @ {} native PortCls live: {} packets sent ({} B/pkt)",
                                            codec.display_name(),
                                            sample_rate.label(),
                                            packets_sent,
                                            packet.len()
                                        );
                                    }
                                }
                            }
                        }
                    }
                    QueuePop::Timeout => {}
                    QueuePop::Closed => break,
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
            queue,
            capture_worker: Some(capture_worker),
            tx_worker: Some(tx_worker),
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
        self.queue.close();
        if let Some(h) = self.tx_worker.take() {
            let _ = h.join();
        }
        if let Some(h) = self.capture_worker.take() {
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
