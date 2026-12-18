# Changelog

All notable changes to OpenA2DP will be documented in this file.

## [0.25.0] - 2026-12-18

First stable daily-driver release for Windows 11 x64.

### Added
- **KMDF 1.15 Bluetooth L2CAP Driver (`OpenA2dp.sys`)**: Clean-room L2CAP bridge for `BTHENUM\{0000110B-...}` with full L2CAP response/NTSTATUS diagnostics.
- **Native WDM PortCls WaveRT Audio Driver (`OpenA2dpAudio.sys`)**: Direct Windows audio output (`ROOT\OPENA2DP_AUDIO`) with hardware volume/mute topology (`KSNODETYPE_VOLUME` + `KSNODETYPE_MUTE`), removing any need for virtual audio cables.
- **Native aptX HD & aptX Streaming**: 48 kHz stereo encoding via `libfreeaptx` over AVDTP 1.3 + RTP.
- **Seamless Bluetooth Multipoint**: On-demand `AVDTP_START` / `AVDTP_SUSPEND` after 2 s of silence, incoming AVDTP command ACK (`DELAYREPORT`, `SUSPEND`, `CLOSE`, `ABORT`), and automatic seamless AVDTP recovery when a headset invalidates/closes the SEID during Multipoint switching.
- **AVRCP 1.4+ Absolute Volume & Media Keys**: Bidirectional volume sync and `PASS THROUGH` Play/Pause/Next/Previous forwarding over L2CAP `PSM 0x0017` with background retry on headset power-on.
- **Zero-Freeze Device Monitoring & UX**: Instant connect/disconnect detection via `BluetoothGetDeviceInfo`, automatic Windows audio endpoint show/hide, auto-pause of active playback on headphone power-off, and windowless Task Scheduler autostart (`AtLogOn` + `SessionUnlock`).
