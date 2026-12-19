# OpenA2DP

**Open-source, native Windows 11 Bluetooth A2DP audio driver, background service, and control UI.**

OpenA2DP replaces Windows' stock Bluetooth A2DP sink driver **per selected headphone** with a clean-room KMDF L2CAP bridge (`OpenA2dp.sys`), a native WDM PortCls WaveRT audio endpoint (`OpenA2dpAudio.sys`), and a lightweight Rust background service (`a2dp-service`) — streaming Hi-Res Bluetooth codecs without virtual audio cables while leaving standard SBC/AAC earbuds on Microsoft's stock A2DP driver.

> **Status: Open Beta (`v0.27.0-beta.1`)**  
> Currently verified on **Windows 11 x64 (24H2 / 25H2 / 26H2, Germanium `26100+` servicing base)** with **Sennheiser ACCENTUM Plus** (`aptX HD @ 48 kHz`, Multipoint, AVRCP Absolute Volume & Media Keys). Requires **Test Signing Mode** for self-signed kernel drivers. **LDAC** and experimental **LHDC v5** are next on the roadmap.

## Key Features

- **Per-Device Driver Opt-In (`OpenA2DP Dashboard` & `manage_devices.ps1`)**: Assign OpenA2DP only to Hi-Res headphones (aptX / aptX HD / future LDAC) in one click while keeping SBC/AAC earbuds on Microsoft's stock `Microsoft Bluetooth A2dp Source` (`FeatureScore = 0xFF` prevents auto-hijacking newly paired devices).
- **Native PortCls WaveRT Audio Endpoint (`OpenA2dpAudio.sys`)**: Exposes a real Windows audio output with hardware volume/mute topology (`KSNODETYPE_VOLUME` + `KSNODETYPE_MUTE`) — no VB-Cable or virtual audio routing required.
- **Native aptX HD & aptX Streaming**: 48 kHz stereo encoding via `libfreeaptx` over AVDTP 1.3 (`OpenA2dp.sys` KMDF L2CAP transport).
- **Bluetooth Multipoint Support**: On-demand `AVDTP_START` (`0x07`) / `AVDTP_SUSPEND` (`0x09`) releases the headset after 2 seconds of silence so phones and companion apps (e.g., Sennheiser Smart Control Plus) can switch audio or disconnect freely, with automatic AVDTP recovery when a headset closes or invalidates the stream.
- **Bidirectional AVRCP 1.4+ Absolute Volume & Media Keys**: Syncs headphone volume with Windows volume and forwards Play/Pause/Next/Previous (`PASS THROUGH`) over L2CAP `PSM 0x0017`, with automatic background retry after power-on.
- **Zero-Freeze Auto-Connect & Auto-Hide**: Polls Bluetooth ACL link state via `BluetoothGetDeviceInfo`, automatically activates the output on connect, hides it on disconnect, and auto-pauses active Windows playback when headphones power off.
- **Silent Background Autostart**: Windowless `a2dp-service` via Windows Task Scheduler (`AtLogOn` + `SessionUnlock`), compatible with Windows Fast Startup.

## Architecture

```
Windows Apps -> WASAPI -> OpenA2dpAudio.sys (WDM PortCls WaveRT, \\.\OpenA2dpAudio)
                                |
                                v  (IOCTL_OPENA2DP_READ_PCM, 48 kHz 16-bit stereo)
                        a2dp-service (Rust)
                          ├── Codec Encoder (aptX HD / aptX; LDAC & LHDC v5 planned)
                          ├── AVDTP 1.3 Signaling (PSM 0x0019) + RTP Media Transport
                          ├── AVRCP 1.4+ Absolute Volume & Media Keys (PSM 0x0017)
                          └── Windows Endpoint Auto-Show/Hide & Auto-Pause
                                |
                                v  (IOCTL_OPENA2DP_*_L2CAP)
                        OpenA2dp.sys (KMDF 1.15 L2CAP Driver, per-device opt-in)
                                |
                                v
                        Bluetooth Headphones
```

