//! Native 100% Apache-2.0 A2DP audio codec encoders:
//! - Qualcomm AOSP `encoder_for_aptx` (aptX)
//! - Qualcomm AOSP `encoder_for_aptxhd` (aptX HD)
//! - Sony / AOSP `libldac` (LDAC)
//! - AOSP `embdrv/sbc` (SBC / SBC XQ)
//! - Pure-Rust `rusty-opus` (RFC 6716 Opus, BSD-3-Clause)
//! - Portable C99 AOSP `lhdcv5` (LHDC v5, Apache-2.0)

use a2dp_ipc::{ChannelMode, Codec, SamplingFrequency};

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub codec: Codec,
    pub sample_rate: SamplingFrequency,
    pub channel_mode: ChannelMode,
    pub bitrate_kbps: u32,
}

pub trait AudioEncoder: Send {
    fn backend_name(&self) -> &'static str;
    fn codec(&self) -> Codec;
    /// Encodes interleaved stereo 16-bit PCM (`[L0, R0, L1, R1, ...]`) into a single A2DP payload buffer.
    fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String>;

    /// Encodes interleaved stereo 16-bit PCM into 0 or more discrete A2DP media payloads
    /// (used by frame-accumulating encoders like LDAC and SBC where one PCM chunk yields discrete MTU packets).
    fn encode_packets_i16(&mut self, pcm: &[i16], packets: &mut Vec<Vec<u8>>) -> Result<(), String> {
        let mut buf = Vec::new();
        let n = self.encode_pcm_i16(pcm, &mut buf)?;
        if n > 0 {
            packets.push(buf);
        }
        Ok(())
    }
}

pub fn has_native_encoder(codec: Codec) -> bool {
    match codec {
        Codec::AptX | Codec::AptXll => cfg!(have_aosp_aptx),
        Codec::AptXhd => cfg!(have_aosp_aptxhd),
        Codec::LDAC => cfg!(have_ldac),
        Codec::SBC | Codec::SbcXq => cfg!(have_aosp_sbc),
        Codec::LHDC => cfg!(have_lhdcv5),
        Codec::Opus => true,
        _ => false,
    }
}

pub fn linked_native_backends() -> Vec<&'static str> {
    let mut list = Vec::new();
    #[cfg(have_aosp_aptx)]
    list.push("AOSP encoder_for_aptx (Apache-2.0)");
    #[cfg(have_aosp_aptxhd)]
    list.push("AOSP encoder_for_aptxhd (Apache-2.0)");
    #[cfg(have_ldac)]
    list.push("AOSP libldac (Apache-2.0)");
    #[cfg(have_aosp_sbc)]
    list.push("AOSP embdrv/sbc (Apache-2.0)");
    list.push("rusty-opus RFC 6716 (BSD-3-Clause)");
    #[cfg(have_lhdcv5)]
    list.push("AOSP LHDC v5 C99 (Apache-2.0)");
    if list.is_empty() {
        list.push("stub-only (run scripts/fetch_aosp_aptx.ps1 and init third_party/ldacBT)");
    }
    list
}

// ---------------------------------------------------------------------------
// 1. Official Qualcomm AOSP aptX Encoder (Apache-2.0)
// ---------------------------------------------------------------------------
#[cfg(have_aosp_aptx)]
mod aosp_aptx_ffi {
    use super::*;
    use std::ffi::{c_int, c_short, c_void};

    extern "C" {
        fn SizeofAptxbtenc() -> c_int;
        fn aptxbtenc_init(state: *mut c_void, endian: c_short) -> c_int;
        fn aptxbtenc_encodestereo(
            state: *mut c_void,
            pcm_l: *const c_void,
            pcm_r: *const c_void,
            buffer: *mut c_void,
        ) -> c_int;
    }

    pub struct AospAptxEncoder {
        state: Vec<u64>,
    }

    unsafe impl Send for AospAptxEncoder {}

    impl AospAptxEncoder {
        pub fn new() -> Result<Self, String> {
            let size = unsafe { SizeofAptxbtenc() };
            if size <= 0 {
                return Err(format!("SizeofAptxbtenc returned invalid size {size}"));
            }
            let words = ((size as usize) + 7) / 8;
            let mut state = vec![0u64; words];
            let rc = unsafe { aptxbtenc_init(state.as_mut_ptr() as *mut c_void, 0) };
            if rc != 0 {
                return Err(format!("aptxbtenc_init failed with code {rc}"));
            }
            Ok(Self { state })
        }
    }

