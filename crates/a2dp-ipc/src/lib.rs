use serde::{Deserialize, Serialize};

pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\OpenA2dpService";
pub const DEFAULT_TCP_FALLBACK: &str = "127.0.0.1:47221";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Codec {
    SBC,
    #[serde(rename = "SBC XQ")]
    SbcXq,
    AAC,
    #[serde(rename = "aptX")]
    AptX,
    #[serde(rename = "aptX LL")]
    AptXll,
    #[serde(rename = "aptX HD")]
    AptXhd,
    LDAC,
    #[serde(rename = "LHDC v5")]
    LHDC,
    Opus,
}

impl Codec {
    pub fn display_name(&self) -> &'static str {
        match self {
            Codec::SBC => "SBC",
            Codec::SbcXq => "SBC XQ",
            Codec::AAC => "AAC",
            Codec::AptX => "aptX",
            Codec::AptXll => "aptX LL",
            Codec::AptXhd => "aptX HD",
            Codec::LDAC => "LDAC",
            Codec::LHDC => "LHDC v5",
            Codec::Opus => "Opus",
        }
    }

    pub fn badge(&self) -> &'static str {
        match self {
            Codec::SBC => "SB",
            Codec::SbcXq => "XQ",
            Codec::AAC => "AA",
            Codec::AptX | Codec::AptXhd => "AP",
            Codec::AptXll => "LL",
            Codec::LDAC => "LD",
            Codec::LHDC => "LH",
            Codec::Opus => "OP",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Codec::SBC => "Universal Bluetooth audio",
            Codec::SbcXq => "Dual-Channel 551 kbps SBC (Experimental)",
            Codec::AAC => "Balanced quality and compatibility",
            Codec::AptX => "Reliable low-latency audio",
            Codec::AptXll => "Ultra-low latency aptX (Experimental)",
            Codec::AptXhd => "Rich, detailed Bluetooth audio",
            Codec::LDAC => "High-resolution wireless audio",
            Codec::LHDC => "Savitech Hi-Res up to 192 kHz (Experimental)",
            Codec::Opus => "Open-source A2DP Opus (Experimental)",
        }
    }

    pub fn is_experimental(&self) -> bool {
        matches!(self, Codec::SbcXq | Codec::AptXll | Codec::LHDC | Codec::Opus)
    }

    pub fn max_bitrate_kbps(&self) -> u32 {
        match self {
            Codec::SBC => 328,
            Codec::SbcXq => 551,
            Codec::AAC => 320,
            Codec::AptX => 352,
            Codec::AptXll => 352,
            Codec::AptXhd => 576,
            Codec::LDAC => 990,
            Codec::LHDC => 1000,
            Codec::Opus => 512,
        }
    }

    pub fn supported_frequencies(&self) -> &'static [SamplingFrequency] {
        match self {
            Codec::SBC => &[
                SamplingFrequency::Khz16,
                SamplingFrequency::Khz32,
                SamplingFrequency::Khz44_1,
                SamplingFrequency::Khz48,
            ],
            Codec::SbcXq | Codec::AAC | Codec::AptX | Codec::AptXll | Codec::AptXhd => {
                &[SamplingFrequency::Khz44_1, SamplingFrequency::Khz48]
            }
            Codec::LDAC | Codec::LHDC => &[
                SamplingFrequency::Khz44_1,
                SamplingFrequency::Khz48,
                SamplingFrequency::Khz88_2,
                SamplingFrequency::Khz96,
            ],
            Codec::Opus => &[SamplingFrequency::Khz48],
        }
    }

    pub fn supported_channel_modes(&self) -> &'static [ChannelMode] {
        match self {
            Codec::SBC => &[
                ChannelMode::JointStereo,
                ChannelMode::Stereo,
                ChannelMode::DualChannel,
                ChannelMode::Mono,
            ],
            Codec::SbcXq => &[ChannelMode::DualChannel],
            Codec::AAC | Codec::AptX | Codec::AptXll | Codec::AptXhd | Codec::LHDC | Codec::Opus => {
                &[ChannelMode::Stereo, ChannelMode::Mono]
            }
            Codec::LDAC => &[
                ChannelMode::Stereo,
                ChannelMode::DualChannel,
                ChannelMode::Mono,
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SamplingFrequency {
    #[serde(rename = "16")]
    Khz16,
    #[serde(rename = "32")]
    Khz32,
    #[serde(rename = "44.1")]
    Khz44_1,
    #[serde(rename = "48")]
    Khz48,
    #[serde(rename = "88.2")]
    Khz88_2,
    #[serde(rename = "96")]
    Khz96,
}

impl SamplingFrequency {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Khz16 => "16 kHz",
            Self::Khz32 => "32 kHz",
            Self::Khz44_1 => "44.1 kHz",
            Self::Khz48 => "48 kHz",
            Self::Khz88_2 => "88.2 kHz",
            Self::Khz96 => "96 kHz",
        }
    }

    pub fn hz(&self) -> u32 {
        match self {
            Self::Khz16 => 16_000,
            Self::Khz32 => 32_000,
            Self::Khz44_1 => 44_100,
            Self::Khz48 => 48_000,
            Self::Khz88_2 => 88_200,
            Self::Khz96 => 96_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelMode {
    #[serde(rename = "joint")]
    JointStereo,
    #[serde(rename = "stereo")]
    Stereo,
    #[serde(rename = "dual")]
    DualChannel,
    #[serde(rename = "mono")]
    Mono,
}

impl ChannelMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::JointStereo => "Joint Stereo",
            Self::Stereo => "Stereo",
            Self::DualChannel => "Dual Channel",
            Self::Mono => "Mono",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub address: String,
    pub connected: bool,
    pub driver_active: bool,
    pub codec: Codec,
    pub channel_mode: ChannelMode,
    pub sampling_frequency: SamplingFrequency,
    pub bitrate_kbps: u32,
    pub latency_ms: u32,
    pub connection_quality: u8,
    pub sco_active: bool,
    pub adaptive_bitrate: bool,
    pub supports: Vec<Codec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplySettingsRequest {
    pub address: String,
    pub codec: Codec,
    pub channel_mode: ChannelMode,
    pub sampling_frequency: SamplingFrequency,
    pub bitrate_kbps: u32,
    pub adaptive_bitrate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetStatus,
    ListDevices,
    ApplySettings(ApplySettingsRequest),
    RunDiagnostics { address: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    ServiceStatus {
        running: bool,
        driver_connected: bool,
        mock_mode: bool,
    },
    Devices {
        devices: Vec<DeviceInfo>,
    },
    Applied {
        message: String,
        reconfigured_live: bool,
    },
    Diagnostics {
        summary: String,
    },
    Error {
        message: String,
    },
}