## Codec & Hardware Support

| Codec | Status | Notes |
| --- | --- | --- |
| **aptX HD** | Working (Beta) | 48 kHz stereo via `libfreeaptx` |
| **aptX** | Working (Beta) | 48 kHz stereo via `libfreeaptx` |
| **LDAC** | Planned (Next) | AOSP `libldac` (Apache-2.0) submodule already wired in `build.rs` |
| **LHDC v5** | Planned (Experimental) | Open AOSP LHDC v5 encoder |
| **SBC / AAC** | Handled by Windows | Keep SBC/AAC headphones on stock `Microsoft Bluetooth A2dp Source` |

**Tested Hardware:**
- **Sennheiser ACCENTUM Plus** — aptX HD @ 48 kHz, Multipoint, AVRCP Absolute Volume + Media Keys, Smart Control Plus.
- **Redmi Buds 5** — Coexists cleanly on stock Microsoft A2DP (AAC) alongside OpenA2DP headphones.

Help expand hardware testing by opening a **Headphone Support** issue with your `service.log` codec discovery output.

## Prerequisites (Building from Source)

- **Windows 11 x64** (`24H2 / 25H2 / 26H2`, Germanium `26100+` base) with **Test Signing Mode** enabled (`bcdedit /set testsigning on` + reboot)
- **Visual Studio 2022 Build Tools** (Desktop development with C++)
- **Windows Driver Kit (WDK) 10.0.26100.0**
- **Rust toolchain** (`stable-x86_64-pc-windows-msvc`)

Clone with submodules:

```powershell
git clone --recursive https://github.com/<your-username>/Open-A2DP.git
cd Open-A2DP
```

## Build & Install

Run steps 1–3 in an **Administrator PowerShell** prompt from the repository root:

### 1. Build & Stage the Bluetooth L2CAP Driver (`OpenA2dp.sys`)

```powershell
powershell -ExecutionPolicy Bypass -File .\driver\build_and_sign.ps1
```

Stages `OpenA2dp.sys` into the Driver Store without modifying existing headphones.

### 2. Build & Install the Native Audio Driver (`OpenA2dpAudio.sys`)

```powershell
powershell -ExecutionPolicy Bypass -File .\audio-driver\build_and_install_audio.ps1
```

### 3. Build & Install the Background Service & Dashboard

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install_autostart.ps1
```

### 4. Assign OpenA2DP to Specific Headphones

Launch `target\release\a2dp-ui.exe` (**OpenA2DP Dashboard**) — or run `powershell -ExecutionPolicy Bypass -File .\scripts\manage_devices.ps1` — and click **Switch to OpenA2DP Driver** on the headphones you want to use with OpenA2DP. Switching automatically toggles that device's Windows `Avrcp Transport` so OpenA2DP can manage hardware volume & media buttons (keep the `BthAvctpSvc` Windows service **Running**).

To remove the autostart task and stop the service:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\uninstall_autostart.ps1
```

## Logs & Troubleshooting

Service logs are written to `%APPDATA%\OpenA2DP\service.log`:

```powershell
Get-Content "$env:APPDATA\OpenA2DP\service.log" -Tail 50
```

## Roadmap

- [ ] **LDAC** encoder integration (`libldac` FFI + RTP framing + ABR)
- [ ] **LHDC v5** experimental encoder support
- [ ] Broader headphone compatibility testing across Qualcomm / Sony / MediaTek chipsets
- [ ] System tray quick-switcher & codec indicator
- [ ] Automated installer package

## License

OpenA2DP's original source code (`driver/`, `audio-driver/`, `crates/`, `scripts/`) is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE) for details.

Optional third-party codec libraries (such as `libfreeaptx`, licensed under LGPL-2.1-or-later, and AOSP `libldac`, licensed under Apache-2.0) remain subject to their respective licenses.