    impl AudioEncoder for AospAptxEncoder {
        fn backend_name(&self) -> &'static str {
            "AOSP Qualcomm encoder_for_aptx (Apache-2.0)"
        }

        fn codec(&self) -> Codec {
            Codec::AptX
        }

        fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
            let blocks = pcm.len() / 8;
            out.clear();
            out.reserve(blocks * 4);

            for blk in 0..blocks {
                let base = blk * 8;
                let pcm_l: [i32; 4] = [
                    pcm[base] as i32,
                    pcm[base + 2] as i32,
                    pcm[base + 4] as i32,
                    pcm[base + 6] as i32,
                ];
                let pcm_r: [i32; 4] = [
                    pcm[base + 1] as i32,
                    pcm[base + 3] as i32,
                    pcm[base + 5] as i32,
                    pcm[base + 7] as i32,
                ];
                let mut encoded: [u16; 2] = [0u16; 2];
                unsafe {
                    aptxbtenc_encodestereo(
                        self.state.as_mut_ptr() as *mut c_void,
                        pcm_l.as_ptr() as *const c_void,
                        pcm_r.as_ptr() as *const c_void,
                        encoded.as_mut_ptr() as *mut c_void,
                    );
                }
                out.extend_from_slice(&encoded[0].to_be_bytes());
                out.extend_from_slice(&encoded[1].to_be_bytes());
            }
            Ok(out.len())
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Official Qualcomm AOSP aptX HD Encoder (Apache-2.0)
// ---------------------------------------------------------------------------
#[cfg(have_aosp_aptxhd)]
mod aosp_aptxhd_ffi {
    use super::*;
    use std::ffi::{c_int, c_short, c_void};

    extern "C" {
        fn SizeofAptxhdbtenc() -> c_int;
        fn aptxhdbtenc_init(state: *mut c_void, endian: c_short) -> c_int;
        fn aptxhdbtenc_encodestereo(
            state: *mut c_void,
            pcm_l: *const c_void,
            pcm_r: *const c_void,
            buffer: *mut c_void,
        ) -> c_int;
    }

    pub struct AospAptxHdEncoder {
        state: Vec<u64>,
    }

    unsafe impl Send for AospAptxHdEncoder {}

    impl AospAptxHdEncoder {
        pub fn new() -> Result<Self, String> {
            let size = unsafe { SizeofAptxhdbtenc() };
            if size <= 0 {
                return Err(format!("SizeofAptxhdbtenc returned invalid size {size}"));
            }
            let words = ((size as usize) + 7) / 8;
            let mut state = vec![0u64; words];
            let rc = unsafe { aptxhdbtenc_init(state.as_mut_ptr() as *mut c_void, 0) };
            if rc != 0 {
                return Err(format!("aptxhdbtenc_init failed with code {rc}"));
            }
            Ok(Self { state })
        }
    }

    impl AudioEncoder for AospAptxHdEncoder {
        fn backend_name(&self) -> &'static str {
            "AOSP Qualcomm encoder_for_aptxhd (Apache-2.0)"
        }

        fn codec(&self) -> Codec {
            Codec::AptXhd
        }

        fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
            let blocks = pcm.len() / 8;
            out.clear();
            out.reserve(blocks * 6);

