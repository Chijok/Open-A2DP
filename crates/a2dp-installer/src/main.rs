#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, ScrollArea,
    Stroke, TextureHandle, Vec2,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

include!(concat!(env!("OUT_DIR"), "/embedded_payload.rs"));

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const ICON_64_RGBA: &[u8] = include_bytes!("../../a2dp-ui/assets/icon_64.rgba");

const BG_DARK: Color32 = Color32::from_rgb(11, 14, 17);
const BG_CARD: Color32 = Color32::from_rgb(19, 24, 30);
const BG_LOG: Color32 = Color32::from_rgb(14, 18, 23);
const BORDER: Color32 = Color32::from_rgb(38, 47, 58);
const ACCENT: Color32 = Color32::from_rgb(132, 225, 54);
const ACCENT_TEXT: Color32 = Color32::from_rgb(11, 14, 17);
const WARN_AMBER: Color32 = Color32::from_rgb(245, 179, 66);
const ERR_RED: Color32 = Color32::from_rgb(242, 92, 92);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 241, 247);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppMode {
    Install,
    Uninstall,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardStage {
    Configure,
    Running,
    Finished,
}

enum WorkerMsg {
    Log(String),
    Progress(f32, String),
    Done(Result<FinishInfo, String>),
}

struct FinishInfo {
    reboot_recommended: bool,
    installed_ui_path: Option<PathBuf>,
    cleanup_dir_on_exit: Option<PathBuf>,
}

fn default_install_dir() -> String {
    if let Ok(pf) = std::env::var("ProgramFiles") {
        PathBuf::from(pf)
            .join("OpenA2DP")
            .to_string_lossy()
            .to_string()
    } else {
        r"C:\Program Files\OpenA2DP".to_string()
    }
}

fn appdata_dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("OpenA2DP")
}

#[cfg(windows)]
fn encode_ps_utf16le_base64(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(windows)]
fn run_ps(script: &str) -> Result<String, String> {
    let encoded = encode_ps_utf16le_base64(script);
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to launch PowerShell: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(detail)
    }
}

#[cfg(not(windows))]
fn run_ps(_script: &str) -> Result<String, String> {
    Err("OpenA2DP Setup is only supported on Windows 11 x64.".to_string())
}

