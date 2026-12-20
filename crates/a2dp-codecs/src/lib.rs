//! Native 100% Apache-2.0 A2DP audio codec encoders:
//! - Qualcomm AOSP `encoder_for_aptx` (aptX)
//! - Qualcomm AOSP `encoder_for_aptxhd` (aptX HD)
//! - Sony / AOSP `libldac` (LDAC)
//! - AOSP `embdrv/sbc` (SBC universal fallback)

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
        Codec::AptX => cfg!(have_aosp_aptx),
        Codec::AptXhd => cfg!(have_aosp_aptxhd),
        Codec::LDAC => cfg!(have_ldac),
        Codec::SBC => cfg!(have_aosp_sbc),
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

            Ok(Self {
                handle,
                pcm_accum: Vec::with_capacity(LDACBT_ENC_LSU * 4),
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
            let step = LDACBT_ENC_LSU * 2;
            let mut offset = 0;
            while self.pcm_accum.len() - offset >= step {
                let block = &self.pcm_accum[offset..offset + step];
                let mut owned = [0i16; LDACBT_ENC_LSU * 2];
                owned.copy_from_slice(block);
                if let Some(pkt) = self.encode_lsu_block(&owned)? {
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
        pcm_accum: Vec<i16>,
        frame_buf: Vec<u8>,
        frame_count: u8,
    }

    unsafe impl Send for AospSbcEncoder {}

    impl AospSbcEncoder {
        pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
            let sf = cfg.sample_rate.hz() as c_int;
            let cm = match cfg.channel_mode {
                ChannelMode::Mono => 0,
                ChannelMode::DualChannel => 1,
                ChannelMode::Stereo => 2,
                ChannelMode::JointStereo => 3,
            };
            // Pass target bitrate in kbps (SBC_Encoder_Init computes s16BitPool from u16BitRate; 345 kbps -> bitpool 53 @ 48 kHz)
            let target_kbps: c_int = if cfg.bitrate_kbps >= 128 {
                cfg.bitrate_kbps.min(345) as c_int
            } else {
                345
            };
            let handle = unsafe { opena2dp_sbc_create(sf, cm, target_kbps) };
            if handle.is_null() {
                return Err("opena2dp_sbc_create returned null".into());
            }
            Ok(Self {
                handle,
                pcm_accum: Vec::with_capacity(SBC_FRAME_STEREO_SAMPLES * 4),
                frame_buf: Vec::with_capacity(1 + SBC_FRAMES_PER_RTP_PACKET * 128),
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
            Codec::SBC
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
        Codec::AptX => return Ok(Box::new(aosp_aptx_ffi::AospAptxEncoder::new()?)),
        #[cfg(have_aosp_aptxhd)]
        Codec::AptXhd => return Ok(Box::new(aosp_aptxhd_ffi::AospAptxHdEncoder::new()?)),
        #[cfg(have_ldac)]
        Codec::LDAC => return Ok(Box::new(libldac_ffi::LibLdacEncoder::new(&cfg)?)),
        #[cfg(have_aosp_sbc)]
        Codec::SBC => return Ok(Box::new(aosp_sbc_ffi::AospSbcEncoder::new(&cfg)?)),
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
}
