//! RTP media packetizer for A2DP transport channel (RFC 3550).

pub struct RtpPacketizer {
    seq: u16,
    timestamp: u32,
    ssrc: u32,
    payload_type: u8,
}

impl RtpPacketizer {
    pub fn new(ssrc: u32, payload_type: u8) -> Self {
        Self {
            seq: 0,
            timestamp: 0,
            ssrc,
            payload_type: payload_type & 0x7F,
        }
    }

    pub fn build_packet(&mut self, samples_per_packet: u32, payload: &[u8]) -> Vec<u8> {
        let mut pkt = Vec::with_capacity(12 + payload.len());
        pkt.push(0x80);
        pkt.push(self.payload_type);
        pkt.extend_from_slice(&self.seq.to_be_bytes());
        pkt.extend_from_slice(&self.timestamp.to_be_bytes());
        pkt.extend_from_slice(&self.ssrc.to_be_bytes());
        pkt.extend_from_slice(payload);

        self.seq = self.seq.wrapping_add(1);
        self.timestamp = self.timestamp.wrapping_add(samples_per_packet);
        pkt
    }
}
