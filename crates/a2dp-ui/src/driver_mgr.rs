//! Per-device Windows Bluetooth A2DP driver manager for OpenA2DP Dashboard.
//! Lists all paired A2DP headphones across Bluetooth & MEDIA classes (both OpenA2DP and Microsoft A2dp Source)
//! and switches an individual headphone via elevated Win32 DiInstallDevice + AVRCP Transport toggle.

use serde::Deserialize;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Deserialize)]
pub struct PnpA2dpDevice {
    pub name: String,
    pub instance_id: String,
    pub bt_mac: String,
    pub provider: String,
    pub version: String,
    pub is_opena2dp: bool,
    pub avrcp_state: String,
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
pub fn list_pnp_a2dp_devices() -> Result<Vec<PnpA2dpDevice>, String> {
    let ps = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$allBt = @(Get-PnpDevice -Class Bluetooth)
# Query across BOTH Bluetooth and MEDIA classes because Microsoft Bluetooth A2dp Source lives in MEDIA!
$devs = @(Get-PnpDevice | Where-Object { $_.InstanceId -like 'BTHENUM\{0000110B-*' })
$out = @()
foreach ($d in $devs) {
    $provider = (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName 'DEVPKEY_Device_DriverProvider').Data
    $version = (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName 'DEVPKEY_Device_DriverVersion').Data

    $mac = ''
    if ($d.InstanceId -match '([0-9A-Fa-f]{12})_') { $mac = $matches[1].ToLower() }
    elseif ($d.InstanceId -match '([0-9A-Fa-f]{12})$') { $mac = $matches[1].ToLower() }

    $btName = $d.FriendlyName
    if ($mac) {
        $rootBt = $allBt | Where-Object { $_.InstanceId -like "BTHENUM\DEV_$($mac.ToUpper())*" } | Select-Object -First 1
        if ($rootBt -and $rootBt.FriendlyName) { $btName = $rootBt.FriendlyName }
    }

    $avrcp = @()
    if ($mac) {
        $avrcp = @($allBt | Where-Object {
            ($_.InstanceId -like 'BTHENUM\{0000110C-*' -or $_.InstanceId -like 'BTHENUM\{0000110E-*') -and
            ($_.InstanceId -like "*$($mac.ToUpper())*")
        })
    }
    $avrcpState = if ($avrcp.Count -eq 0) { 'N/A' } elseif ($avrcp | Where-Object { $_.Status -eq 'Error' -or $_.Problem -eq 'CM_PROB_DISABLED' }) { 'OpenA2DP AVRCP' } else { 'Windows AVRCP' }
    $isOpen = ($provider -eq 'OpenA2DP Project') -or ($d.FriendlyName -like '*OpenA2DP*')
    $provStr = if ($provider) { [string]$provider } elseif ($isOpen) { 'OpenA2DP Project' } else { 'Microsoft' }

    $out += [PSCustomObject]@{
        name        = [string]$btName
        instance_id = [string]$d.InstanceId
        bt_mac      = [string]$mac
        provider    = $provStr
        version     = [string]$version
        is_opena2dp = [bool]$isOpen
        avrcp_state = [string]$avrcpState
    }
}
if ($out.Count -eq 0) {
    Write-Output '[]'
} elseif ($out.Count -eq 1) {
    Write-Output ('[' + ($out[0] | ConvertTo-Json -Depth 3 -Compress) + ']')
} else {
    Write-Output ($out | ConvertTo-Json -Depth 3 -Compress)
}
"#;

    let encoded = encode_ps_utf16le_base64(ps);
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
        .map_err(|e| format!("Failed to query PnP devices: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let json_slice = match stdout.find('[') {
        Some(idx) => &stdout[idx..],
        None => {
            if stdout.is_empty() {
                return Ok(Vec::new());
            }
            return Err(format!("Unexpected PnP output: {}", &stdout[..stdout.len().min(120)]));
        }
    };
    serde_json::from_str::<Vec<PnpA2dpDevice>>(json_slice)
        .map_err(|e| format!("Failed to parse PnP JSON: {e}"))
}

#[cfg(not(windows))]
pub fn list_pnp_a2dp_devices() -> Result<Vec<PnpA2dpDevice>, String> {
    Ok(Vec::new())
}

#[cfg(windows)]
pub fn switch_device_driver(instance_id: &str, to_opena2dp: bool) -> Result<String, String> {
    let temp_dir = std::env::temp_dir();
    let script_path = temp_dir.join("opena2dp_ui_switch_driver.ps1");
    let result_path = temp_dir.join("opena2dp_ui_switch_result.txt");
    let _ = std::fs::remove_file(&result_path);

    let to_open_lit = if to_opena2dp { "$true" } else { "$false" };
    let safe_instance = instance_id.replace('\'', "''");
    let safe_result = result_path.to_string_lossy().replace('\'', "''");

    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$resultFile = '{safe_result}'
try {{
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class OpenA2dpUiSwitcher
{{
    private const uint SPDIT_COMPATDRIVER = 2;

    [StructLayout(LayoutKind.Sequential)]
    public struct SP_DEVINFO_DATA
    {{
        public uint cbSize;
        public Guid ClassGuid;
        public uint DevInst;
        public IntPtr Reserved;
    }}

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct SP_DRVINFO_DATA_W
    {{
        public uint cbSize;
        public uint DriverType;
        public IntPtr Reserved;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
        public string Description;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
        public string MfgName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
        public string ProviderName;
        public long DriverDate;
        public ulong DriverVersion;
    }}

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern IntPtr SetupDiCreateDeviceInfoList(IntPtr ClassGuid, IntPtr hwndParent);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiOpenDeviceInfoW(IntPtr s, string id, IntPtr p, uint f, ref SP_DEVINFO_DATA d);
    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiBuildDriverInfoList(IntPtr s, ref SP_DEVINFO_DATA d, uint t);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiEnumDriverInfoW(IntPtr s, ref SP_DEVINFO_DATA d, uint t, uint i, ref SP_DRVINFO_DATA_W drv);
    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiDestroyDriverInfoList(IntPtr s, ref SP_DEVINFO_DATA d, uint t);
    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiDestroyDeviceInfoList(IntPtr s);
    [DllImport("newdev.dll", SetLastError = true)]
    private static extern bool DiInstallDevice(IntPtr p, IntPtr s, ref SP_DEVINFO_DATA d, ref SP_DRVINFO_DATA_W drv, uint f, out bool r);

    public static string Switch(string instanceId, bool toOpenA2dp)
    {{
        IntPtr set = SetupDiCreateDeviceInfoList(IntPtr.Zero, IntPtr.Zero);
        if (set == new IntPtr(-1)) throw new Exception("SetupDiCreateDeviceInfoList failed: " + Marshal.GetLastWin32Error());
        try {{
            SP_DEVINFO_DATA dev = new SP_DEVINFO_DATA();
            dev.cbSize = (uint)Marshal.SizeOf(typeof(SP_DEVINFO_DATA));
            if (!SetupDiOpenDeviceInfoW(set, instanceId, IntPtr.Zero, 0, ref dev))
                throw new Exception("SetupDiOpenDeviceInfoW failed: " + Marshal.GetLastWin32Error());
            if (!SetupDiBuildDriverInfoList(set, ref dev, SPDIT_COMPATDRIVER))
                throw new Exception("SetupDiBuildDriverInfoList failed: " + Marshal.GetLastWin32Error());
            try {{
                bool found = false;
                SP_DRVINFO_DATA_W best = new SP_DRVINFO_DATA_W();
                uint idx = 0;
                while (true) {{
                    SP_DRVINFO_DATA_W drv = new SP_DRVINFO_DATA_W();
                    drv.cbSize = (uint)Marshal.SizeOf(typeof(SP_DRVINFO_DATA_W));
                    if (!SetupDiEnumDriverInfoW(set, ref dev, SPDIT_COMPATDRIVER, idx, ref drv)) break;
                    idx++;
                    bool matches;
                    if (toOpenA2dp) {{
                        matches = string.Equals(drv.ProviderName, "OpenA2DP Project", StringComparison.OrdinalIgnoreCase);
                    }} else {{
                        matches = string.Equals(drv.ProviderName, "Microsoft", StringComparison.OrdinalIgnoreCase)
                            && drv.Description != null
                            && drv.Description.IndexOf("A2dp", StringComparison.OrdinalIgnoreCase) >= 0;
                    }}
                    if (matches && (!found || drv.DriverVersion > best.DriverVersion)) {{ best = drv; found = true; }}
                }}
                if (!found) throw new Exception(toOpenA2dp ? "OpenA2DP driver not found in Driver Store." : "Microsoft Bluetooth A2dp Source driver not found.");
                bool reboot;
                if (!DiInstallDevice(IntPtr.Zero, set, ref dev, ref best, 0, out reboot))
                    throw new Exception("DiInstallDevice failed: " + Marshal.GetLastWin32Error());
                return best.Description + (reboot ? " (reboot recommended)" : "");
            }} finally {{ SetupDiDestroyDriverInfoList(set, ref dev, SPDIT_COMPATDRIVER); }}
        }} finally {{ SetupDiDestroyDeviceInfoList(set); }}
    }}
}}
"@

$inst = '{safe_instance}'
$res = [OpenA2dpUiSwitcher]::Switch($inst, {to_open_lit})

$mac = ''
if ($inst -match '([0-9A-Fa-f]{{12}})_') {{ $mac = $matches[1].ToUpper() }}
elseif ($inst -match '([0-9A-Fa-f]{{12}})$') {{ $mac = $matches[1].ToUpper() }}
if ($mac) {{
    $avrcp = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue | Where-Object {{
        ($_.InstanceId -like 'BTHENUM\{{0000110C-*' -or $_.InstanceId -like 'BTHENUM\{{0000110E-*') -and
        ($_.InstanceId -like "*$mac*")
    }})
    foreach ($av in $avrcp) {{
        if ({to_open_lit}) {{
            Disable-PnpDevice -InstanceId $av.InstanceId -Confirm:$false -ErrorAction SilentlyContinue
        }} else {{
            Enable-PnpDevice -InstanceId $av.InstanceId -Confirm:$false -ErrorAction SilentlyContinue
        }}
    }}
}}
[System.IO.File]::WriteAllText($resultFile, "OK:$res")
}} catch {{
    [System.IO.File]::WriteAllText($resultFile, "ERR:$($_.Exception.Message)")
}}
"#
    );

    std::fs::write(&script_path, script)
        .map_err(|e| format!("Failed to write temp driver switch script: {e}"))?;

    let safe_script = script_path.to_string_lossy().replace('\'', "''");
    let elevate_cmd = format!(
        "Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','{safe_script}'"
    );

    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &elevate_cmd,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Failed to launch elevated driver switcher: {e}"))?;

    if !status.success() {
        return Err("Driver switch canceled (UAC declined).".into());
    }

    let raw = std::fs::read_to_string(&result_path)
        .map_err(|_| "Driver switch did not complete (UAC declined or blocked).".to_string())?;
    let _ = std::fs::remove_file(&script_path);
    let _ = std::fs::remove_file(&result_path);

    if let Some(msg) = raw.strip_prefix("OK:") {
        Ok(msg.trim().to_string())
    } else if let Some(err) = raw.strip_prefix("ERR:") {
        Err(err.trim().to_string())
    } else {
        Ok("Driver updated.".into())
    }
}

#[cfg(not(windows))]
pub fn switch_device_driver(_instance_id: &str, _to_opena2dp: bool) -> Result<String, String> {
    Err("Driver switching is only supported on Windows.".into())
}
