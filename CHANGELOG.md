# Changelog

All notable changes to OpenA2DP will be documented in this file.

## [0.27.0-beta.1] - 2026-12-19 (Open Beta)

First public Open Beta for Windows 11 x64 (`24H2 / 25H2 / 26H2`, Germanium `26100+` base).

### Added
- **Per-Device Driver Manager (`OpenA2DP Dashboard` & `scripts/manage_devices.ps1`)**: One-click UAC-elevated switching between `OpenA2DP` and stock `Microsoft Bluetooth A2dp Source` per individual headphone (`FeatureScore = 0xFF` keeps newly paired SBC/AAC earbuds on Microsoft's stock driver), with automatic `Avrcp Transport` toggling.
- **KMDF 1.15 Bluetooth L2CAP Driver (`OpenA2dp.sys`)**: Clean-room L2CAP bridge for `BTHENUM\{0000110B-...}` with full L2CAP response/NTSTATUS diagnostics.
- **Native WDM PortCls WaveRT Audio Driver (`OpenA2dpAudio.sys`)**: Direct Windows audio output (`ROOT\OPENA2DP_AUDIO`) with hardware volume/mute topology (`KSNODETYPE_VOLUME` + `KSNODETYPE_MUTE`), requiring zero virtual audio cables.
- **Native aptX HD & aptX Streaming**: 48 kHz stereo encoding via `libfreeaptx` over AVDTP 1.3 + RTP.
- **Bluetooth Multipoint Support**: On-demand `AVDTP_START` / `AVDTP_SUSPEND` after 2 s of silence, incoming AVDTP command ACK (`DELAYREPORT`, `SUSPEND`, `CLOSE`, `ABORT`), and seamless AVDTP recovery on Multipoint handoff.
- **AVRCP 1.4+ Absolute Volume & Media Keys**: Bidirectional volume sync and `PASS THROUGH` Play/Pause/Next/Previous forwarding over L2CAP `PSM 0x0017` with background retry.
- **Zero-Freeze Monitoring & UX**: Instant connect/disconnect detection via `BluetoothGetDeviceInfo`, automatic Windows audio endpoint show/hide, auto-pause on headphone power-off, and windowless Task Scheduler autostart (`AtLogOn` + `SessionUnlock`).
