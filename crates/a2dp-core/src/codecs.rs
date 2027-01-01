//! Bluetooth A2DP Media Codec Information Elements (CIE) for:
//! SBC, SBC XQ (Dual Channel), AAC, aptX, aptX LL, aptX HD, LDAC, LHDC v5, and Opus.

use a2dp_ipc::{ChannelMode, Codec, SamplingFrequency};

pub const CODEC_TYPE_SBC: u8 = 0x00;
pub const CODEC_TYPE_AAC: u8 = 0x02;
pub const CODEC_TYPE_VENDOR: u8 = 0xFF;

pub const VENDOR_ID_APTX: u32 = 0x0000_004F;
pub const CODEC_ID_APTX: u16 = 0x0001;

pub const VENDOR_ID_APTX_LL: u32 = 0x0000_000A;
pub const CODEC_ID_APTX_LL: u16 = 0x0002;

pub const VENDOR_ID_APTX_HD: u32 = 0x0000_00D7;
pub const CODEC_ID_APTX_HD: u16 = 0x0024;

pub const VENDOR_ID_LDAC: u32 = 0x0000_012D;
pub const CODEC_ID_LDAC: u16 = 0x00AA;

pub const VENDOR_ID_LHDC_V5: u32 = 0x0000_053A;
pub const CODEC_ID_LHDC_V5: u16 = 0x4C35;

pub const VENDOR_ID_GOOGLE_OPUS: u32 = 0x0000_00E0;
pub const CODEC_ID_OPUS: u16 = 0x0001;

pub fn identify_codec(media_codec_payload: &[u8]) -> Option<Codec> {
    if media_codec_payload.len() < 2 {
        return None;
    }
    if (media_codec_payload[0] >> 4) != 0x00 {
        return None;
    }
    match media_codec_payload[1] {
        CODEC_TYPE_SBC => Some(Codec::SBC),
        CODEC_TYPE_AAC => Some(Codec::AAC),
        CODEC_TYPE_VENDOR if media_codec_payload.len() >= 8 => {
            let vendor_id = u32::from_le_bytes([
                media_codec_payload[2],
                media_codec_payload[3],
                media_codec_payload[4],
                media_codec_payload[5],
            ]);
            let codec_id = u16::from_le_bytes([media_codec_payload[6], media_codec_payload[7]]);
            match (vendor_id, codec_id) {
                (VENDOR_ID_APTX, CODEC_ID_APTX) => Some(Codec::AptX),
                (VENDOR_ID_APTX_LL, CODEC_ID_APTX_LL) => Some(Codec::AptXll),
                (VENDOR_ID_APTX_HD, CODEC_ID_APTX_HD) => Some(Codec::AptXhd),
                (VENDOR_ID_LDAC, CODEC_ID_LDAC) => Some(Codec::LDAC),
                (VENDOR_ID_LHDC_V5, CODEC_ID_LHDC_V5) => Some(Codec::LHDC),
                (VENDOR_ID_GOOGLE_OPUS, CODEC_ID_OPUS) => Some(Codec::Opus),
                _ => None,
            }
        }
        _ => None,
    }
}

