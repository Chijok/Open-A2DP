# OpenA2DP

**Open-source, native Windows 11 Bluetooth A2DP audio driver, background service, and control UI.**

OpenA2DP replaces Windows' stock Bluetooth A2DP sink driver with a clean-room KMDF L2CAP bridge (`OpenA2dp.sys`), a native WDM PortCls WaveRT audio endpoint (`OpenA2dpAudio.sys`), and a lightweight Rust background service (`a2dp-service`) that streams high-resolution Bluetooth audio codecs directly from Windows without virtual audio cables.

> **Status: v0.25.0 (First Stable Release — aptX HD / aptX)**  
> Verified daily-driver stability on Windows 11 24H2 x64 with Sennheiser ACCENTUM Plus (aptX HD @ 48 kHz, Multipoint, AVRCP Absolute Volume & Media Keys). Native **SBC**, **AAC**, and **LDAC** encoders are next on the roadmap.

## Key Features

- **Native PortCls WaveRT Audio Endpoint (`OpenA2dpAudio.sys`)**: Exposes a real Windows audio output device with hardware volume/mute topology (`KSNODETYPE_VOLUME` + `KSNODETYPE_MUTE`) — no VB-Cable or third-party virtual audio routing required.
- **Native aptX HD & aptX Streaming**: Direct 48 kHz stereo encoding via `libfreeaptx` over AVDTP 1.3 (`OpenA2dp.sys` KMDF L2CAP transport).
- **Seamless Bluetooth Multipoint**: On-demand `AVDTP_START` (`0x07`) / `AVDTP_SUSPEND` (`0x09`) releases the headphones after 2 seconds of silence so phones and companion apps (e.g., Sennheiser Smart Control Plus) can switch audio or disconnect freely, with automatic AVDTP recovery if the headset closes or invalidates the stream.
- **Bidirectional AVRCP 1.4+ Absolute Volume & Media Keys**: Syncs headphone volume controls with Windows volume and forwards Play/Pause/Next/Previous touch/button events (`PASS THROUGH`) over L2CAP `PSM 0x0017`, with automatic background retry after headset power-on.
- **Zero-Freeze Auto-Connect & Auto-Hide**: Polls Bluetooth ACL link state via `BluetoothGetDeviceInfo` (no RF paging freezes in Windows Control Center), automatically shows and sets the headset as default output on connect, hides it on disconnect, and auto-pauses active Windows playback when headphones power off.
- **Silent Background Autostart**: Windowless `a2dp-service` running via Windows Task Scheduler (`AtLogOn` + `SessionUnlock`), compatible with Windows Fast Startup.

## Architecture

```
Windows Apps -> WASAPI -> OpenA2dpAudio.sys (WDM PortCls WaveRT, \\.\OpenA2dpAudio)
                                |
                                v  (IOCTL_OPENA2DP_READ_PCM, 48 kHz 16-bit stereo)
                        a2dp-service (Rust)
                          ├── Codec Encoder (aptX HD / aptX; SBC/AAC/LDAC planned)
                          ├── AVDTP 1.3 Signaling (PSM 0x0019) + RTP Media Transport
                          ├── AVRCP 1.4+ Absolute Volume & Media Keys (PSM 0x0017)
                          └── Windows Endpoint Auto-Show/Hide & Auto-Pause
                                |
                                v  (IOCTL_OPENA2DP_*_L2CAP)
                        OpenA2dp.sys (KMDF 1.15 L2CAP Driver, BTHENUM\{0000110B-...})
                                |
                                v
                        Bluetooth Headphones
```

## Codec & Hardware Support

| Codec | Status | Notes |
| --- | --- | --- |
| **aptX HD** | Working | 48 kHz stereo via `libfreeaptx` |
| **aptX** | Working | 48 kHz stereo via `libfreeaptx` |
| **SBC** | Planned | Next milestone |
| **AAC** | Planned | Next milestone (for Redmi Buds / AirPods / etc.) |
| **LDAC** | Planned | Roadmap |

**Confirmed Hardware:**
- **Sennheiser ACCENTUM Plus** — aptX HD @ 48 kHz, Multipoint, AVRCP Absolute Volume + Media Keys, Smart Control Plus.