            for blk in 0..blocks {
                let base = blk * 8;
                let pcm_l: [i32; 4] = [
                    (pcm[base] as i32) << 8,
                    (pcm[base + 2] as i32) << 8,
                    (pcm[base + 4] as i32) << 8,
                    (pcm[base + 6] as i32) << 8,
                ];
                let pcm_r: [i32; 4] = [
                    (pcm[base + 1] as i32) << 8,
                    (pcm[base + 3] as i32) << 8,
                    (pcm[base + 5] as i32) << 8,
                    (pcm[base + 7] as i32) << 8,
                ];
                let mut encoded: [u32; 2] = [0u32; 2];
                unsafe {
                    aptxhdbtenc_encodestereo(
                        self.state.as_mut_ptr() as *mut c_void,
                        pcm_l.as_ptr() as *const c_void,
                        pcm_r.as_ptr() as *const c_void,
                        encoded.as_mut_ptr() as *mut c_void,
                    );
                }
                out.push(((encoded[0] >> 16) & 0xFF) as u8);
                out.push(((encoded[0] >> 8) & 0xFF) as u8);
                out.push((encoded[0] & 0xFF) as u8);
                out.push(((encoded[1] >> 16) & 0xFF) as u8);
                out.push(((encoded[1] >> 8) & 0xFF) as u8);
                out.push((encoded[1] & 0xFF) as u8);
            }
            Ok(out.len())
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Official AOSP libldac Encoder (Apache-2.0)
// ---------------------------------------------------------------------------
#[cfg(have_ldac)]
mod libldac_ffi {
    use super::*;
    use std::ffi::{c_int, c_uchar, c_void};

    const LDACBT_ENC_LSU: usize = 128;
    const LDACBT_MAX_NBYTES: usize = 1024;
    const LDACBT_SMPL_FMT_S16: c_int = 0x2;
    const LDACBT_EQMID_HQ: c_int = 0;
    const LDACBT_EQMID_SQ: c_int = 1;
    const LDACBT_EQMID_MQ: c_int = 2;
    const LDACBT_DEFAULT_MTU: c_int = 679;

    #[repr(C)]
    struct LdacBtHandle {
        _private: [u8; 0],
    }

    extern "C" {
        fn ldacBT_get_handle() -> *mut LdacBtHandle;
        fn ldacBT_free_handle(h: *mut LdacBtHandle);
        fn ldacBT_init_handle_encode(
            h: *mut LdacBtHandle,
            mtu: c_int,
            eqmid: c_int,
            cm: c_int,
            fmt: c_int,
            sf: c_int,
        ) -> c_int;
        fn ldacBT_encode(
            h: *mut LdacBtHandle,
            p_pcm: *mut c_void,
            pcm_used: *mut c_int,
            p_stream: *mut c_uchar,
            stream_sz: *mut c_int,
            frame_num: *mut c_int,
        ) -> c_int;
        fn ldacBT_get_error_code(h: *mut LdacBtHandle) -> c_int;
    }

    pub struct LibLdacEncoder {
        handle: *mut LdacBtHandle,
        lsu_frames: usize,
        pcm_accum: Vec<i16>,
        stream_buf: [u8; LDACBT_MAX_NBYTES],
    }

    unsafe impl Send for LibLdacEncoder {}

    impl LibLdacEncoder {
        pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
            let handle = unsafe { ldacBT_get_handle() };
            if handle.is_null() {
                return Err("ldacBT_get_handle returned null".into());
            }
            let eqmid = if cfg.bitrate_kbps >= 800 {
                LDACBT_EQMID_HQ
            } else if cfg.bitrate_kbps >= 500 {
                LDACBT_EQMID_SQ
            } else {
                LDACBT_EQMID_MQ
            };
            let cm = match cfg.channel_mode {
                ChannelMode::Mono => 0x04,
                ChannelMode::DualChannel => 0x02,
                ChannelMode::Stereo | ChannelMode::JointStereo => 0x01,
            };
            let sf = match cfg.sample_rate {
                SamplingFrequency::Khz44_1 => 44_100,
                SamplingFrequency::Khz48 => 48_000,
                SamplingFrequency::Khz88_2 => 88_200,
                SamplingFrequency::Khz96 => 96_000,
                _ => 48_000,
            };

            let rc = unsafe {
                ldacBT_init_handle_encode(
                    handle,
                    LDACBT_DEFAULT_MTU,
                    eqmid,
                    cm,
                    LDACBT_SMPL_FMT_S16,
                    sf,
                )
            };
            if rc != 0 {
                let err = unsafe { ldacBT_get_error_code(handle) };
                unsafe { ldacBT_free_handle(handle) };
                return Err(format!("ldacBT_init_handle_encode failed (rc={rc}, err=0x{err:X})"));
            }

            let lsu_frames = match cfg.sample_rate {
                SamplingFrequency::Khz88_2 | SamplingFrequency::Khz96 => LDACBT_ENC_LSU * 2,
                _ => LDACBT_ENC_LSU,
            };
            Ok(Self {
                handle,
                lsu_frames,
                pcm_accum: Vec::with_capacity(lsu_frames * 4),
                stream_buf: [0u8; LDACBT_MAX_NBYTES],
            })
        }

