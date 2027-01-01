# OpenA2DP

**Open-source, native Windows 11 Bluetooth A2DP Hi-Res audio driver, background service, and control dashboard.**

OpenA2DP replaces Windows' stock Bluetooth A2DP sink driver **per selected headphone** with a clean-room KMDF L2CAP bridge (`OpenA2dp.sys`), a native WDM PortCls WaveRT audio endpoint (`OpenA2dpAudio.sys`), and a lightweight Rust background service (`a2dp-service`) — streaming Hi-Res Bluetooth codecs without virtual audio cables while leaving standard SBC/AAC earbuds on Microsoft's stock A2DP driver.

> **Status: Public Release (`v0.31.0`)**  
> Verified on **Windows 11 x64 (24H2 / 25H2 / 26H2, Germanium `26100+` servicing base)** with **Sennheiser ACCENTUM Plus** (`aptX HD @ 44.1 / 48 kHz`, Multipoint, AVRCP Absolute Volume & Media Keys) and **Redmi Buds 5** (coexisting on stock Microsoft A2DP). Requires **Windows Test Signing Mode** for self-signed kernel drivers.

## Key Features

- **One-Click Windows Installer (`OpenA2DP-Setup-x64.exe`)**: Installs binaries and signed kernel drivers into `C:\Program Files\OpenA2DP\`, stores user profiles and logs in `%APPDATA%\OpenA2DP\`, registers the background autostart task, creates Start Menu shortcuts, and adds a clean **Settings → Apps → OpenA2DP** uninstaller.
- **Per-Device Driver Opt-In (`OpenA2DP Dashboard`)**: Instant native Win32 (`cfgmgr32.dll`) device detection lets you assign OpenA2DP only to Hi-Res headphones in one click while keeping SBC/AAC earbuds on Microsoft's stock `Microsoft Bluetooth A2dp Source` (`FeatureScore = 0xFF` prevents auto-hijacking newly paired devices).
- **Native Sample-Rate Passthrough (`OpenA2dpAudio.sys`)**: Exposes a real Windows WaveRT audio output supporting discrete **44.1 / 48 / 88.2 / 96 kHz** formats with automatic Windows endpoint format switching (`IPolicyConfig::SetDeviceFormat`) and hardware volume/mute topology — no VB-Cable or virtual routing required.
- **Open-Source Hi-Res Codec Stack**:
  - **aptX HD** & **aptX** — official Qualcomm AOSP `encoder_for_aptxhd` / `encoder_for_aptx` (Apache-2.0)
  - **LDAC** — Sony/AOSP `libldac` up to 990 kbps @ 44.1 / 48 / 88.2 / 96 kHz (Apache-2.0)
  - **LHDC v5** *(experimental)* — portable C99 port of AOSP `lhdcv5` up to 96 kHz (Apache-2.0)
  - **Opus** *(experimental)* — pure-Rust RFC 6716 encoder via `rusty-opus` @ 48 kHz (BSD-3-Clause)
  - **SBC / SBC XQ** — AOSP `embdrv/sbc` fallback (Apache-2.0)
- **Bluetooth Multipoint Support**: On-demand `AVDTP_START` (`0x07`) / `AVDTP_SUSPEND` (`0x09`) releases the headset after 2 seconds of silence so phones and companion apps (e.g., Sennheiser Smart Control Plus) can switch audio or disconnect freely, with automatic AVDTP recovery.
- **Bidirectional AVRCP 1.4+ Absolute Volume & Media Keys**: Syncs headphone volume with Windows volume and forwards Play/Pause/Next/Previous over L2CAP `PSM 0x0017`.
- **Zero-Freeze Auto-Connect & Auto-Hide**: Polls Bluetooth ACL link state via `BluetoothGetDeviceInfo`, activates the audio output on connect, hides it on disconnect, and auto-pauses active Windows playback when headphones power off.

## Architecture

```
Windows Apps -> WASAPI -> OpenA2dpAudio.sys (WDM PortCls WaveRT, \\.\OpenA2dpAudio)
                                |  (Native 44.1 / 48 / 88.2 / 96 kHz 16-bit stereo)
                                v  (IOCTL_OPENA2DP_READ_PCM)
                        a2dp-service (Rust)
                          ├── Codecs (aptX HD / aptX / LDAC / LHDC v5 / Opus / SBC)
                          ├── AVDTP 1.3 Signaling (PSM 0x0019) + RTP Media Transport
                          ├── AVRCP 1.4+ Absolute Volume & Media Keys (PSM 0x0017)
                          └── Native Format Passthrough, Auto-Show/Hide & Auto-Pause
                                |
                                v  (IOCTL_OPENA2DP_*_L2CAP)
                        OpenA2dp.sys (KMDF 1.15 L2CAP Driver, per-device opt-in)
                                |
                                v
                        Bluetooth Headphones
