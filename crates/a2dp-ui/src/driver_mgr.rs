//! Per-device Windows Bluetooth A2DP driver manager for OpenA2DP Dashboard.
//! Lists all paired A2DP headphones across Bluetooth & MEDIA classes (both OpenA2DP and Microsoft A2dp Source)
//! using native Win32 cfgmgr32.dll (< 5 ms, zero PowerShell startup delay)
//! and switches an individual headphone via elevated Win32 DiInstallDevice + AVRCP Transport toggle.

use std::process::Command;

#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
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
mod cfgmgr32_ffi {
    use std::ptr::null_mut;

    pub const CR_SUCCESS: u32 = 0;
    pub const CR_BUFFER_SMALL: u32 = 0x0000_001A;
    pub const CM_GETIDLIST_FILTER_ENUMERATOR: u32 = 0x0000_0001;
    pub const CM_LOCATE_DEVNODE_PHANTOM: u32 = 0x0000_0001;
    pub const DN_HAS_PROBLEM: u32 = 0x0000_0400;
    pub const CM_PROB_DISABLED: u32 = 22;
    pub const CONFIGFLAG_DISABLED: u32 = 0x0000_0001;
    pub const DEVPROP_TYPE_UINT32: u32 = 0x0000_0007;
    pub const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub struct Guid {
        pub data1: u32,
        pub data2: u16,
        pub data3: u16,
        pub data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub struct DevPropKey {
        pub fmtid: Guid,
        pub pid: u32,
    }

    // {A45C254E-DF1C-4EFD-8020-67D146A850E0}
    const GUID_DEVPROP_DEVICE: Guid = Guid {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    };

    // {A8B865DD-2E3D-4094-AD97-E593A70C75D6}
    const GUID_DEVPROP_DRIVER: Guid = Guid {
        data1: 0xA8B8_65DD,
        data2: 0x2E3D,
        data3: 0x4094,
        data4: [0xAD, 0x97, 0xE5, 0x93, 0xA7, 0x0C, 0x75, 0xD6],
    };

    pub const DEVPKEY_DEVICE_DEVICE_DESC: DevPropKey = DevPropKey {
        fmtid: GUID_DEVPROP_DEVICE,
        pid: 2,
    };
    pub const DEVPKEY_DEVICE_CONFIG_FLAGS: DevPropKey = DevPropKey {
        fmtid: GUID_DEVPROP_DEVICE,
        pid: 12,
    };
    pub const DEVPKEY_DEVICE_FRIENDLY_NAME: DevPropKey = DevPropKey {
        fmtid: GUID_DEVPROP_DEVICE,
        pid: 14,
    };
    pub const DEVPKEY_DEVICE_DRIVER_VERSION: DevPropKey = DevPropKey {
        fmtid: GUID_DEVPROP_DRIVER,
        pid: 3,
    };
    pub const DEVPKEY_DEVICE_DRIVER_PROVIDER: DevPropKey = DevPropKey {
        fmtid: GUID_DEVPROP_DRIVER,
        pid: 9,
    };

    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Get_Device_ID_List_SizeW(
            pul_len: *mut u32,
            psz_filter: *const u16,
            ul_flags: u32,
        ) -> u32;
        fn CM_Get_Device_ID_ListW(
            psz_filter: *const u16,
            buffer: *mut u16,
            buffer_len: u32,
            ul_flags: u32,
        ) -> u32;
        fn CM_Locate_DevNodeW(
            pdn_dev_inst: *mut u32,
            p_device_id: *const u16,
            ul_flags: u32,
        ) -> u32;
        fn CM_Get_DevNode_PropertyW(
            dn_dev_inst: u32,
            property_key: *const DevPropKey,
            property_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: *mut u32,
            ul_flags: u32,
        ) -> u32;
        fn CM_Get_DevNode_Status(
            pul_status: *mut u32,
            pul_problem_number: *mut u32,
            dn_dev_inst: u32,
            ul_flags: u32,
        ) -> u32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Enumerates all PnP device instance IDs under the given enumerator (present + phantom).
    pub fn list_enumerator_device_ids(enumerator: &str) -> Result<Vec<String>, String> {
        let filter_w = to_wide_null(enumerator);
        let mut len: u32 = 0;
        let cr = unsafe {
            CM_Get_Device_ID_List_SizeW(
                &mut len,
                filter_w.as_ptr(),
                CM_GETIDLIST_FILTER_ENUMERATOR,
            )
        };
        if cr != CR_SUCCESS {
            return Err(format!("CM_Get_Device_ID_List_SizeW failed (CR={cr:#x})"));
        }
        if len <= 1 {
            return Ok(Vec::new());
        }

        let mut buf = vec![0u16; len as usize];
        let cr = unsafe {
            CM_Get_Device_ID_ListW(
                filter_w.as_ptr(),
                buf.as_mut_ptr(),
                len,
                CM_GETIDLIST_FILTER_ENUMERATOR,
            )
        };
        if cr != CR_SUCCESS {
            return Err(format!("CM_Get_Device_ID_ListW failed (CR={cr:#x})"));
        }

        let mut ids = Vec::new();
        let mut start = 0usize;
        while start < buf.len() {
            if buf[start] == 0 {
                break;
            }
            let mut end = start;
            while end < buf.len() && buf[end] != 0 {
                end += 1;
            }
            ids.push(String::from_utf16_lossy(&buf[start..end]));
            start = end + 1;
        }
        Ok(ids)
    }

    pub fn locate_devnode(instance_id: &str) -> Option<u32> {
        let id_w = to_wide_null(instance_id);
        let mut devinst: u32 = 0;
        let cr = unsafe {
            CM_Locate_DevNodeW(&mut devinst, id_w.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM)
        };
        if cr == CR_SUCCESS {
            Some(devinst)
        } else {
            None
        }
    }

    pub fn get_devnode_string_prop(devinst: u32, key: &DevPropKey) -> Option<String> {
        let mut prop_type: u32 = 0;
        let mut size_bytes: u32 = 0;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                devinst,
                key,
                &mut prop_type,
                null_mut(),
                &mut size_bytes,
                0,
            )
        };
        if (cr != CR_BUFFER_SMALL && cr != CR_SUCCESS) || size_bytes == 0 {
            return None;
        }

