# Changelog

All notable changes to OpenA2DP will be documented in this file.

## [0.31.3] - 2027-01-01 (First Public Release)

First standalone public release with a self-contained Windows 11 x64 GUI installer & uninstaller.

### Added
- **Self-Contained Windows Installer & Uninstaller (`crates/a2dp-installer`, `OpenA2DP-Setup-v0.31.3-x64.exe`)**:
  - Single-file dark-themed GUI wizard with embedded UAC elevation manifest (`requireAdministrator`), PerMonitorV2 DPI support, and embedded drivers, service, dashboard, and public test certificate (`OpenA2dpTest.cer`).
  - Automatic **Windows Test Signing Mode** detection with one-click enable button.
  - Installs application & drivers to `C:\Program Files\OpenA2DP\`, preserves user profiles & logs in `%APPDATA%\OpenA2DP\`, registers Task Scheduler autostart, creates Start Menu & optional Desktop shortcuts, and integrates cleanly with **Windows Settings → Apps → OpenA2DP**.
  - Supports in-place upgrades with resilient process termination and locked-file retry/rename handling.
- **One-Command Release Builder (`scripts/build_release.ps1`)**: Compiles drivers + Rust binaries, stages payloads, builds `dist\OpenA2DP-Setup-v<version>-x64.exe`, generates `dist\SHA256SUMS.txt`, and restarts `OpenA2DP-Service`.
- **Upgraded `Service Logs` Viewer in `OpenA2DP Dashboard`**: Multi-line read-only syntax-colored text selection across the full log buffer, smooth edge auto-scroll while drag-selecting past the viewport, and terminal-style **right-click to copy selection**.

### Fixed
- Centered both `OpenA2DP Dashboard` and `OpenA2DP Setup` windows dynamically on any monitor resolution and DPI scale (FHD / QHD / 4K).
- Disabled accidental text highlighting on non-log UI chrome in `OpenA2DP Setup`.

## [0.30.2] - 2027-01-01

### Changed
- **Instant Dashboard Startup (`cfgmgr32.dll` FFI)**: Replaced PowerShell `Get-PnpDevice` enumeration in `a2dp-ui/src/driver_mgr.rs` with direct native Win32 `cfgmgr32.dll` FFI (< 5 ms), eliminating the ~2-second startup delay and vertical layout jump on launch.

## [0.30.0] - 2027-01-01

### Added
- **Experimental LHDC v5 Encoder (`Apache-2.0`)**: Integrated portable C99 port of AOSP `lhdcv5` (`scripts/fetch_lhdcv5.ps1`, `crates/a2dp-codecs/csrc/lhdcv5_wrapper.c`) supporting 44.1 / 48 / 96 kHz *(untested on physical hardware)*.
- **Experimental Opus Encoder (`BSD-3-Clause`)**: Integrated pure-Rust RFC 6716 encoder (`rusty-opus`, 48 kHz, zero C/CMake dependencies) *(untested on physical hardware)*.

## [0.29.3] - 2026-12-31

### Added
- **Native 44.1 / 48 / 88.2 / 96 kHz Sample-Rate Passthrough (`OpenA2dpAudio.sys` v0.29.3.0)**: Expanded PortCls WaveRT driver to advertise 4 discrete `KSDATARANGE_AUDIO` sample rates with `KSDATAFORMAT_WAVEFORMATEXTENSIBLE` intersection and automatic Windows endpoint format switching (`IPolicyConfig::SetDeviceFormat`) in `a2dp-service` — eliminating resampling when streaming 44.1 kHz aptX HD or 88.2/96 kHz Hi-Res audio.

### Fixed
- Compact right-aligned `Service Logs` button in `OpenA2DP Dashboard` bottom status bar.

## [0.28.1-beta.1] - 2026-12-20 (Open Beta)

### Added
- **Official AOSP SBC Fallback Encoder (`Apache-2.0`)**: Added `system/embdrv/sbc/encoder` to `scripts/fetch_aosp_aptx.ps1`, thin C wrapper `crates/a2dp-codecs/csrc/aosp_sbc_wrapper.c`, `AospSbcEncoder` (bitpool 53, 5 frames/RTP packet, 1-byte SBC Media Payload Header), and SBC RTP framing in `audio_stream.rs` so any headphone gets audio immediately even if aptX HD / LDAC negotiation fails.

## [0.28.0-beta.1] - 2026-12-20 (Open Beta)

Pure Apache-2.0 codec stack milestone (removes LGPL `libfreeaptx` dependency to enable clean single-binary releases and installers).

### Added
- **Official Qualcomm AOSP aptX & aptX HD Encoders (`Apache-2.0`)**: Replaced `libfreeaptx` with `encoder_for_aptx` and `encoder_for_aptxhd` from AOSP `platform/packages/modules/Bluetooth`, fetched via lightweight sparse-checkout script `scripts/fetch_aosp_aptx.ps1`.
- **Official Sony / AOSP `libldac` Encoder (`Apache-2.0`)**: Wired `libldac` FFI (`ldacBT_init_handle_encode` / `ldacBT_encode`) with 128-sample LSU buffering, 1-byte LDAC A2DP Media Payload Header (`frame_num`), and multi-packet RTP framing in `AudioStreamer`.
- **Automatic MSVC Symbol Isolation in `a2dp-codecs/build.rs`**: Auto-prefixes shared internal C symbols between `encoder_for_aptx` and `encoder_for_aptxhd` so both link statically into a single Windows binary with zero `LNK2005` conflicts.

### Changed
- Updated `NOTICE`, `README.md`, and `.github/workflows/ci.yml` for the 100% Apache-2.0 codec stack and `Chijok/Open-A2DP` repository URLs.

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
