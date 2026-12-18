//! Minimal AVDTP 1.3 signaling packet encoder/decoder (Bluetooth SIG specification).

use thiserror::Error;

pub const L2CAP_PSM_AVDTP: u16 = 0x0019;

#[derive(Debug, Error)]
pub enum AvdtpError {
    #[error("packet too short ({0} bytes)")]
    TooShort(usize),
    #[error("unsupported signal id: 0x{0:02x}")]
    UnsupportedSignal(u8),
    #[error("remote rejected command with error code 0x{0:02x}")]
    Rejected(u8),
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageType {
    Command = 0x00,
    GeneralReject = 0x01,
    ResponseAccept = 0x02,
    ResponseReject = 0x03,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalId {
    Discover = 0x01,
    GetCapabilities = 0x02,
    SetConfiguration = 0x03,
    GetConfiguration = 0x04,
    Reconfigure = 0x05,
    Open = 0x06,
    Start = 0x07,
    Close = 0x08,
    Suspend = 0x09,
    Abort = 0x0A,
    GetAllCapabilities = 0x0C,
    DelayReport = 0x0D,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEndpointInfo {
    pub seid: u8,
    pub in_use: bool,
    pub media_type: u8,
    pub is_sink: bool,
}

pub fn build_discover_cmd(tx_label: u8) -> Vec<u8> {
    vec![
        ((tx_label & 0x0F) << 4) | (MessageType::Command as u8),
        SignalId::Discover as u8,
    ]
}

pub fn build_get_all_capabilities_cmd(tx_label: u8, acp_seid: u8) -> Vec<u8> {
    vec![
        ((tx_label & 0x0F) << 4) | (MessageType::Command as u8),
        SignalId::GetAllCapabilities as u8,
        (acp_seid & 0x3F) << 2,
    ]
}

pub fn build_set_configuration_cmd(
    tx_label: u8,
    acp_seid: u8,
    int_seid: u8,
    media_codec_cie: &[u8],
) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(8 + media_codec_cie.len());
    pkt.push(((tx_label & 0x0F) << 4) | (MessageType::Command as u8));
    pkt.push(SignalId::SetConfiguration as u8);
    pkt.push((acp_seid & 0x3F) << 2);
    pkt.push((int_seid & 0x3F) << 2);
    pkt.push(0x01);
    pkt.push(0x00);
    pkt.push(0x07);
    pkt.push(media_codec_cie.len() as u8);
    pkt.extend_from_slice(media_codec_cie);
    pkt
}

pub fn build_simple_seid_cmd(tx_label: u8, signal: SignalId, acp_seid: u8) -> Vec<u8> {
    vec![
        ((tx_label & 0x0F) << 4) | (MessageType::Command as u8),
        signal as u8,
        (acp_seid & 0x3F) << 2,
    ]
}

pub fn parse_discover_response(payload: &[u8]) -> Result<Vec<StreamEndpointInfo>, AvdtpError> {
    if payload.len() < 2 {
        return Err(AvdtpError::TooShort(payload.len()));
    }
    let msg_type = payload[0] & 0x03;
    if msg_type == MessageType::ResponseReject as u8 {
        let err = *payload.get(2).unwrap_or(&0xFF);
        return Err(AvdtpError::Rejected(err));
    }
    let mut out = Vec::new();
    for chunk in payload[2..].chunks_exact(2) {
        let seid = (chunk[0] >> 2) & 0x3F;
        let in_use = (chunk[0] & 0x02) != 0;
        let media_type = (chunk[1] >> 4) & 0x0F;
        let is_sink = (chunk[1] & 0x08) != 0;
        out.push(StreamEndpointInfo {
            seid,
            in_use,
            media_type,
            is_sink,
        });
    }
    Ok(out)
}
