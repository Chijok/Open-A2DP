//! Real AVDTP 1.3 signaling session over OpenA2dp.sys L2CAP channels.

use std::collections::HashMap;
use std::sync::Arc;

use a2dp_core::avdtp::{
    build_discover_cmd, build_get_all_capabilities_cmd, build_set_configuration_cmd,
    build_simple_seid_cmd, parse_discover_response, MessageType, SignalId, L2CAP_PSM_AVDTP,
};
use a2dp_core::codecs::{build_codec_cie, identify_codec};
use a2dp_ipc::{ChannelMode, Codec, SamplingFrequency};
use tracing::{info, warn};

use crate::ioctl::KernelDriverHandle;

const LOCAL_INT_SEID: u8 = 1;
const SIGNAL_TIMEOUT_MS: u32 = 2500;

pub struct AvdtpSession {
    driver: Arc<KernelDriverHandle>,
    bt_address: u64,
    signaling_handle: Option<u64>,
    media_handle: Option<u64>,
    active_acp_seid: Option<u8>,
    tx_label: u8,
    codec_seids: HashMap<Codec, u8>,
}

impl Drop for AvdtpSession {
    fn drop(&mut self) {
        if let Some(h) = self.media_handle.take() {
            let _ = self.driver.close_l2cap(h);
        }
        if let Some(h) = self.signaling_handle.take() {
            let _ = self.driver.close_l2cap(h);
        }
    }
}

impl AvdtpSession {
    pub fn connect(driver: KernelDriverHandle, bt_address: u64) -> Result<Self, String> {
        let driver = Arc::new(driver);
        let sig = driver.open_l2cap(bt_address, L2CAP_PSM_AVDTP, 672)?;
        let sig_handle = sig.channel_handle;
        let out_mtu = sig.negotiated_out_mtu;
        info!(
            "Opened AVDTP signaling L2CAP channel (handle=0x{:X}, out_mtu={})",
            sig_handle, out_mtu
        );

        let mut session = Self {
            driver,
            bt_address,
            signaling_handle: Some(sig_handle),
            media_handle: None,
            active_acp_seid: None,
            tx_label: 1,
            codec_seids: HashMap::new(),
        };
        session.discover_capabilities()?;
        Ok(session)
    }

    fn next_tx(&mut self) -> u8 {
        let cur = self.tx_label;
        self.tx_label = (self.tx_label + 1) & 0x0F;
        cur
    }

    fn transact(&mut self, cmd: &[u8]) -> Result<Vec<u8>, String> {
        let handle = self
            .signaling_handle
            .ok_or_else(|| "AVDTP signaling channel is not open".to_string())?;
        let expected_tx = cmd.first().map(|b| b >> 4).unwrap_or(0);
        self.driver.send_l2cap(handle, cmd)?;

        for _ in 0..8 {
            let resp = self.driver.recv_l2cap(handle, SIGNAL_TIMEOUT_MS)?;
            if resp.len() < 2 {
                return Err(format!("AVDTP response too short ({} bytes)", resp.len()));
            }
            let msg_type = resp[0] & 0x03;
            if msg_type == MessageType::Command as u8 {
                // Incoming command from headset (e.g., AVDTP_DELAYREPORT 0x0D) — ACK immediately!
                let ack = [(resp[0] & 0xF0) | (MessageType::ResponseAccept as u8), resp[1]];
                let _ = self.driver.send_l2cap(handle, &ack);
                continue;
            }
            if (resp[0] >> 4) != expected_tx {
                continue;
            }
            if msg_type == MessageType::ResponseReject as u8 {
                let code = *resp.get(2).unwrap_or(&0xFF);
                return Err(format!(
                    "AVDTP command rejected by remote (error=0x{code:02X}, raw={resp:02X?})"
                ));
            }
            if msg_type == MessageType::GeneralReject as u8 {
                return Err(format!("AVDTP general reject from remote (raw={resp:02X?})"));
            }
            return Ok(resp);
        }
        Err("AVDTP transact did not receive matching response".into())
    }

