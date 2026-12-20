# OpenA2DP

**Open-source, native Windows 11 Bluetooth A2DP audio driver, background service, and control UI.**

OpenA2DP replaces Windows' stock Bluetooth A2DP sink driver **per selected headphone** with a clean-room KMDF L2CAP bridge (`OpenA2dp.sys`), a native WDM PortCls WaveRT audio endpoint (`OpenA2dpAudio.sys`), and a lightweight Rust background service (`a2dp-service`) — streaming Hi-Res Bluetooth codecs without virtual audio cables while leaving standard SBC/AAC earbuds on Microsoft's stock A2DP driver.

> **Status: Open Beta (`v0.28.1-open-beta`)**  
> Currently verified on **Windows 11 x64 (24H2 / 25H2 / 26H2, Germanium `26100+` servicing base)** with **Sennheiser ACCENTUM Plus** (`aptX HD @ 48 kHz`, Multipoint, AVRCP Absolute Volume & Media Keys). Requires **Test Signing Mode** for self-signed kernel drivers. Uses a **100% Apache-2.0** codec stack (official Qualcomm AOSP `encoder_for_aptx` / `encoder_for_aptxhd`, Sony/AOSP `libldac`, and AOSP `embdrv/sbc` fallback). Experimental **LHDC v5** is next on the roadmap.

## Key Features

- **Per-Device Driver Opt-In (`OpenA2DP Dashboard` & `manage_devices.ps1`)**: Assign OpenA2DP only to Hi-Res headphones (aptX / aptX HD / future LDAC) in one click while keeping SBC/AAC earbuds on Microsoft's stock `Microsoft Bluetooth A2dp Source` (`FeatureScore = 0xFF` prevents auto-hijacking newly paired devices).
- **Native PortCls WaveRT Audio Endpoint (`OpenA2dpAudio.sys`)**: Exposes a real Windows audio output with hardware volume/mute topology (`KSNODETYPE_VOLUME` + `KSNODETYPE_MUTE`) — no VB-Cable or virtual audio routing required.
- **100% Apache-2.0 Hi-Res Codecs (aptX HD, aptX, LDAC)**: Official Qualcomm AOSP `encoder_for_aptxhd` / `encoder_for_aptx` and Sony/AOSP `libldac` statically linked into `a2dp-service` over AVDTP 1.3 (`OpenA2dp.sys` KMDF L2CAP transport).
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
                          ├── Codec Encoder (AOSP aptX HD / aptX / LDAC; LHDC v5 planned)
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
| **aptX HD** | Working (Beta) | 48 kHz stereo via AOSP `encoder_for_aptxhd` (Apache-2.0) |
| **aptX** | Working (Beta) | 48 kHz stereo via AOSP `encoder_for_aptx` (Apache-2.0) |
| **LDAC** | Beta (New) | 44.1 / 48 / 88.2 / 96 kHz via AOSP `libldac` (Apache-2.0, up to 990 kbps) |
| **LHDC v5** | Planned (Experimental) | Open AOSP LHDC v5 encoder |
| **SBC** | Working (Fallback) | AOSP `embdrv/sbc` (Apache-2.0, up to 345 kbps bitpool 53) — instant audio fallback if Hi-Res fails |
| **AAC** | Handled by Windows | Keep AAC-only earbuds on stock `Microsoft Bluetooth A2dp Source` |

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
git clone --recursive https://github.com/Chijok/Open-A2DP.git
cd Open-A2DP
powershell -ExecutionPolicy Bypass -File .\scripts\fetch_aosp_aptx.ps1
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

- [x] **LDAC** encoder integration (`libldac` FFI + RTP framing; ABR tuning ongoing)
- [ ] **LHDC v5** experimental encoder support
- [ ] Broader headphone compatibility testing across Qualcomm / Sony / MediaTek chipsets
- [ ] System tray quick-switcher & codec indicator
- [ ] Automated installer package

## License

OpenA2DP's original source code (`driver/`, `audio-driver/`, `crates/`, `scripts/`) is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE) for details.

All third-party codec libraries used by OpenA2DP (Qualcomm AOSP `encoder_for_aptx` / `encoder_for_aptxhd` and Sony/AOSP `libldac`) are licensed under the **Apache License 2.0**, enabling clean single-binary distribution.
