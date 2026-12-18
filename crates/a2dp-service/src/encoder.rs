//! Codec encoder abstraction. Plug AOSP libaptx/libaptxhd, libldac, libsbc, or Windows MFT AAC here.

use a2dp_ipc::{ChannelMode, Codec, SamplingFrequency};

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub codec: Codec,
    pub sample_rate: SamplingFrequency,
    pub channel_mode: ChannelMode,
    pub bitrate_kbps: u32,
}

pub trait AudioEncoder: Send {
    fn codec(&self) -> Codec;
    /// Encodes interleaved PCM (i16 or i32 depending on bit depth) into A2DP media payload bytes.
    fn encode_pcm_i16(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String>;
    fn update_bitrate(&mut self, _bitrate_kbps: u32) {}
}

/// Placeholder pass-through encoder for initial L2CAP/pipeline testing before linking native C libs.
pub struct NullEncoder {
    codec: Codec,
}

impl NullEncoder {
    pub fn new(codec: Codec) -> Self {
        Self { codec }
    }
}

impl AudioEncoder for NullEncoder {
    fn codec(&self) -> Codec {
        self.codec
    }

    fn encode_pcm_i16(&mut self, _pcm: &[i16], out: &mut Vec<u8>) -> Result<usize, String> {
        out.clear();
        Ok(0)
    }
}

pub fn create_encoder(cfg: &EncoderConfig) -> Box<dyn AudioEncoder> {
    // TODO: Wire up FFI bindings:
    // - Codec::SBC    -> libsbc / pure-Rust SBC
    // - Codec::AptX   -> AOSP libaptx (Apache 2.0)
    // - Codec::AptXhd -> AOSP libaptxhd (Apache 2.0)
    // - Codec::LDAC   -> AOSP libldac / ldacBT (Apache 2.0)
    // - Codec::AAC    -> Windows Media Foundation AAC MFT
    Box::new(NullEncoder::new(cfg.codec))
}