    pub fn discover_capabilities(&mut self) -> Result<(), String> {
        let tx = self.next_tx();
        let resp = self.transact(&build_discover_cmd(tx))?;
        let endpoints = parse_discover_response(&resp).map_err(|e| e.to_string())?;
        self.codec_seids.clear();

        for ep in endpoints.into_iter().filter(|e| e.is_sink && e.media_type == 0) {
            let tx = self.next_tx();
            match self.transact(&build_get_all_capabilities_cmd(tx, ep.seid)) {
                Ok(cap_resp) => {
                    if let Some(codec) = parse_media_codec_from_caps(&cap_resp) {
                        info!("Discovered sink SEID={} -> {}", ep.seid, codec.display_name());
                        self.codec_seids.entry(codec).or_insert(ep.seid);
                        if codec == Codec::SBC {
                            self.codec_seids.entry(Codec::SbcXq).or_insert(ep.seid);
                        }
                    }
                }
                Err(e) => warn!("GET_ALL_CAPABILITIES failed for SEID={}: {e}", ep.seid),
            }
        }
        Ok(())
    }

    pub fn supported_codecs(&self) -> Vec<Codec> {
        let order = [
            Codec::SBC,
            Codec::SbcXq,
            Codec::AAC,
            Codec::AptX,
            Codec::AptXll,
            Codec::AptXhd,
            Codec::LDAC,
            Codec::LHDC,
            Codec::Opus,
        ];
        let mut out: Vec<Codec> = order
            .into_iter()
            .filter(|c| self.codec_seids.contains_key(c))
            .collect();
        if out.is_empty() {
            out.push(Codec::SBC);
        }
        out
    }

    pub fn media_transport(&self) -> Option<(Arc<KernelDriverHandle>, u64, u64, u8)> {
        let mh = self.media_handle?;
        let sh = self.signaling_handle?;
        let seid = self.active_acp_seid?;
        Some((Arc::clone(&self.driver), mh, sh, seid))
    }

    pub fn configure_and_start(
        &mut self,
        codec: Codec,
        freq: SamplingFrequency,
        ch: ChannelMode,
        bitrate_kbps: u32,
    ) -> Result<String, String> {
        let acp_seid = *self
            .codec_seids
            .get(&codec)
            .ok_or_else(|| format!("Headphones did not advertise SEID for {}", codec.display_name()))?;

        if let Some(prev_seid) = self.active_acp_seid.take() {
            let tx = self.next_tx();
            let _ = self.transact(&build_simple_seid_cmd(tx, SignalId::Close, prev_seid));
            if let Some(mh) = self.media_handle.take() {
                let _ = self.driver.close_l2cap(mh);
            }
        }

        let cie = build_codec_cie(codec, freq, ch, bitrate_kbps);
        let tx = self.next_tx();
        self.transact(&build_set_configuration_cmd(tx, acp_seid, LOCAL_INT_SEID, &cie))?;

        let tx = self.next_tx();
        self.transact(&build_simple_seid_cmd(tx, SignalId::Open, acp_seid))?;

        let media = self.driver.open_l2cap(self.bt_address, L2CAP_PSM_AVDTP, 1021)?;
        let media_h = media.channel_handle;
        let media_mtu = media.negotiated_out_mtu;
        self.media_handle = Some(media_h);
        self.active_acp_seid = Some(acp_seid);

        // Keep AVDTP in OPEN (idle) state until audio actually plays so Multipoint & Smart Control
        // can switch or disconnect freely when PC is silent. AudioStreamer sends START/SUSPEND on demand.
        Ok(format!(
            "AVDTP ready {} @ {} (SEID={}, media MTU={})",
            codec.display_name(),
            freq.label(),
            acp_seid,
            media_mtu
        ))
    }

    pub fn send_media_rtp(&self, rtp_packet: &[u8]) -> Result<(), String> {
        let handle = self
            .media_handle
            .ok_or_else(|| "AVDTP media channel is not open".to_string())?;
        self.driver.send_l2cap(handle, rtp_packet)
    }
}

fn parse_media_codec_from_caps(resp: &[u8]) -> Option<Codec> {
    let mut i = 2;
    while i + 2 <= resp.len() {
        let category = resp[i];
        let losc = resp[i + 1] as usize;
        i += 2;
        if i + losc > resp.len() {
            break;
        }
        if category == 0x07 {
            return identify_codec(&resp[i..i + losc]);
        }
        i += losc;
    }
    None
}