Want to help expand hardware compatibility? Open a **Headphone Support** issue with your `service.log` codec discovery output.

## Prerequisites (Building from Source)

- **Windows 11 x64** (tested on 24H2) with **Test Signing Mode** enabled (`bcdedit /set testsigning on` + reboot, required for self-signed kernel drivers)
- **Visual Studio 2022 Build Tools** (Desktop development with C++)
- **Windows Driver Kit (WDK) 10.0.26100.0** (matching your Windows SDK)
- **Rust toolchain** (`stable-x86_64-pc-windows-msvc`)

## Build & Install

All driver build/install steps must be run in an **Administrator PowerShell** prompt from the repository root:

### 1. Build & Install the Bluetooth L2CAP Driver (`OpenA2dp.sys`)

```powershell
powershell -ExecutionPolicy Bypass -File .\driver\build_and_sign.ps1
```

This compiles `OpenA2dp.sys`, creates/uses a local test signing certificate (`CN=OpenA2DP Test Driver`), signs the driver package, and installs it for paired A2DP Sink devices (`BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}`).

### 2. Build & Install the Native Audio Driver (`OpenA2dpAudio.sys`)

```powershell
powershell -ExecutionPolicy Bypass -File .\audio-driver\build_and_install_audio.ps1
```

This builds, signs, and installs the WDM PortCls WaveRT audio endpoint (`ROOT\OPENA2DP_AUDIO`).

### 3. Build & Install the Background Service (`a2dp-service`)

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install_autostart.ps1
```

This builds the release Rust binaries (`a2dp-service.exe`, `a2dp-ui.exe`), registers the `OpenA2DP-Service` scheduled task (`AtLogOn` + `SessionUnlock`), and starts the background service immediately.

To remove the autostart task and stop the service:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\uninstall_autostart.ps1
```

### Optional: Enabling AVRCP Absolute Volume & Media Keys

Windows' built-in Bluetooth stack opens its own AVRCP transport (`PSM 0x0017`) for paired headsets, which prevents `a2dp-service` from attaching (`l2cap_response=0x0004`). To let OpenA2DP handle hardware volume sync and headset media buttons:

1. Open **Device Manager → Bluetooth**.
2. Right-click `<Your Headphones> Avrcp Transport` and select **Disable device**.
3. Keep the Windows service `BthAvctpSvc` **Running** (disabling `BthAvctpSvc` breaks AVDTP discovery on some headsets).

## Logs & Troubleshooting

Service logs are written to:

```
%APPDATA%\OpenA2DP\service.log
```

Quick tail in PowerShell:

```powershell
Get-Content "$env:APPDATA\OpenA2DP\service.log" -Tail 50
```

Saved per-device codec profiles are stored in `%APPDATA%\OpenA2DP\`.

## Project Structure

- `driver/` — KMDF 1.15 Bluetooth L2CAP driver (`OpenA2dp.sys`) and INF
- `audio-driver/` — Pure WDM PortCls WaveRT + Topology audio driver (`OpenA2dpAudio.sys`) and INF
- `crates/a2dp-ipc/` — Shared IPC types and codec definitions
- `crates/a2dp-core/` — AVDTP 1.3 signaling builders/parsers and RTP packetizer
- `crates/a2dp-codecs/` — Native codec encoder backends
- `crates/a2dp-service/` — Background Windows service (AVDTP, AVRCP, audio streaming, endpoint management)
- `crates/a2dp-ui/` — Lightweight native configuration UI
- `scripts/` — Task Scheduler autostart install/uninstall PowerShell scripts

## Roadmap

- [ ] Native **SBC** encoder
- [ ] Native **AAC** encoder (for Redmi Buds, AirPods, Sony, etc.)
- [ ] **LDAC** encoder support & adaptive bitrate
- [ ] System tray quick-switcher & codec indicator
- [ ] Automated installer package

## License

OpenA2DP's original source code (`driver/`, `audio-driver/`, `crates/`, `scripts/`) is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE) for details.

Optional third-party codec libraries (such as `libfreeaptx`, licensed under LGPL-2.1-or-later) remain subject to their respective licenses.