```

## Codec & Hardware Support

| Codec | Status | Sample Rates | Backend & License |
| --- | --- | --- | --- |
| **aptX HD** | Working | 44.1 / 48 kHz | AOSP `encoder_for_aptxhd` (Apache-2.0) |
| **aptX** | Working | 44.1 / 48 kHz | AOSP `encoder_for_aptx` (Apache-2.0) |
| **LDAC** | Beta | 44.1 / 48 / 88.2 / 96 kHz | AOSP `libldac` (Apache-2.0, up to 990 kbps) |
| **LHDC v5** | Experimental | 44.1 / 48 / 96 kHz | AOSP-derived C99 `lhdcv5` (Apache-2.0) |
| **Opus** | Experimental | 48 kHz | Pure-Rust `rusty-opus` (BSD-3-Clause) |
| **SBC / SBC XQ** | Working | 44.1 / 48 kHz | AOSP `embdrv/sbc` (Apache-2.0) |
| **AAC** | Stock Windows | — | Keep AAC-only earbuds on Microsoft Stock A2DP |

**Tested Hardware:**
- **Sennheiser ACCENTUM Plus** — aptX HD @ 44.1 / 48 kHz native passthrough, Multipoint, AVRCP Absolute Volume + Media Keys, Smart Control Plus.
- **Redmi Buds 5** — Coexists cleanly on stock Microsoft A2DP (AAC) alongside OpenA2DP headphones.

Help expand hardware testing by opening a **Headphone Support** issue with your `service.log` codec discovery output.

## Quick Install (Recommended)

1. Download **`OpenA2DP-Setup-v0.31.0-x64.exe`** from the [Releases](https://github.com/Chijok/Open-A2DP/releases) page.
2. Run the installer as Administrator:
   - If **Windows Test Signing Mode** is off, click **Enable Test Signing** inside the installer (requires Secure Boot disabled in BIOS/UEFI on most systems) and restart Windows after installation finishes.
3. Open **OpenA2DP Dashboard** from the Start Menu, select your Hi-Res headphones, and click **Switch to OpenA2DP Driver**.

### Installed Files & Data Locations

- **Application & Drivers**: `C:\Program Files\OpenA2DP\` (`a2dp-service.exe`, `a2dp-ui.exe`, `OpenA2DP-Uninstall.exe`, `drivers\`)
- **User Profiles & Logs**: `%APPDATA%\OpenA2DP\` (`profiles.json`, `service.log`)

### Uninstalling

Open **Windows Settings → Apps → Installed apps → OpenA2DP → Uninstall** (or run **Uninstall OpenA2DP** from the Start Menu). Saved headphone profiles in `%APPDATA%\OpenA2DP\` are preserved by default unless you check the cleanup option.

## Building from Source

### Prerequisites

- **Windows 11 x64** (`24H2 / 25H2 / 26H2`, `26100+` base) with **Test Signing Mode** enabled (`bcdedit /set testsigning on` + reboot)
- **Visual Studio 2022 Build Tools** (Desktop development with C++)
- **Windows Driver Kit (WDK) 10.0.26100.0**
- **Rust toolchain** (`stable-x86_64-pc-windows-msvc`)

### Fetch Source & Codec Dependencies

```powershell
git clone --recursive https://github.com/Chijok/Open-A2DP.git
cd Open-A2DP
powershell -ExecutionPolicy Bypass -File .\scripts\fetch_aosp_aptx.ps1
powershell -ExecutionPolicy Bypass -File .\scripts\fetch_lhdcv5.ps1
```

### Build the Standalone Installer (`OpenA2DP-Setup-x64.exe`)

Run in an **Administrator PowerShell** prompt from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build_release.ps1
```

This compiles `OpenA2dp.sys`, `OpenA2dpAudio.sys`, `a2dp-service.exe`, `a2dp-ui.exe`, exports the public test certificate, and packages everything into a single self-contained **`dist\OpenA2DP-Setup-v0.31.0-x64.exe`** (plus `dist\SHA256SUMS.txt`). Pass `-SkipDrivers` to rebuild only the Rust binaries and installer.

### Manual Step-by-Step Build (Development)

```powershell
# 1. Bluetooth L2CAP driver
powershell -ExecutionPolicy Bypass -File .\driver\build_and_sign.ps1

# 2. Native WaveRT audio driver
powershell -ExecutionPolicy Bypass -File .\audio-driver\build_and_install_audio.ps1

# 3. Background service + autostart task
powershell -ExecutionPolicy Bypass -File .\scripts\install_autostart.ps1
```

## Logs & Troubleshooting

Service logs are stored in `%APPDATA%\OpenA2DP\service.log` (also viewable directly inside **OpenA2DP Dashboard → Service Logs**):

```powershell
Get-Content "$env:APPDATA\OpenA2DP\service.log" -Tail 50
```

## Roadmap

- [x] Native 44.1 / 48 / 88.2 / 96 kHz sample-rate passthrough (`OpenA2dpAudio.sys`)
- [x] LDAC, LHDC v5 (experimental), and Opus (experimental) codec encoders
- [x] Standalone GUI installer & uninstaller (`OpenA2DP-Setup-x64.exe`)
- [ ] Broader headphone compatibility testing across Qualcomm / Sony / MediaTek / Savitech chipsets
- [ ] System tray quick-switcher & live codec badge
- [ ] Code-signed WHQL driver release (removing Test Signing requirement)

## License

OpenA2DP's original source code (`driver/`, `audio-driver/`, `crates/`, `scripts/`) is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE) for details.

Third-party codec libraries:
- Qualcomm AOSP `encoder_for_aptx` / `encoder_for_aptxhd`, Sony/AOSP `libldac`, AOSP `embdrv/sbc`, and AOSP-derived C99 `LHDC-V5-Encoder` — **Apache License 2.0**
- `rusty-opus` (RFC 6716 pure-Rust Opus encoder) — **BSD-3-Clause**