        fn encode_lsu_block(&mut self, block: &[i16]) -> Result<Option<Vec<u8>>, String> {
            let mut pcm_used: c_int = 0;
            let mut stream_sz: c_int = 0;
            let mut frame_num: c_int = 0;

            let rc = unsafe {
                ldacBT_encode(
                    self.handle,
                    block.as_ptr() as *mut c_void,
                    &mut pcm_used,
                    self.stream_buf.as_mut_ptr(),
                    &mut stream_sz,
                    &mut frame_num,
                )
            };
            if rc != 0 {
                let err = unsafe { ldacBT_get_error_code(self.handle) };
                return Err(format!("ldacBT_encode failed (rc={rc}, err=0x{err:X})"));
            }
            if stream_sz > 0 && frame_num > 0 {
                let sz = (stream_sz as usize).min(LDACBT_MAX_NBYTES);
                let mut payload = Vec::with_capacity(1 + sz);
                payload.push((frame_num as u8) & 0x0F);
                payload.extend_from_slice(&self.stream_buf[..sz]);
                Ok(Some(payload))
            } else {
                Ok(None)
            }
        }
    }

    impl Drop for LibLdacEncoder {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { ldacBT_free_handle(self.handle) };
            }
        }
    }

    impl AudioEncoder for LibLdacEncoder {
        fn backend_name(&self) -> &'static str {
            "AOSP Sony libldac (Apache-2.0)"
        }

        fn codec(&self) -> Codec {
            Codec::LDAC
        }

        fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
            let mut packets = Vec::new();
            self.encode_packets_i16(pcm, &mut packets)?;
            out.clear();
            if let Some(first) = packets.into_iter().next() {
                out.extend_from_slice(&first);
            }
            Ok(out.len())
        }

        fn encode_packets_i16(&mut self, pcm: &[i16], packets: &mut Vec<Vec<u8>>) -> Result<(), String> {
            self.pcm_accum.extend_from_slice(pcm);
            let step = self.lsu_frames * 2;
            let mut offset = 0;
            while self.pcm_accum.len() - offset >= step {
                let block = &self.pcm_accum[offset..offset + step];
                let mut owned = [0i16; LDACBT_ENC_LSU * 4];
                owned[..step].copy_from_slice(block);
                if let Some(pkt) = self.encode_lsu_block(&owned[..step])? {
                    packets.push(pkt);
                }
                offset += step;
            }
            if offset > 0 {
                self.pcm_accum.drain(..offset);
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Official AOSP SBC Encoder (Apache-2.0 universal fallback)
// ---------------------------------------------------------------------------
#[cfg(have_aosp_sbc)]
mod aosp_sbc_ffi {
    use super::*;
    use std::ffi::{c_int, c_void};

    const SBC_FRAME_STEREO_SAMPLES: usize = 128; // 16 blocks * 8 subbands
    const SBC_FRAMES_PER_RTP_PACKET: usize = 5; // 5 * ~119 B = ~595 B (fits min 672 B L2CAP MTU)
    const SBC_MAX_FRAME_BYTES: usize = 256;

    extern "C" {
        fn opena2dp_sbc_create(sample_rate_hz: c_int, channel_mode: c_int, bitpool: c_int) -> *mut c_void;
        fn opena2dp_sbc_encode_frame(handle: *mut c_void, pcm: *mut i16, out_buf: *mut u8) -> c_int;
        fn opena2dp_sbc_destroy(handle: *mut c_void);
    }

    pub struct AospSbcEncoder {
        handle: *mut c_void,
        codec: Codec,
        pcm_accum: Vec<i16>,
        frame_buf: Vec<u8>,
        frame_count: u8,
    }

    unsafe impl Send for AospSbcEncoder {}

    impl AospSbcEncoder {
        pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
            let sf = cfg.sample_rate.hz() as c_int;
            let is_xq = cfg.codec == Codec::SbcXq;
            let cm = if is_xq {
                1 // SBC_DUAL for SBC XQ (452-551 kbps)
            } else {
                match cfg.channel_mode {
                    ChannelMode::Mono => 0,
                    ChannelMode::DualChannel => 1,
                    ChannelMode::Stereo => 2,
                    ChannelMode::JointStereo => 3,
                }
            };
            let max_kbps = if is_xq || cm == 1 { 551 } else { 345 };
            let target_kbps: c_int = if cfg.bitrate_kbps >= 128 {
                cfg.bitrate_kbps.min(max_kbps) as c_int
            } else {
                max_kbps as c_int
            };
            let handle = unsafe { opena2dp_sbc_create(sf, cm, target_kbps) };
            if handle.is_null() {
                return Err("opena2dp_sbc_create returned null".into());
            }
            Ok(Self {
                handle,
                codec: cfg.codec,
                pcm_accum: Vec::with_capacity(SBC_FRAME_STEREO_SAMPLES * 4),
                frame_buf: Vec::with_capacity(1 + SBC_FRAMES_PER_RTP_PACKET * 160),
                frame_count: 0,
            })
        }
    }

    impl Drop for AospSbcEncoder {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { opena2dp_sbc_destroy(self.handle) };
            }
        }
    }

    impl AudioEncoder for AospSbcEncoder {
        fn backend_name(&self) -> &'static str {
            "AOSP embdrv/sbc (Apache-2.0)"
        }

        fn codec(&self) -> Codec {
            self.codec
        }

        fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
            let mut packets = Vec::new();
            self.encode_packets_i16(pcm, &mut packets)?;
            out.clear();
            if let Some(first) = packets.into_iter().next() {
                out.extend_from_slice(&first);
            }
            Ok(out.len())
        }

        fn encode_packets_i16(&mut self, pcm: &[i16], packets: &mut Vec<Vec<u8>>) -> Result<(), String> {
            self.pcm_accum.extend_from_slice(pcm);
            let step = SBC_FRAME_STEREO_SAMPLES * 2; // 128 stereo frames = 256 i16 samples
            let mut offset = 0;
            let mut tmp_frame = [0u8; SBC_MAX_FRAME_BYTES];

            while self.pcm_accum.len() - offset >= step {
                let mut owned = [0i16; SBC_FRAME_STEREO_SAMPLES * 2];
                owned.copy_from_slice(&self.pcm_accum[offset..offset + step]);
                let written = unsafe {
                    opena2dp_sbc_encode_frame(
                        self.handle,
                        owned.as_mut_ptr(),
                        tmp_frame.as_mut_ptr(),
                    )
                };
                if written <= 0 {
                    return Err(format!("opena2dp_sbc_encode_frame failed ({written})"));
                }
                if self.frame_count == 0 {
                    self.frame_buf.clear();
                    // Reserve 1-byte SBC Media Payload Header (F=0, S=0, L=0, num_frames in bits 0..3)
                    self.frame_buf.push(0);
                }
                self.frame_buf.extend_from_slice(&tmp_frame[..written as usize]);
                self.frame_count += 1;

                if (self.frame_count as usize) >= SBC_FRAMES_PER_RTP_PACKET || self.frame_buf.len() >= 580 {
                    self.frame_buf[0] = self.frame_count & 0x0F;
                    packets.push(self.frame_buf.clone());
                    self.frame_buf.clear();
                    self.frame_count = 0;
                }
                offset += step;
            }
            if offset > 0 {
                self.pcm_accum.drain(..offset);
            }
            Ok(())
        }
    }
}