#[cfg(windows)]
fn check_test_signing() -> Option<bool> {
    let output = Command::new("bcdedit.exe")
        .args(["/enum", "{current}"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("testsigning") {
            return Some(trimmed.contains("yes"));
        }
    }
    Some(false)
}

#[cfg(not(windows))]
fn check_test_signing() -> Option<bool> {
    None
}

#[cfg(windows)]
fn enable_test_signing() -> Result<(), String> {
    let output = Command::new("bcdedit.exe")
        .args(["/set", "testsigning", "on"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to run bcdedit: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !err.is_empty() { err } else { out })
    }
}

#[cfg(not(windows))]
fn enable_test_signing() -> Result<(), String> {
    Err("Windows only".to_string())
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

struct InstallOptions {
    install_dir: PathBuf,
    install_drivers: bool,
    register_autostart: bool,
    start_menu_shortcut: bool,
    desktop_shortcut: bool,
    test_signing_just_enabled: bool,
}

fn run_install(opts: InstallOptions, tx: mpsc::Sender<WorkerMsg>) {
    let step = |p: f32, msg: &str| {
        let _ = tx.send(WorkerMsg::Progress(p, msg.to_string()));
        let _ = tx.send(WorkerMsg::Log(format!("[{:>3}%] {}", (p * 100.0) as u32, msg)));
    };

    if PAYLOAD_FILES.is_empty() {
        let _ = tx.send(WorkerMsg::Done(Err(
            "Installer payload is empty. Build with .\\scripts\\build_release.ps1 first.".into(),
        )));
        return;
    }

    let mut reboot_recommended = opts.test_signing_just_enabled;
    let dir_str = opts.install_dir.to_string_lossy().to_string();
    let dir_esc = ps_escape(&dir_str);

    // 1. Stop existing task & processes and wait until Windows releases image locks
    step(0.08, "Stopping running OpenA2DP processes...");
    let _ = run_ps(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
Disable-ScheduledTask -TaskName 'OpenA2DP-Service' | Out-Null
Stop-ScheduledTask -TaskName 'OpenA2DP-Service'
taskkill /F /T /IM a2dp-service.exe 2>&1 | Out-Null
taskkill /F /T /IM a2dp-ui.exe 2>&1 | Out-Null
Get-Process -Name 'a2dp-service','a2dp-ui' | Stop-Process -Force
for ($i = 0; $i -lt 20; $i++) {
    $alive = Get-Process -Name 'a2dp-service','a2dp-ui' -ErrorAction SilentlyContinue
    if (-not $alive) { break }
    Start-Sleep -Milliseconds 250
}
Start-Sleep -Milliseconds 300
"#,
    );

    // 2. Extract files to Program Files\OpenA2DP and prepare %APPDATA%\OpenA2DP
    step(0.20, &format!("Extracting files to {dir_str}..."));
    if let Err(e) = fs::create_dir_all(&opts.install_dir) {
        let _ = tx.send(WorkerMsg::Done(Err(format!(
            "Could not create {}: {e}",
            opts.install_dir.display()
        ))));
        return;
    }
    let _ = fs::create_dir_all(appdata_dir());

    for (rel_path, bytes) in PAYLOAD_FILES {
        let dest = opts.install_dir.join(rel_path);
        if let Some(parent) = dest.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                let _ = tx.send(WorkerMsg::Done(Err(format!(
                    "Failed to create directory {}: {e}",
                    parent.display()
                ))));
                return;
            }
        }
        let mut last_err = None;
        for attempt in 0..10 {
            match fs::write(&dest, bytes) {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt == 5 && dest.exists() {
                        // Windows allows renaming a mapped executable even while its image handle drains
                        let backup = dest.with_extension("old");
                        let _ = fs::remove_file(&backup);
                        let _ = fs::rename(&dest, &backup);
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
        if let Some(e) = last_err {
            let _ = tx.send(WorkerMsg::Done(Err(format!(
                "Failed to write {}: {e}",
                dest.display()
            ))));
            return;
        }
    }
    let _ = tx.send(WorkerMsg::Log(format!(
        "  Extracted {} files to {}",
        PAYLOAD_FILES.len(),
        opts.install_dir.display()
    )));

    // Copy self as OpenA2DP-Uninstall.exe
    let uninstaller_path = opts.install_dir.join("OpenA2DP-Uninstall.exe");
    if let Ok(cur_exe) = std::env::current_exe() {
        let same = fs::canonicalize(&cur_exe)
            .ok()
            .zip(fs::canonicalize(&uninstaller_path).ok())
            .map(|(a, b)| a == b)
            .unwrap_or(false);
        if !same {
            if let Err(e) = fs::copy(&cur_exe, &uninstaller_path) {
                let _ = tx.send(WorkerMsg::Log(format!(
                    "  Warning: could not copy uninstaller: {e}"
                )));
            }
        }
    }

    // 3. Install test signing certificate & kernel drivers
    if opts.install_drivers {
        step(0.38, "Installing OpenA2DP driver certificate...");
        let cert_path = opts.install_dir.join("drivers").join("OpenA2dpTest.cer");
        if cert_path.exists() {
            let cert_esc = ps_escape(&cert_path.to_string_lossy());
            match run_ps(&format!(
                r#"
$ErrorActionPreference = 'Stop'
$cer = '{cert_esc}'
Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
Write-Output 'Certificate imported to Root & TrustedPublisher.'
"#
            )) {
                Ok(out) => {
                    if !out.is_empty() {
                        let _ = tx.send(WorkerMsg::Log(format!("  {out}")));
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Done(Err(format!(
                        "Failed to import driver certificate: {e}"
                    ))));
                    return;
                }
            }
        } else {
            let _ = tx.send(WorkerMsg::Log(
                "  Note: OpenA2dpTest.cer not found in payload; skipping cert import.".into(),
            ));
        }

        step(0.52, "Staging OpenA2dp.sys Bluetooth L2CAP driver...");
        let bt_inf = opts
            .install_dir
            .join("drivers")
            .join("bt")
            .join("OpenA2dp.inf");
        if bt_inf.exists() {
            let bt_inf_esc = ps_escape(&bt_inf.to_string_lossy());
            match run_ps(&format!(
                r#"
$out = pnputil /add-driver '{bt_inf_esc}' 2>&1 | Out-String
Write-Output $out.Trim()
if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 259 -and $LASTEXITCODE -ne 3010) {{
    throw "pnputil /add-driver OpenA2dp.inf exited with code $LASTEXITCODE"
}}
"#
            )) {
                Ok(out) => {
                    for line in out.lines().take(6) {
                        if !line.trim().is_empty() {
                            let _ = tx.send(WorkerMsg::Log(format!("  {}", line.trim())));
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Done(Err(format!(
                        "Failed to stage OpenA2dp.sys: {e}"
                    ))));
                    return;
                }
            }
        }

        step(0.66, "Installing OpenA2dpAudio.sys WaveRT audio driver...");
        let audio_inf = opts
            .install_dir
            .join("drivers")
            .join("audio")
            .join("OpenA2dpAudio.inf");
        if audio_inf.exists() {
            let audio_inf_esc = ps_escape(&audio_inf.to_string_lossy());
            let audio_ps = format!(
                r#"
$ErrorActionPreference = 'Stop'
$infPath = '{audio_inf_esc}'
pnputil /add-driver $infPath | Out-Null

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class OpenA2dpAudioSetup
{{
    [StructLayout(LayoutKind.Sequential)]
    public struct SP_DEVINFO_DATA
    {{
        public uint cbSize;
        public Guid ClassGuid;
        public uint DevInst;
        public IntPtr Reserved;
    }}

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid ClassGuid, IntPtr hwndParent);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool SetupDiCreateDeviceInfoW(IntPtr DeviceInfoSet, string DeviceName, ref Guid ClassGuid, string DeviceDescription, IntPtr hwndParent, uint CreationFlags, ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr DeviceInfoSet, ref SP_DEVINFO_DATA DeviceInfoData, uint Property, byte[] PropertyBuffer, uint PropertyBufferSize);

    [DllImport("setupapi.dll", SetLastError = true)]
    public static extern bool SetupDiCallClassInstaller(uint InstallFunction, IntPtr DeviceInfoSet, ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", SetLastError = true)]
    public static extern bool SetupDiDestroyDeviceInfoList(IntPtr DeviceInfoSet);

    [DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr hwndParent, string HardwareId, string FullInfPath, uint InstallFlags, out bool bRebootRequired);

    public static bool InstallOrUpdate(string hwId, string infPath, bool createNode)
    {{
        if (createNode) {{
            Guid cls = new Guid("4d36e96c-e325-11ce-bfc1-08002be10318"); // MEDIA
            IntPtr set = SetupDiCreateDeviceInfoList(ref cls, IntPtr.Zero);
            if (set == new IntPtr(-1)) throw new Exception("SetupDiCreateDeviceInfoList failed: " + Marshal.GetLastWin32Error());
            try {{
                SP_DEVINFO_DATA data = new SP_DEVINFO_DATA();
                data.cbSize = (uint)Marshal.SizeOf(typeof(SP_DEVINFO_DATA));
                if (!SetupDiCreateDeviceInfoW(set, "MEDIA", ref cls, "OpenA2DP Audio", IntPtr.Zero, 1, ref data))
                    throw new Exception("SetupDiCreateDeviceInfoW failed: " + Marshal.GetLastWin32Error());
                byte[] hwBytes = System.Text.Encoding.Unicode.GetBytes(hwId + "\0\0");
                if (!SetupDiSetDeviceRegistryPropertyW(set, ref data, 1, hwBytes, (uint)hwBytes.Length))
                    throw new Exception("SetupDiSetDeviceRegistryPropertyW failed: " + Marshal.GetLastWin32Error());
                if (!SetupDiCallClassInstaller(0x19, set, ref data))
                    throw new Exception("SetupDiCallClassInstaller failed: " + Marshal.GetLastWin32Error());
            }} finally {{
                SetupDiDestroyDeviceInfoList(set);
            }}
        }}
        bool reboot;
        if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hwId, infPath, 1, out reboot)) {{
            throw new Exception("UpdateDriverForPlugAndPlayDevicesW failed: " + Marshal.GetLastWin32Error());
        }}
        return reboot;
    }}
}}
"@

$existing = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object {{ $_.InstanceId -like 'ROOT\MEDIA\*' -and $_.FriendlyName -like '*OpenA2DP Audio*' }}
$needCreate = ($null -eq $existing)
$reboot = [OpenA2dpAudioSetup]::InstallOrUpdate('ROOT\OPENA2DP_AUDIO', $infPath, $needCreate)
if ($reboot) {{ Write-Output 'REBOOT_REQUIRED' }} else {{ Write-Output 'OK' }}
"#
            );
            match run_ps(&audio_ps) {
                Ok(out) => {
                    if out.contains("REBOOT_REQUIRED") {
                        reboot_recommended = true;
                        let _ = tx.send(WorkerMsg::Log(
                            "  OpenA2dpAudio.sys updated (Windows reboot recommended).".into(),
                        ));
                    } else {
                        let _ = tx.send(WorkerMsg::Log(
                            "  OpenA2dpAudio.sys installed & active.".into(),
                        ));
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Done(Err(format!(
                        "Failed to install OpenA2dpAudio.sys: {e}"
                    ))));
                    return;
                }
            }
        }
    }

    // 4. Register autostart Scheduled Task
    if opts.register_autostart {
        step(0.80, "Registering OpenA2DP-Service background autostart...");
        let svc_exe = opts.install_dir.join("a2dp-service.exe");
        let svc_esc = ps_escape(&svc_exe.to_string_lossy());
        let task_ps = format!(
            r#"
$ErrorActionPreference = 'Stop'
$taskName = 'OpenA2DP-Service'
Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
$currentUser = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name

$action = New-ScheduledTaskAction -Execute '{svc_esc}' -WorkingDirectory '{dir_esc}'
$triggerLogon = New-ScheduledTaskTrigger -AtLogOn -User $currentUser
$triggerLogon.Delay = 'PT5S'

$stateChangeClass = Get-CimClass -ClassName MSFT_TaskSessionStateChangeTrigger -Namespace Root/Microsoft/Windows/TaskScheduler
$triggerUnlock = New-CimInstance -CimClass $stateChangeClass -ClientOnly
$triggerUnlock.StateChange = 8
$triggerUnlock.UserId = $currentUser
$triggerUnlock.Enabled = $true

$settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -MultipleInstances IgnoreNew `
    -ExecutionTimeLimit (New-TimeSpan -Seconds 0) `
    -RestartCount 5 `
    -RestartInterval (New-TimeSpan -Minutes 1)

$principal = New-ScheduledTaskPrincipal -UserId $currentUser -LogonType Interactive -RunLevel Highest

Register-ScheduledTask `
    -TaskName $taskName `
    -Action $action `
    -Trigger @($triggerLogon, $triggerUnlock) `
    -Settings $settings `
    -Principal $principal `
    -Description 'OpenA2DP background Bluetooth audio streaming service' | Out-Null

Start-ScheduledTask -TaskName $taskName
Write-Output 'Scheduled task registered and started.'
"#
        );
        match run_ps(&task_ps) {
            Ok(out) => {
                if !out.is_empty() {
                    let _ = tx.send(WorkerMsg::Log(format!("  {out}")));
                }
            }
            Err(e) => {
                let _ = tx.send(WorkerMsg::Done(Err(format!(
                    "Failed to register OpenA2DP-Service autostart: {e}"
                ))));
                return;
            }
        }
    }

    // 5. Shortcuts & Windows Uninstall Registry entry
    step(0.92, "Creating shortcuts and registering in Windows Apps...");
    let ui_exe = opts.install_dir.join("a2dp-ui.exe");
    let icon_path = opts.install_dir.join("opena2dp.ico");
    let ui_esc = ps_escape(&ui_exe.to_string_lossy());
    let uninst_esc = ps_escape(&uninstaller_path.to_string_lossy());
    let icon_esc = ps_escape(&icon_path.to_string_lossy());
    let sm_flag = if opts.start_menu_shortcut {
        "$true"
    } else {
        "$false"
    };
    let dt_flag = if opts.desktop_shortcut {
        "$true"
    } else {
        "$false"
    };

    let reg_ps = format!(
        r#"
$ErrorActionPreference = 'Stop'
$shell = New-Object -ComObject WScript.Shell
$uiExe = '{ui_esc}'
$uninstExe = '{uninst_esc}'
$installDir = '{dir_esc}'
$icon = if (Test-Path '{icon_esc}') {{ '{icon_esc}' }} else {{ "$uiExe,0" }}

if ({sm_flag}) {{
    $smDir = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\OpenA2DP'
    New-Item -ItemType Directory -Path $smDir -Force | Out-Null
    $lnk = $shell.CreateShortcut((Join-Path $smDir 'OpenA2DP Dashboard.lnk'))
    $lnk.TargetPath = $uiExe
    $lnk.WorkingDirectory = $installDir
    $lnk.IconLocation = $icon
    $lnk.Description = 'OpenA2DP Bluetooth Hi-Res Audio Dashboard'
    $lnk.Save()

    $ulnk = $shell.CreateShortcut((Join-Path $smDir 'Uninstall OpenA2DP.lnk'))
    $ulnk.TargetPath = $uninstExe
    $ulnk.Arguments = '--uninstall'
    $ulnk.WorkingDirectory = $installDir
    $ulnk.IconLocation = $icon
    $ulnk.Description = 'Uninstall OpenA2DP'
    $ulnk.Save()
}}

if ({dt_flag}) {{
    $desktop = [Environment]::GetFolderPath('Desktop')
    $dlnk = $shell.CreateShortcut((Join-Path $desktop 'OpenA2DP Dashboard.lnk'))
    $dlnk.TargetPath = $uiExe
    $dlnk.WorkingDirectory = $installDir
    $dlnk.IconLocation = $icon
    $dlnk.Description = 'OpenA2DP Bluetooth Hi-Res Audio Dashboard'
    $dlnk.Save()
}}

$regPath = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\OpenA2DP'
New-Item -Path $regPath -Force | Out-Null
Set-ItemProperty -Path $regPath -Name 'DisplayName' -Value 'OpenA2DP'
Set-ItemProperty -Path $regPath -Name 'DisplayVersion' -Value '{APP_VERSION}'
Set-ItemProperty -Path $regPath -Name 'Publisher' -Value 'OpenA2DP Project'
Set-ItemProperty -Path $regPath -Name 'URLInfoAbout' -Value 'https://github.com/Chijok/Open-A2DP'
Set-ItemProperty -Path $regPath -Name 'InstallLocation' -Value $installDir
Set-ItemProperty -Path $regPath -Name 'DisplayIcon' -Value $icon
Set-ItemProperty -Path $regPath -Name 'UninstallString' -Value "`"$uninstExe`" --uninstall"
Set-ItemProperty -Path $regPath -Name 'NoModify' -Value 1 -Type DWord
Set-ItemProperty -Path $regPath -Name 'NoRepair' -Value 1 -Type DWord
Write-Output 'Shortcuts and Add/Remove Programs entry created.'
"#
    );

    if let Err(e) = run_ps(&reg_ps) {
        let _ = tx.send(WorkerMsg::Done(Err(format!(
            "Failed to register shortcuts/uninstall entry: {e}"
        ))));
        return;
    }

    step(1.0, "OpenA2DP installation completed!");
    let _ = tx.send(WorkerMsg::Done(Ok(FinishInfo {
        reboot_recommended,
        installed_ui_path: Some(ui_exe),
        cleanup_dir_on_exit: None,
    })));
}

fn run_uninstall(install_dir: PathBuf, remove_user_data: bool, tx: mpsc::Sender<WorkerMsg>) {
    let step = |p: f32, msg: &str| {
        let _ = tx.send(WorkerMsg::Progress(p, msg.to_string()));
        let _ = tx.send(WorkerMsg::Log(format!("[{:>3}%] {}", (p * 100.0) as u32, msg)));
    };

    step(0.15, "Stopping OpenA2DP service and removing autostart...");
    let _ = run_ps(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
Stop-ScheduledTask -TaskName 'OpenA2DP-Service'
Unregister-ScheduledTask -TaskName 'OpenA2DP-Service' -Confirm:$false
Get-Process -Name 'a2dp-service','a2dp-ui' | Stop-Process -Force
Start-Sleep -Milliseconds 400
"#,
    );

    step(0.45, "Removing OpenA2DP kernel drivers...");
    let drv_res = run_ps(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
$audioDevs = Get-PnpDevice | Where-Object { $_.InstanceId -like 'ROOT\MEDIA\*' -and $_.FriendlyName -like '*OpenA2DP Audio*' }
foreach ($d in $audioDevs) {
    pnputil /remove-device $d.InstanceId | Out-Null
}
$lines = pnputil /enum-drivers
$curOem = $null
foreach ($line in $lines) {
    if ($line -match 'Published Name\s*:\s*(oem\d+\.inf)') {
        $curOem = $matches[1]
    } elseif ($curOem -and ($line -match 'opena2dp\.inf' -or $line -match 'opena2dpaudio\.inf')) {
        pnputil /delete-driver $curOem /uninstall /force | Out-Null
        Write-Output "Removed driver package $curOem"
        $curOem = $null
    }
}
"#,
    );
    if let Ok(out) = drv_res {
        for line in out.lines() {
            if !line.trim().is_empty() {
                let _ = tx.send(WorkerMsg::Log(format!("  {}", line.trim())));
            }
        }
    }

    step(0.75, "Removing shortcuts and Windows Apps registration...");
    let _ = run_ps(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
$smDir = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\OpenA2DP'
if (Test-Path $smDir) { Remove-Item $smDir -Recurse -Force }
$desktopLnk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'OpenA2DP Dashboard.lnk'
if (Test-Path $desktopLnk) { Remove-Item $desktopLnk -Force }
Remove-Item 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\OpenA2DP' -Recurse -Force
"#,
    );

    if remove_user_data {
        step(0.88, "Deleting %APPDATA%\\OpenA2DP profiles and logs...");
        let _ = fs::remove_dir_all(appdata_dir());
    }

    step(1.0, "OpenA2DP has been uninstalled.");
    let _ = tx.send(WorkerMsg::Done(Ok(FinishInfo {
        reboot_recommended: false,
        installed_ui_path: None,
        cleanup_dir_on_exit: Some(install_dir),
    })));
}

#[cfg(windows)]
fn schedule_dir_cleanup(dir: &Path) {
    let dir_str = dir.to_string_lossy();
    let _ = Command::new("cmd.exe")
        .args([
            "/C",
            &format!("ping 127.0.0.1 -n 3 >nul & rmdir /s /q \"{dir_str}\""),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(not(windows))]
fn schedule_dir_cleanup(_dir: &Path) {}

struct InstallerApp {
    mode: AppMode,
    stage: WizardStage,
    logo_tex: Option<TextureHandle>,
    install_dir: String,
    test_signing_enabled: Option<bool>,
    test_signing_just_enabled: bool,
    test_signing_error: Option<String>,
    install_drivers: bool,
    register_autostart: bool,
    start_menu_shortcut: bool,
    desktop_shortcut: bool,
    launch_after_install: bool,
    remove_user_data: bool,
    progress: f32,
    status_line: String,
    logs: Vec<String>,
    rx: Option<mpsc::Receiver<WorkerMsg>>,
    finish_result: Option<Result<FinishInfo, String>>,
}

impl InstallerApp {
    fn new(cc: &eframe::CreationContext<'_>, mode: AppMode) -> Self {
        let logo_tex = if ICON_64_RGBA.len() == 64 * 64 * 4 {
            let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], ICON_64_RGBA);
            Some(cc.egui_ctx.load_texture("opena2dp_logo", img, egui::TextureOptions::LINEAR))
        } else {
            None
        };

        let install_dir = if mode == AppMode::Uninstall {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
                .unwrap_or_else(default_install_dir)
        } else {
            default_install_dir()
        };

        Self {
            mode,
            stage: WizardStage::Configure,
            logo_tex,
            install_dir,
            test_signing_enabled: check_test_signing(),
            test_signing_just_enabled: false,
            test_signing_error: None,
            install_drivers: true,
            register_autostart: true,
            start_menu_shortcut: true,
            desktop_shortcut: false,
            launch_after_install: true,
            remove_user_data: false,
            progress: 0.0,
            status_line: String::new(),
            logs: Vec::new(),
            rx: None,
            finish_result: None,
        }
    }

    fn start_install(&mut self) {
        self.stage = WizardStage::Running;
        self.progress = 0.02;
        self.status_line = "Starting installation...".into();
        self.logs.clear();
        let (tx, rx) = mpsc::channel();
        let opts = InstallOptions {
            install_dir: PathBuf::from(self.install_dir.trim()),
            install_drivers: self.install_drivers,
            register_autostart: self.register_autostart,
            start_menu_shortcut: self.start_menu_shortcut,
            desktop_shortcut: self.desktop_shortcut,
            test_signing_just_enabled: self.test_signing_just_enabled,
        };
        thread::spawn(move || run_install(opts, tx));
        self.rx = Some(rx);
    }

    fn start_uninstall(&mut self) {
        self.stage = WizardStage::Running;
        self.progress = 0.05;
        self.status_line = "Removing OpenA2DP...".into();
        self.logs.clear();
        let (tx, rx) = mpsc::channel();
        let dir = PathBuf::from(self.install_dir.trim());
        let remove_data = self.remove_user_data;
        thread::spawn(move || run_uninstall(dir, remove_data, tx));
        self.rx = Some(rx);
    }
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_DARK;
    visuals.panel_fill = BG_DARK;
    visuals.faint_bg_color = BG_CARD;
    visuals.extreme_bg_color = BG_LOG;
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(28, 35, 44);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 48, 60);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.bg_fill = Color32::from_rgb(46, 58, 72);
    visuals.selection.bg_fill = ACCENT.linear_multiply(0.25);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    ctx.set_visuals(visuals);
    ctx.style_mut(|s| s.interaction.selectable_labels = false);
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(rx) = &self.rx {
            let mut finished = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    WorkerMsg::Log(line) => self.logs.push(line),
                    WorkerMsg::Progress(p, text) => {
                        self.progress = p;
                        self.status_line = text;
                    }
                    WorkerMsg::Done(res) => {
                        self.finish_result = Some(res);
                        self.stage = WizardStage::Finished;
                        finished = true;
                    }
                }
            }
            if finished {
                self.rx = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
        }

        apply_dark_theme(ctx);

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_DARK).inner_margin(Margin::same(24)))
            .show(ctx, |ui| {
                // Header
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo_tex {
                        ui.image((tex.id(), Vec2::splat(42.0)));
                        ui.add_space(10.0);
                    }
                    ui.vertical(|ui| {
                        let title = match self.mode {
                            AppMode::Install => format!("OpenA2DP Setup  v{APP_VERSION}"),
                            AppMode::Uninstall => format!("Uninstall OpenA2DP  v{APP_VERSION}"),
                        };
                        ui.label(
                            RichText::new(title)
                                .font(FontId::proportional(20.0))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Native Windows 11 Hi-Res Bluetooth A2DP Driver & Service")
                                .font(FontId::proportional(12.5))
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(18.0);

                match self.stage {
                    WizardStage::Configure => self.ui_configure(ui),
                    WizardStage::Running => self.ui_running(ui),
                    WizardStage::Finished => self.ui_finished(ui, ctx),
                }
            });
    }
}

impl InstallerApp {
    fn ui_configure(&mut self, ui: &mut egui::Ui) {
        if self.mode == AppMode::Uninstall {
            Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("This will remove OpenA2DP binaries, autostart task, shortcuts, and kernel drivers.")
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!("Install folder: {}", self.install_dir))
                            .small()
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(12.0);
                    ui.checkbox(
                        &mut self.remove_user_data,
                        format!(
                            "Also delete saved headphone profiles & logs ({})",
                            appdata_dir().display()
                        ),
                    );
                });

            ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Uninstall OpenA2DP")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ERR_RED)
                            .min_size(Vec2::new(165.0, 36.0))
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        self.start_uninstall();
                    }
                });
            });
            return;
        }

        // Install Mode: Test Signing status card
        if self.test_signing_enabled == Some(false) {
            Frame::new()
                .fill(Color32::from_rgb(42, 33, 18))
                .stroke(Stroke::new(1.0_f32, WARN_AMBER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Windows Test Signing Mode is currently OFF")
                                    .strong()
                                    .color(WARN_AMBER),
                            );
                            ui.label(
                                RichText::new("Required for self-signed OpenA2dp.sys & OpenA2dpAudio.sys kernel drivers.")
                                    .small()
                                    .color(TEXT_PRIMARY),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Enable Test Signing")
                                            .strong()
                                            .color(ACCENT_TEXT),
                                    )
                                    .fill(WARN_AMBER)
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                            {
                                match enable_test_signing() {
                                    Ok(()) => {
                                        self.test_signing_enabled = Some(true);
                                        self.test_signing_just_enabled = true;
                                        self.test_signing_error = None;
                                    }
                                    Err(e) => {
                                        self.test_signing_error = Some(e);
                                    }
                                }
                            }
                        });
                    });
                    if let Some(err) = &self.test_signing_error {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "Could not enable Test Signing (disable Secure Boot in BIOS if blocked): {err}"
                            ))
                            .small()
                            .color(ERR_RED),
                        );
                    }
                });
            ui.add_space(12.0);
        } else if self.test_signing_enabled == Some(true) {
            let msg = if self.test_signing_just_enabled {
                "Test Signing enabled (reboot required after installation)"
            } else {
                "Windows Test Signing Mode is enabled — ready for kernel drivers"
            };
            ui.horizontal(|ui| {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 14.0), egui::Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 4.0, ACCENT);
                ui.label(RichText::new(msg).small().color(ACCENT));
            });
            ui.add_space(10.0);
        }

        // Paths card
        Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Installation folder (Program Files)")
                        .small()
                        .color(TEXT_MUTED),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.install_dir)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "User profiles & logs:  {}",
                        appdata_dir().display()
                    ))
                    .small()
                    .color(TEXT_MUTED),
                );
            });

        ui.add_space(12.0);

        // Components card
        Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.checkbox(
                    &mut self.install_drivers,
                    "Install & stage kernel drivers (OpenA2dp.sys + OpenA2dpAudio.sys)",
                );
                ui.checkbox(
                    &mut self.register_autostart,
                    "Register background autostart service (Windows Task Scheduler)",
                );
                ui.checkbox(&mut self.start_menu_shortcut, "Create Start Menu shortcut");
                ui.checkbox(&mut self.desktop_shortcut, "Create Desktop shortcut");
                ui.checkbox(
                    &mut self.launch_after_install,
                    "Launch OpenA2DP Dashboard after installation",
                );
            });

        ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let can_install = !self.install_dir.trim().is_empty();
                if ui
                    .add_enabled(
                        can_install,
                        egui::Button::new(
                            RichText::new("Install OpenA2DP")
                                .strong()
                                .color(ACCENT_TEXT),
                        )
                        .fill(ACCENT)
                        .min_size(Vec2::new(160.0, 36.0))
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    self.start_install();
                }
            });
        });
    }

    fn ui_running(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(&self.status_line)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(8.0);
        ui.add(
            egui::ProgressBar::new(self.progress)
                .fill(ACCENT)
                .desired_height(10.0)
                .corner_radius(CornerRadius::same(5)),
        );
        ui.add_space(14.0);

        Frame::new()
            .fill(BG_LOG)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .max_height(210.0)
                    .show(ui, |ui| {
                        for line in &self.logs {
                            ui.label(
                                RichText::new(line)
                                    .font(FontId::monospace(11.5))
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
            });
    }

    fn ui_finished(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut launch_ui_path: Option<PathBuf> = None;
        let mut cleanup_dir: Option<PathBuf> = None;
        let mut reboot_needed = false;

        match &self.finish_result {
            Some(Ok(info)) => {
                reboot_needed = info.reboot_recommended;
                launch_ui_path = info.installed_ui_path.clone();
                cleanup_dir = info.cleanup_dir_on_exit.clone();

                let heading = match self.mode {
                    AppMode::Install => "OpenA2DP installed successfully",
                    AppMode::Uninstall => "OpenA2DP uninstalled successfully",
                };
                ui.label(
                    RichText::new(heading)
                        .font(FontId::proportional(16.0))
                        .strong()
                        .color(ACCENT),
                );
                if reboot_needed {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "A Windows restart is recommended so Test Signing and updated kernel drivers load cleanly.",
                        )
                        .color(WARN_AMBER),
                    );
                }
            }
            Some(Err(err)) => {
                ui.label(
                    RichText::new("Operation failed")
                        .font(FontId::proportional(16.0))
                        .strong()
                        .color(ERR_RED),
                );
                ui.add_space(4.0);
                ui.label(RichText::new(err).color(TEXT_PRIMARY));
            }
            None => {}
        }

        ui.add_space(10.0);
        Frame::new()
            .fill(BG_LOG)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .max_height(185.0)
                    .show(ui, |ui| {
                        for line in &self.logs {
                            ui.label(
                                RichText::new(line)
                                    .font(FontId::monospace(11.5))
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
            });

        ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Finish")
                                .strong()
                                .color(ACCENT_TEXT),
                        )
                        .fill(ACCENT)
                        .min_size(Vec2::new(120.0, 36.0))
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    if self.mode == AppMode::Install && self.launch_after_install {
                        if let Some(ui_path) = &launch_ui_path {
                            let _ = Command::new(ui_path).spawn();
                        }
                    }
                    if let Some(dir) = &cleanup_dir {
                        schedule_dir_cleanup(dir);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }

                if reboot_needed {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Restart PC Now")
                                    .strong()
                                    .color(ACCENT_TEXT),
                            )
                            .fill(WARN_AMBER)
                            .min_size(Vec2::new(140.0, 36.0))
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        #[cfg(windows)]
                        let _ = Command::new("shutdown.exe")
                            .args(["/r", "/t", "5"])
                            .creation_flags(CREATE_NO_WINDOW)
                            .spawn();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            });
        });
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let exe_is_uninstaller = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
        .map(|n| n.contains("uninstall"))
        .unwrap_or(false);

    let mode = if args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall")) || exe_is_uninstaller {
        AppMode::Uninstall
    } else {
        AppMode::Install
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([600.0, 445.0])
        .with_min_inner_size([540.0, 415.0])
        .with_resizable(false)
        .with_title(match mode {
            AppMode::Install => format!("OpenA2DP Setup v{APP_VERSION}"),
            AppMode::Uninstall => format!("Uninstall OpenA2DP v{APP_VERSION}"),
        });

    if ICON_64_RGBA.len() == 64 * 64 * 4 {
        viewport = viewport.with_icon(egui::IconData {
            rgba: ICON_64_RGBA.to_vec(),
            width: 64,
            height: 64,
        });
    }

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "OpenA2DP Setup",
        options,
        Box::new(move |cc| Ok(Box::new(InstallerApp::new(cc, mode)))),
    )
}