        let mut buf = vec![0u16; (size_bytes as usize + 1) / 2];
        let mut actual_bytes = (buf.len() * 2) as u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                devinst,
                key,
                &mut prop_type,
                buf.as_mut_ptr() as *mut u8,
                &mut actual_bytes,
                0,
            )
        };
        if cr != CR_SUCCESS || prop_type != DEVPROP_TYPE_STRING {
            return None;
        }

        let u16_len = (actual_bytes as usize / 2).min(buf.len());
        let slice = &buf[..u16_len];
        let trimmed_len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let s = String::from_utf16_lossy(&slice[..trimmed_len])
            .trim()
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    pub fn get_devnode_u32_prop(devinst: u32, key: &DevPropKey) -> Option<u32> {
        let mut prop_type: u32 = 0;
        let mut val: u32 = 0;
        let mut size_bytes: u32 = std::mem::size_of::<u32>() as u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                devinst,
                key,
                &mut prop_type,
                (&mut val as *mut u32) as *mut u8,
                &mut size_bytes,
                0,
            )
        };
        if cr == CR_SUCCESS && prop_type == DEVPROP_TYPE_UINT32 {
            Some(val)
        } else {
            None
        }
    }

    pub fn get_devnode_display_name(devinst: u32) -> String {
        get_devnode_string_prop(devinst, &DEVPKEY_DEVICE_FRIENDLY_NAME)
            .or_else(|| get_devnode_string_prop(devinst, &DEVPKEY_DEVICE_DEVICE_DESC))
            .unwrap_or_default()
    }

    pub fn is_devnode_disabled_or_error(devinst: u32) -> bool {
        let mut status: u32 = 0;
        let mut problem: u32 = 0;
        let cr = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, devinst, 0) };
        if cr == CR_SUCCESS {
            if problem == CM_PROB_DISABLED || (status & DN_HAS_PROBLEM) != 0 {
                return true;
            }
        }
        if let Some(flags) = get_devnode_u32_prop(devinst, &DEVPKEY_DEVICE_CONFIG_FLAGS) {
            if (flags & CONFIGFLAG_DISABLED) != 0 {
                return true;
            }
        }
        false
    }
}