// ---------------------------------------------------------------------------
// 5. Pure-Rust RFC 6716 Opus Encoder (BSD-3-Clause, Google A2DP Opus)
// ---------------------------------------------------------------------------
mod rusty_opus_enc {
    use super::*;
    use rusty_opus::{Application, OpusEncoder};

    const OPUS_SAMPLE_RATE: i32 = 48_000;
    const OPUS_FRAME_SAMPLES: usize = 960; // 20 ms @ 48 kHz

    pub struct RustyOpusEncoder {
        encoder: OpusEncoder,
        channels: usize,
        pending_f32: Vec<f32>,
    }

    impl RustyOpusEncoder {
        pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
            let channels: usize = match cfg.channel_mode {
                ChannelMode::Mono => 1,
                _ => 2,
            };
            let mut encoder = OpusEncoder::new(OPUS_SAMPLE_RATE, channels, Application::Audio)
                .map_err(|e| format!("rusty_opus OpusEncoder::new failed: {e:?}"))?;
            let bps = (cfg.bitrate_kbps.clamp(64, 510) * 1000) as i32;
            encoder.bitrate_bps = bps;
            Ok(Self {
                encoder,
                channels,
                pending_f32: Vec::with_capacity(OPUS_FRAME_SAMPLES * channels * 2),
            })
        }
    }

    impl AudioEncoder for RustyOpusEncoder {
        fn backend_name(&self) -> &'static str {
            "rusty-opus RFC 6716 (BSD-3-Clause)"
        }

        fn codec(&self) -> Codec {
            Codec::Opus
        }

        fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
            let mut pkts = Vec::new();
            self.encode_packets_i16(pcm, &mut pkts)?;
            out.clear();
            if let Some(first) = pkts.into_iter().next() {
                out.extend_from_slice(&first);
            }
            Ok(out.len())
        }

        fn encode_packets_i16(&mut self, pcm: &[i16], packets: &mut Vec<Vec<u8>>) -> Result<(), String> {
            if self.channels == 1 {
                for pair in pcm.chunks_exact(2) {
                    let mono = (pair[0] as f32 + pair[1] as f32) * (0.5 / 32768.0);
                    self.pending_f32.push(mono);
                }
            } else {
                for &s in pcm {
                    self.pending_f32.push(s as f32 * (1.0 / 32768.0));
                }
            }

            let frame_floats = OPUS_FRAME_SAMPLES * self.channels;
            let mut scratch = [0u8; 1500];
            while self.pending_f32.len() >= frame_floats {
                let len = self
                    .encoder
                    .encode(&self.pending_f32[..frame_floats], OPUS_FRAME_SAMPLES, &mut scratch)
                    .map_err(|e| format!("rusty_opus encode failed: {e:?}"))?;
                self.pending_f32.drain(..frame_floats);
                if len > 0 {
                    packets.push(scratch[..len].to_vec());
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Portable C99 AOSP LHDC v5 Encoder (Apache-2.0)
// ---------------------------------------------------------------------------
#[cfg(have_lhdcv5)]
mod lhdcv5_ffi {
    use super::*;
    use std::ffi::c_void;

    extern "C" {
        fn opena2dp_lhdcv5_create(
            sample_rate_hz: u32,
            bitrate_kbps: u32,
            mtu: u32,
            out_block_samples: *mut u32,
        ) -> *mut c_void;
        fn opena2dp_lhdcv5_encode(
            handle: *mut c_void,
            pcm_stereo: *const i16,
            block_samples: u32,
            out_buf: *mut u8,
            out_cap: u32,
            out_written: *mut u32,
            out_frames: *mut u32,
        ) -> i32;
        fn opena2dp_lhdcv5_destroy(handle: *mut c_void);
    }

    pub struct LhdcV5Encoder {
        handle: *mut c_void,
        block_samples: usize,
        pending_i16: Vec<i16>,
    }

    unsafe impl Send for LhdcV5Encoder {}

    impl Drop for LhdcV5Encoder {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { opena2dp_lhdcv5_destroy(self.handle) };
                self.handle = std::ptr::null_mut();
            }
        }
    }

    impl LhdcV5Encoder {
        pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
            let rate = match cfg.sample_rate {
                SamplingFrequency::Khz44_1 => 44_100,
                SamplingFrequency::Khz96 => 96_000,
                _ => 48_000,
            };
            let mut block_samples: u32 = 0;
            let handle = unsafe {
                opena2dp_lhdcv5_create(rate, cfg.bitrate_kbps, 660, &mut block_samples)
            };
            if handle.is_null() || block_samples == 0 {
                return Err(format!(
                    "opena2dp_lhdcv5_create failed (rate={rate}, bitrate={} kbps)",
                    cfg.bitrate_kbps
                ));
            }
            Ok(Self {
                handle,
                block_samples: block_samples as usize,
                pending_i16: Vec::with_capacity(block_samples as usize * 4),
            })
        }
    }

    impl AudioEncoder for LhdcV5Encoder {
        fn backend_name(&self) -> &'static str {
            "AOSP LHDC v5 C99 (Apache-2.0)"
        }

        fn codec(&self) -> Codec {
            Codec::LHDC
        }

        fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
            let mut pkts = Vec::new();
            self.encode_packets_i16(pcm, &mut pkts)?;
            out.clear();
            if let Some(first) = pkts.into_iter().next() {
                out.extend_from_slice(&first);
            }
            Ok(out.len())
        }

        fn encode_packets_i16(&mut self, pcm: &[i16], packets: &mut Vec<Vec<u8>>) -> Result<(), String> {
            self.pending_i16.extend_from_slice(pcm);
            let frame_i16 = self.block_samples * 2;
            let mut out_buf = [0u8; 4096];

            while self.pending_i16.len() >= frame_i16 {
                let mut written: u32 = 0;
                let mut frames: u32 = 0;
                let rc = unsafe {
                    opena2dp_lhdcv5_encode(
                        self.handle,
                        self.pending_i16.as_ptr(),
                        self.block_samples as u32,
                        out_buf.as_mut_ptr(),
                        out_buf.len() as u32,
                        &mut written,
                        &mut frames,
                    )
                };
                self.pending_i16.drain(..frame_i16);
                if rc < 0 {
                    return Err(format!("opena2dp_lhdcv5_encode failed with code {rc}"));
                }
                if written > 0 {
                    packets.push(out_buf[..written as usize].to_vec());
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Fallback stub encoder (keeps builds clean before C libraries are fetched)
// ---------------------------------------------------------------------------
struct StubEncoder {
    cfg: EncoderConfig,
}

impl AudioEncoder for StubEncoder {
    fn backend_name(&self) -> &'static str {
        "stub (not linked yet)"
    }

    fn codec(&self) -> Codec {
        self.cfg.codec
    }

    fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
        let frames = pcm.len() / 2;
        let est_bytes = ((frames as u64 * self.cfg.bitrate_kbps as u64 * 1000)
            / (self.cfg.sample_rate.hz() as u64 * 8))
            .max(16) as usize;
        out.resize(est_bytes, 0xA5);
        Ok(est_bytes)
    }
}

pub fn create_encoder(cfg: EncoderConfig) -> Result<Box<dyn AudioEncoder>, String> {
    match cfg.codec {
        #[cfg(have_aosp_aptx)]
        Codec::AptX | Codec::AptXll => return Ok(Box::new(aosp_aptx_ffi::AospAptxEncoder::new()?)),
        #[cfg(have_aosp_aptxhd)]
        Codec::AptXhd => return Ok(Box::new(aosp_aptxhd_ffi::AospAptxHdEncoder::new()?)),
        #[cfg(have_ldac)]
        Codec::LDAC => return Ok(Box::new(libldac_ffi::LibLdacEncoder::new(&cfg)?)),
        #[cfg(have_aosp_sbc)]
        Codec::SBC | Codec::SbcXq => return Ok(Box::new(aosp_sbc_ffi::AospSbcEncoder::new(&cfg)?)),
        Codec::Opus => return Ok(Box::new(rusty_opus_enc::RustyOpusEncoder::new(&cfg)?)),
        #[cfg(have_lhdcv5)]
        Codec::LHDC => return Ok(Box::new(lhdcv5_ffi::LhdcV5Encoder::new(&cfg)?)),
        _ => {}
    }

    Ok(Box::new(StubEncoder { cfg }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_aptx_hd_48khz_block() {
        let mut enc = create_encoder(EncoderConfig {
            codec: Codec::AptXhd,
            sample_rate: SamplingFrequency::Khz48,
            channel_mode: ChannelMode::Stereo,
            bitrate_kbps: 576,
        })
        .unwrap();
        let pcm = vec![1024i16; 256];
        let mut out = Vec::new();
        let written = enc.encode_pcm_i16(&pcm, &mut out).unwrap();
        assert!(written > 0);
        if cfg!(have_aosp_aptxhd) {
            assert_eq!(written, 32 * 6);
            // Bit-exact golden reference verified against FFmpeg aptx_hd encoder for [1024i16; 256]
            let expected_head: [u8; 24] = [
                0x73, 0xbe, 0xff, 0x73, 0xbe, 0xff, 0xf8, 0x00, 0x00, 0xf8, 0x00, 0x00,
                0x00, 0x7f, 0xff, 0x00, 0x7f, 0xff, 0x08, 0x7f, 0xff, 0x08, 0x7f, 0xff,
            ];
            let expected_tail: [u8; 24] = [
                0xf8, 0x00, 0x10, 0xff, 0xfe, 0x11, 0xf0, 0x7e, 0x06, 0x07, 0xfe, 0x06,
                0x0f, 0x81, 0xfa, 0xff, 0x81, 0xfa, 0xf0, 0x00, 0x0b, 0xff, 0x80, 0x0c,
            ];
            assert_eq!(&out[..24], &expected_head, "aptX HD header bytes must match FFmpeg golden reference");
            assert_eq!(&out[168..192], &expected_tail, "aptX HD tail bytes must match FFmpeg golden reference");
        }
    }

    #[test]
    fn encodes_aptx_classic_48khz_block() {
        let mut enc = create_encoder(EncoderConfig {
            codec: Codec::AptX,
            sample_rate: SamplingFrequency::Khz48,
            channel_mode: ChannelMode::Stereo,
            bitrate_kbps: 384,
        })
        .unwrap();
        let pcm = vec![1024i16; 256];
        let mut out = Vec::new();
        let written = enc.encode_pcm_i16(&pcm, &mut out).unwrap();
        assert!(written > 0);
        if cfg!(have_aosp_aptx) {
            assert_eq!(written, 32 * 4);
        }
    }

    #[test]
    fn encodes_ldac_48khz_stream() {
        let mut enc = create_encoder(EncoderConfig {
            codec: Codec::LDAC,
            sample_rate: SamplingFrequency::Khz48,
            channel_mode: ChannelMode::Stereo,
            bitrate_kbps: 990,
        })
        .unwrap();
        let pcm = vec![1024i16; 2048];
        let mut packets = Vec::new();
        enc.encode_packets_i16(&pcm, &mut packets).unwrap();
        assert!(!packets.is_empty());
        if cfg!(have_ldac) {
            assert!(packets[0].len() > 1);
            assert!((packets[0][0] & 0x0F) > 0);
        }
    }

    #[test]
    fn encodes_sbc_48khz_stream() {
        let mut enc = create_encoder(EncoderConfig {
            codec: Codec::SBC,
            sample_rate: SamplingFrequency::Khz48,
            channel_mode: ChannelMode::JointStereo,
            bitrate_kbps: 345,
        })
        .unwrap();
        let pcm = vec![1024i16; 2048]; // 1024 stereo frames (8 SBC frames -> at least 1 RTP packet of 5 frames)
        let mut packets = Vec::new();
        enc.encode_packets_i16(&pcm, &mut packets).unwrap();
        assert!(!packets.is_empty());
        if cfg!(have_aosp_sbc) {
            assert_eq!(packets[0][0] & 0x0F, 5);
            assert_eq!(packets[0][1], 0x9C); // SBC syncword 0x9C
            assert!(
                packets[0].len() >= 500,
                "expected full-bitrate SBC packet (~596 B for 5 frames @ bitpool 53), got {} B",
                packets[0].len()
            );
        }
    }

    #[test]
    fn encodes_opus_48khz_stream() {
        let mut enc = create_encoder(EncoderConfig {
            codec: Codec::Opus,
            sample_rate: SamplingFrequency::Khz48,
            channel_mode: ChannelMode::Stereo,
            bitrate_kbps: 256,
        })
        .unwrap();
        let pcm = vec![1024i16; 960 * 2]; // 20 ms stereo @ 48 kHz
        let mut packets = Vec::new();
        enc.encode_packets_i16(&pcm, &mut packets).unwrap();
        assert_eq!(packets.len(), 1);
        assert!(packets[0].len() > 10);
    }

    #[test]
    fn encodes_lhdcv5_48khz_stream() {
        let mut enc = create_encoder(EncoderConfig {
            codec: Codec::LHDC,
            sample_rate: SamplingFrequency::Khz48,
            channel_mode: ChannelMode::Stereo,
            bitrate_kbps: 400,
        })
        .unwrap();
        let pcm = vec![1024i16; 240 * 2 * 8]; // 40 ms stereo @ 48 kHz
        let mut packets = Vec::new();
        enc.encode_packets_i16(&pcm, &mut packets).unwrap();
        assert!(!packets.is_empty());
    }
}
