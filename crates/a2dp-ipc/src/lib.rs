use serde::{Deserialize, Serialize};

pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\OpenA2dpService";
pub const DEFAULT_TCP_FALLBACK: &str = "127.0.0.1:47221";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Codec {
    SBC,
    AAC,
    #[serde(rename = "aptX")]
    AptX,
    #[serde(rename = "aptX HD")]
    AptXhd,
    LDAC,
}

impl Codec {
    pub fn display_name(&self) -> &'static str {
        match self {
            Codec::SBC => "SBC",
            Codec::AAC => "AAC",
            Codec::AptX => "aptX",
            Codec::AptXhd => "aptX HD",
            Codec::LDAC => "LDAC",
        }
    }

    pub fn badge(&self) -> &'static str {
        match self {
            Codec::SBC => "SB",
            Codec::AAC => "AA",
            Codec::AptX | Codec::AptXhd => "AP",
            Codec::LDAC => "LD",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Codec::SBC => "Universal Bluetooth audio",
            Codec::AAC => "Balanced quality and compatibility",
            Codec::AptX => "Reliable low-latency audio",
            Codec::AptXhd => "Rich, detailed Bluetooth audio",
            Codec::LDAC => "High-resolution wireless audio",
        }
    }

    pub fn max_bitrate_kbps(&self) -> u32 {
        match self {
            Codec::SBC => 328,
            Codec::AAC => 320,
            Codec::AptX => 352,
            Codec::AptXhd => 576,
            Codec::LDAC => 990,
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
            Codec::AAC | Codec::AptX | Codec::AptXhd => {
                &[SamplingFrequency::Khz44_1, SamplingFrequency::Khz48]
            }
            Codec::LDAC => &[
                SamplingFrequency::Khz44_1,
                SamplingFrequency::Khz48,
                SamplingFrequency::Khz88_2,
                SamplingFrequency::Khz96,
            ],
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
            Codec::AAC | Codec::AptX | Codec::AptXhd => &[ChannelMode::Stereo, ChannelMode::Mono],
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
