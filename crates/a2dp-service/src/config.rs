//! Persistent per-device codec profile & capabilities cache (%APPDATA%\OpenA2DP\profiles.json).

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use a2dp_ipc::{ApplySettingsRequest, ChannelMode, Codec, SamplingFrequency};
use serde::{Deserialize, Serialize};
use tracing::warn;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedProfile {
    #[serde(default)]
    pub name: String,
    pub codec: Codec,
    pub channel_mode: ChannelMode,
    pub sampling_frequency: SamplingFrequency,
    pub bitrate_kbps: u32,
    pub adaptive_bitrate: bool,
    #[serde(default)]
    pub supports: Vec<Codec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServiceConfig {
    pub last_active_address: Option<String>,
    pub profiles: HashMap<String, SavedProfile>,
}

impl ServiceConfig {
    fn config_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("OpenA2DP").join("profiles.json");
        }
        PathBuf::from("open-a2dp-profiles.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str(&raw) {
            Ok(cfg) => cfg,
            Err(e) => {
                warn!("Failed to parse {}: {e}", path.display());
                Self::default()
            }
        }
    }

    fn flush(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                if let Err(e) = fs::write(&path, json) {
                    warn!("Failed to write {}: {e}", path.display());
                }
            }
            Err(e) => warn!("Failed to serialize config: {e}"),
        }
    }

    /// Saves discovered capabilities and default codec when headphones connect,
    /// preserving any previously chosen codec if still supported.
    pub fn record_discovered(
        &mut self,
        address: &str,
        name: &str,
        supports: &[Codec],
        chosen_codec: Codec,
        channel_mode: ChannelMode,
        sampling_frequency: SamplingFrequency,
        bitrate_kbps: u32,
        adaptive_bitrate: bool,
    ) {
        let key = address.to_lowercase();
        let entry = self.profiles.entry(key).or_insert_with(|| SavedProfile {
            name: name.to_string(),
            codec: chosen_codec,
            channel_mode,
            sampling_frequency,
            bitrate_kbps,
            adaptive_bitrate,
            supports: supports.to_vec(),
        });
        if !name.is_empty() {
            entry.name = name.to_string();
        }
        if !supports.is_empty() {
            entry.supports = supports.to_vec();
        }
        if !entry.supports.is_empty() && !entry.supports.contains(&entry.codec) {
            entry.codec = chosen_codec;
            entry.bitrate_kbps = bitrate_kbps;
        }
        self.flush();
    }

    pub fn save_profile(
        &mut self,
        req: &ApplySettingsRequest,
        name: &str,
        supports: &[Codec],
        effective_bitrate: u32,
    ) {
        let key = req.address.to_lowercase();
        self.last_active_address = Some(key.clone());
        let existing_supports = self
            .profiles
            .get(&key)
            .map(|p| p.supports.clone())
            .unwrap_or_default();
        let merged_supports = if supports.len() > 1 || existing_supports.is_empty() {
            supports.to_vec()
        } else {
            existing_supports
        };

        self.profiles.insert(
            key,
            SavedProfile {
                name: name.to_string(),
                codec: req.codec,
                channel_mode: req.channel_mode,
                sampling_frequency: req.sampling_frequency,
                bitrate_kbps: effective_bitrate,
                adaptive_bitrate: req.adaptive_bitrate,
                supports: merged_supports,
            },
        );
        self.flush();
    }

    pub fn get_profile(&self, address: &str) -> Option<&SavedProfile> {
        self.profiles.get(&address.to_lowercase())
    }
}