#[cfg(windows)]
fn extract_bt_mac(instance_id: &str) -> String {
    let bytes = instance_id.as_bytes();
    // Match ([0-9A-Fa-f]{12})_ first
    if bytes.len() >= 13 {
        for i in 0..=(bytes.len() - 13) {
            if bytes[i + 12] == b'_'
                && bytes[i..i + 12].iter().all(|b| b.is_ascii_hexdigit())
            {
                return instance_id[i..i + 12].to_ascii_lowercase();
            }
        }
    }
    // Fallback: trailing 12 hex digits ([0-9A-Fa-f]{12})$
    if bytes.len() >= 12 {
        let start = bytes.len() - 12;
        if bytes[start..].iter().all(|b| b.is_ascii_hexdigit()) {
            return instance_id[start..].to_ascii_lowercase();
        }
    }
    String::new()
}

#[cfg(windows)]
pub fn list_pnp_a2dp_devices() -> Result<Vec<PnpA2dpDevice>, String> {
    use cfgmgr32_ffi::*;

    let all_ids = list_enumerator_device_ids("BTHENUM")?;

    let mut root_names: HashMap<String, String> = HashMap::new();
    let mut avrcp_nodes: Vec<(String, u32)> = Vec::new();
    let mut a2dp_ids: Vec<String> = Vec::new();

    for id in all_ids {
        let id_up = id.to_ascii_uppercase();
        if id_up.starts_with("BTHENUM\\{0000110B-") {
            a2dp_ids.push(id);
        } else if let Some(rest) = id_up.strip_prefix("BTHENUM\\DEV_") {
            if rest.len() >= 12 && rest.as_bytes()[..12].iter().all(|b| b.is_ascii_hexdigit()) {
                let mac_up = rest[..12].to_string();
                if !root_names.contains_key(&mac_up) {
                    if let Some(devinst) = locate_devnode(&id) {
                        let name = get_devnode_display_name(devinst);
                        if !name.is_empty() {
                            root_names.insert(mac_up, name);
                        }
                    }
                }
            }
        } else if id_up.starts_with("BTHENUM\\{0000110C-")
            || id_up.starts_with("BTHENUM\\{0000110E-")
        {
            if let Some(devinst) = locate_devnode(&id) {
                avrcp_nodes.push((id_up, devinst));
            }
        }
    }

    let mut out = Vec::with_capacity(a2dp_ids.len());
    for instance_id in a2dp_ids {
        let Some(devinst) = locate_devnode(&instance_id) else {
            continue;
        };

        let provider_raw =
            get_devnode_string_prop(devinst, &DEVPKEY_DEVICE_DRIVER_PROVIDER).unwrap_or_default();
        let version =
            get_devnode_string_prop(devinst, &DEVPKEY_DEVICE_DRIVER_VERSION).unwrap_or_default();
        let own_name = get_devnode_display_name(devinst);

        let bt_mac = extract_bt_mac(&instance_id);
        let mac_up = bt_mac.to_ascii_uppercase();

        let bt_name = if !mac_up.is_empty() {
            root_names
                .get(&mac_up)
                .cloned()
                .unwrap_or_else(|| own_name.clone())
        } else {
            own_name.clone()
        };

        let avrcp_state = if mac_up.is_empty() {
            "N/A".to_string()
        } else {
            let matching: Vec<u32> = avrcp_nodes
                .iter()
                .filter(|(id_up, _)| id_up.contains(&mac_up))
                .map(|(_, dev)| *dev)
                .collect();
            if matching.is_empty() {
                "N/A".to_string()
            } else if matching.iter().any(|&dev| is_devnode_disabled_or_error(dev)) {
                "OpenA2DP AVRCP".to_string()
            } else {
                "Windows AVRCP".to_string()
            }
        };

        let is_opena2dp = provider_raw.eq_ignore_ascii_case("OpenA2DP Project")
            || own_name.to_ascii_lowercase().contains("opena2dp");
        let provider = if !provider_raw.is_empty() {
            provider_raw
        } else if is_opena2dp {
            "OpenA2DP Project".to_string()
        } else {
            "Microsoft".to_string()
        };

        out.push(PnpA2dpDevice {
            name: bt_name,
            instance_id,
            bt_mac,
            provider,
            version,
            is_opena2dp,
            avrcp_state,
        });
    }

    Ok(out)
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