pub fn build_codec_cie(
    codec: Codec,
    freq: SamplingFrequency,
    ch: ChannelMode,
    bitrate_kbps: u32,
) -> Vec<u8> {
    match codec {
        Codec::SBC => {
            let freq_bit = match freq {
                SamplingFrequency::Khz16 => 0x80,
                SamplingFrequency::Khz32 => 0x40,
                SamplingFrequency::Khz44_1 => 0x20,
                _ => 0x10,
            };
            let ch_bit = match ch {
                ChannelMode::Mono => 0x08,
                ChannelMode::DualChannel => 0x04,
                ChannelMode::Stereo => 0x02,
                ChannelMode::JointStereo => 0x01,
            };
            vec![0x00, CODEC_TYPE_SBC, freq_bit | ch_bit, 0x15, 2, 53]
        }
        Codec::SbcXq => {
            // SBC XQ uses standard A2DP SBC SEID configured in Dual Channel (0x04) with 16 blocks, 8 subbands, Loudness, bitpool 2..53
            let freq_bit = if freq == SamplingFrequency::Khz44_1 { 0x20 } else { 0x10 };
            vec![0x00, CODEC_TYPE_SBC, freq_bit | 0x04, 0x15, 2, 53]
        }
        Codec::AAC => {
            let bps = bitrate_kbps.saturating_mul(1000).min(0x7F_FFFF);
            let (f1, f2) = match freq {
                SamplingFrequency::Khz44_1 => (0x01u8, 0x00u8),
                _ => (0x00u8, 0x80u8),
            };
            let ch_bits = match ch {
                ChannelMode::Mono => 0x08u8,
                _ => 0x04u8,
            };
            vec![
                0x00,
                CODEC_TYPE_AAC,
                0x80,
                f1,
                f2 | ch_bits,
                0x80 | ((bps >> 16) as u8 & 0x7F),
                ((bps >> 8) & 0xFF) as u8,
                (bps & 0xFF) as u8,
            ]
        }
        Codec::AptX => {
            let freq_bit = if freq == SamplingFrequency::Khz44_1 { 0x20 } else { 0x10 };
            let ch_bit = if ch == ChannelMode::Mono { 0x08 } else { 0x02 };
            let mut out = vec![0x00, CODEC_TYPE_VENDOR];
            out.extend_from_slice(&VENDOR_ID_APTX.to_le_bytes());
            out.extend_from_slice(&CODEC_ID_APTX.to_le_bytes());
            out.push(freq_bit | ch_bit);
            out
        }
        Codec::AptXll => {
            let freq_bit = if freq == SamplingFrequency::Khz44_1 { 0x20 } else { 0x10 };
            let ch_bit = if ch == ChannelMode::Mono { 0x08 } else { 0x02 };
            let mut out = vec![0x00, CODEC_TYPE_VENDOR];
            out.extend_from_slice(&VENDOR_ID_APTX_LL.to_le_bytes());
            out.extend_from_slice(&CODEC_ID_APTX_LL.to_le_bytes());
            out.push(freq_bit | ch_bit);
            out.push(0x00); // default aptX LL legacy caps
            out
        }
        Codec::AptXhd => {
            let freq_bit = if freq == SamplingFrequency::Khz44_1 { 0x20 } else { 0x10 };
            let ch_bit = if ch == ChannelMode::Mono { 0x08 } else { 0x02 };
            let mut out = vec![0x00, CODEC_TYPE_VENDOR];
            out.extend_from_slice(&VENDOR_ID_APTX_HD.to_le_bytes());
            out.extend_from_slice(&CODEC_ID_APTX_HD.to_le_bytes());
            out.push(freq_bit | ch_bit);
            out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
            out
        }
        Codec::LDAC => {
            let freq_bit = match freq {
                SamplingFrequency::Khz44_1 => 0x20,
                SamplingFrequency::Khz48 => 0x10,
                SamplingFrequency::Khz88_2 => 0x08,
                _ => 0x04,
            };
            let ch_bit = match ch {
                ChannelMode::Mono => 0x04,
                ChannelMode::DualChannel => 0x02,
                _ => 0x01,
            };
            let mut out = vec![0x00, CODEC_TYPE_VENDOR];
            out.extend_from_slice(&VENDOR_ID_LDAC.to_le_bytes());
            out.extend_from_slice(&CODEC_ID_LDAC.to_le_bytes());
            out.push(freq_bit);
            out.push(ch_bit);
            out
        }
        Codec::LHDC => {
            // Savitech LHDC v5 CIE (experimental): 44.1/48/96 kHz, 16-bit, 5 ms frame, v1
            let freq_bit = match freq {
                SamplingFrequency::Khz44_1 => 0x20,
                SamplingFrequency::Khz96 => 0x04,
                _ => 0x10, // 48 kHz
            };
            let mut out = vec![0x00, CODEC_TYPE_VENDOR];
            out.extend_from_slice(&VENDOR_ID_LHDC_V5.to_le_bytes());
            out.extend_from_slice(&CODEC_ID_LHDC_V5.to_le_bytes());
            out.push(freq_bit);
            out.push(0x14); // 16-bit depth + max bitrate auto/1000 kbps
            out.push(0x11); // 5 ms frame + LHDC v5 version 1
            out.push(0x00);
            out.push(0x00);
            out
        }
        Codec::Opus => {
            // Google A2DP Opus CIE (experimental): 48 kHz (0x80) | 20 ms frame (0x08) | Stereo (0x02) / Mono (0x01)
            let ch_bit = if ch == ChannelMode::Mono { 0x01 } else { 0x02 };
            let mut out = vec![0x00, CODEC_TYPE_VENDOR];
            out.extend_from_slice(&VENDOR_ID_GOOGLE_OPUS.to_le_bytes());
            out.extend_from_slice(&CODEC_ID_OPUS.to_le_bytes());
            out.push(0x80 | 0x08 | ch_bit);
            out
        }
    }
}
