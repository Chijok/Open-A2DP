#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Per-device OpenA2DP driver manager for Windows 11.
    Assigns OpenA2DP only to chosen Hi-Res headphones (aptX HD / LDAC)
    while restoring SBC/AAC headphones cleanly to Microsoft Bluetooth A2dp Source (btha2dp.sys).
#>
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class OpenA2dpDriverSwitcher
{
    private const uint SPDIT_COMPATDRIVER = 2;

    [StructLayout(LayoutKind.Sequential)]
    public struct SP_DEVINFO_DATA
    {
        public uint cbSize;
        public Guid ClassGuid;
        public uint DevInst;
        public IntPtr Reserved;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct SP_DRVINFO_DATA_W
    {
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
    }

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern IntPtr SetupDiCreateDeviceInfoList(IntPtr ClassGuid, IntPtr hwndParent);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiOpenDeviceInfoW(
        IntPtr DeviceInfoSet,
        string DeviceInstanceId,
        IntPtr hwndParent,
        uint OpenFlags,
        ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiBuildDriverInfoList(
        IntPtr DeviceInfoSet,
        ref SP_DEVINFO_DATA DeviceInfoData,
        uint DriverType);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiEnumDriverInfoW(
        IntPtr DeviceInfoSet,
        ref SP_DEVINFO_DATA DeviceInfoData,
        uint DriverType,
        uint MemberIndex,
        ref SP_DRVINFO_DATA_W DriverInfoData);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiDestroyDriverInfoList(
        IntPtr DeviceInfoSet,
        ref SP_DEVINFO_DATA DeviceInfoData,
        uint DriverType);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiDestroyDeviceInfoList(IntPtr DeviceInfoSet);

    [DllImport("newdev.dll", SetLastError = true)]
    private static extern bool DiInstallDevice(
        IntPtr hwndParent,
        IntPtr DeviceInfoSet,
        ref SP_DEVINFO_DATA DeviceInfoData,
        ref SP_DRVINFO_DATA_W DriverInfoData,
        uint Flags,
        out bool NeedReboot);

    public static string SwitchDriver(string instanceId, bool toOpenA2dp)
    {
        IntPtr devInfoSet = SetupDiCreateDeviceInfoList(IntPtr.Zero, IntPtr.Zero);
        if (devInfoSet == new IntPtr(-1))
            throw new Exception("SetupDiCreateDeviceInfoList failed: Win32=" + Marshal.GetLastWin32Error());

        try
        {
            SP_DEVINFO_DATA devData = new SP_DEVINFO_DATA();
            devData.cbSize = (uint)Marshal.SizeOf(typeof(SP_DEVINFO_DATA));
            if (!SetupDiOpenDeviceInfoW(devInfoSet, instanceId, IntPtr.Zero, 0, ref devData))
                throw new Exception("SetupDiOpenDeviceInfoW failed: Win32=" + Marshal.GetLastWin32Error());

            if (!SetupDiBuildDriverInfoList(devInfoSet, ref devData, SPDIT_COMPATDRIVER))
                throw new Exception("SetupDiBuildDriverInfoList failed: Win32=" + Marshal.GetLastWin32Error());

            try
            {
                bool found = false;
                SP_DRVINFO_DATA_W best = new SP_DRVINFO_DATA_W();
                uint idx = 0;

                while (true)
                {
                    SP_DRVINFO_DATA_W drv = new SP_DRVINFO_DATA_W();
                    drv.cbSize = (uint)Marshal.SizeOf(typeof(SP_DRVINFO_DATA_W));
                    if (!SetupDiEnumDriverInfoW(devInfoSet, ref devData, SPDIT_COMPATDRIVER, idx, ref drv))
                        break;
                    idx++;

                    bool matches;
                    if (toOpenA2dp)
                    {
                        matches = string.Equals(drv.ProviderName, "OpenA2DP Project", StringComparison.OrdinalIgnoreCase);
                    }
                    else
                    {
                        // Must pick "Microsoft Bluetooth A2dp Source" (btha2dp.sys), NOT generic "Audio Sink Service"!
                        matches = string.Equals(drv.ProviderName, "Microsoft", StringComparison.OrdinalIgnoreCase)
                            && drv.Description != null
                            && drv.Description.IndexOf("A2dp", StringComparison.OrdinalIgnoreCase) >= 0;
                    }

                    if (matches && (!found || drv.DriverVersion > best.DriverVersion))
                    {
                        best = drv;
                        found = true;
                    }
                }

                if (!found)
                    throw new Exception(toOpenA2dp
                        ? "OpenA2DP driver not found in Driver Store. Run driver\\build_and_sign.ps1 first."
                        : "Microsoft Bluetooth A2dp Source driver not found in Driver Store.");

                bool needReboot;
                if (!DiInstallDevice(IntPtr.Zero, devInfoSet, ref devData, ref best, 0, out needReboot))
                    throw new Exception("DiInstallDevice failed: Win32=" + Marshal.GetLastWin32Error());

                return best.Description + " (" + best.ProviderName + ")" + (needReboot ? " [reboot recommended]" : "");
            }
            finally
            {
                SetupDiDestroyDriverInfoList(devInfoSet, ref devData, SPDIT_COMPATDRIVER);
            }
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(devInfoSet);
        }
    }
}
"@

function Get-A2dpHeadphones {
    $allBt = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue)
    # Search across BOTH Bluetooth and MEDIA classes because Microsoft Bluetooth A2dp Source is in MEDIA!
    $devs = @(Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'BTHENUM\{0000110B-*' })
    $list = @()
    foreach ($d in $devs) {
        $provider = (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName 'DEVPKEY_Device_DriverProvider' -ErrorAction SilentlyContinue).Data
        $version  = (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName 'DEVPKEY_Device_DriverVersion' -ErrorAction SilentlyContinue).Data

        $mac = ''
        if ($d.InstanceId -match '([0-9A-Fa-f]{12})_') { $mac = $matches[1].ToUpper() }
        elseif ($d.InstanceId -match '([0-9A-Fa-f]{12})$') { $mac = $matches[1].ToUpper() }

        $btName = $d.FriendlyName
        if ($mac) {
            $rootBt = $allBt | Where-Object { $_.InstanceId -like "BTHENUM\DEV_$mac*" } | Select-Object -First 1
            if ($rootBt -and $rootBt.FriendlyName) { $btName = $rootBt.FriendlyName }
        }

        $avrcp = @()
        if ($mac) {
            $avrcp = @($allBt | Where-Object {
                ($_.InstanceId -like 'BTHENUM\{0000110C-*' -or $_.InstanceId -like 'BTHENUM\{0000110E-*' -or $_.InstanceId -like 'BTHENUM\{0000110F-*') -and
                ($_.InstanceId -like "*$mac*")
            })
        }
        $avrcpState = if ($avrcp.Count -eq 0) { 'N/A' } elseif ($avrcp | Where-Object { $_.Status -eq 'Error' -or $_.Problem -eq 'CM_PROB_DISABLED' }) { 'Disabled (OpenA2DP AVRCP)' } else { 'Enabled (Windows)' }

        $isOpen = ($provider -eq 'OpenA2DP Project') -or ($d.FriendlyName -like '*OpenA2DP*')
        $isStub = (-not $isOpen) -and ($d.FriendlyName -like '*Audio Sink Service*')

        $list += [PSCustomObject]@{
            Name        = $btName
            InstanceId  = $d.InstanceId
            Mac         = $mac
            Provider    = $provider
            Version     = $version
            IsOpenA2dp  = $isOpen
            IsStub      = $isStub
            AvrcpDevs   = $avrcp
            AvrcpState  = $avrcpState
        }
    }
    return $list
}

while ($true) {
    Clear-Host
    Write-Host "=== OpenA2DP Per-Device Driver Manager ===" -ForegroundColor Cyan
    Write-Host "Assign OpenA2DP only to Hi-Res headphones (aptX HD / LDAC)."
    Write-Host "Keep SBC/AAC headphones on Microsoft Bluetooth A2dp Source."
    Write-Host ""

    $items = @(Get-A2dpHeadphones)
    if ($items.Count -eq 0) {
        Write-Host "No paired Bluetooth A2DP headphones found." -ForegroundColor Yellow
        break
    }

    for ($i = 0; $i -lt $items.Count; $i++) {
        $it = $items[$i]
        $tag = if ($it.IsOpenA2dp) {
            "[OpenA2DP v$($it.Version)]"
        } elseif ($it.IsStub) {
            "[Audio Sink Stub - needs repair!]"
        } else {
            "[Microsoft A2DP (SBC/AAC)]"
        }
        $color = if ($it.IsOpenA2dp) { 'Green' } elseif ($it.IsStub) { 'Yellow' } else { 'Gray' }
        Write-Host ("  [{0}] {1,-26} {2,-34} | AVRCP: {3}" -f ($i + 1), $it.Name, $tag, $it.AvrcpState) -ForegroundColor $color
    }

    Write-Host ""
    Write-Host "Enter device number to toggle (or repair stub -> Microsoft A2DP), or Q to quit:" -ForegroundColor Yellow
    $choice = Read-Host ">"
    if ($choice -match '^[qQ]$' -or [string]::IsNullOrWhiteSpace($choice)) { break }

    $idx = 0
    if (-not [int]::TryParse($choice, [ref]$idx) -or $idx -lt 1 -or $idx -gt $items.Count) {
        Write-Host "Invalid selection." -ForegroundColor Red
        Start-Sleep -Seconds 1
        continue
    }

    $sel = $items[$idx - 1]
    if ($sel.IsOpenA2dp -or $sel.IsStub) {
        Write-Host "`nSwitching '$($sel.Name)' -> Microsoft Bluetooth A2dp Source (SBC/AAC)..." -ForegroundColor Cyan
        $res = [OpenA2dpDriverSwitcher]::SwitchDriver($sel.InstanceId, $false)
        Write-Host "  Driver: $res" -ForegroundColor Green
        foreach ($av in $sel.AvrcpDevs) {
            Enable-PnpDevice -InstanceId $av.InstanceId -Confirm:$false -ErrorAction SilentlyContinue
            Write-Host "  Re-enabled Windows AVRCP Transport ($($av.FriendlyName))" -ForegroundColor Green
        }
    } else {
        Write-Host "`nSwitching '$($sel.Name)' -> OpenA2DP..." -ForegroundColor Cyan
        $res = [OpenA2dpDriverSwitcher]::SwitchDriver($sel.InstanceId, $true)
        Write-Host "  Driver: $res" -ForegroundColor Green
        foreach ($av in $sel.AvrcpDevs) {
            Disable-PnpDevice -InstanceId $av.InstanceId -Confirm:$false -ErrorAction SilentlyContinue
            Write-Host "  Disabled Windows AVRCP Transport ($($av.FriendlyName)) for OpenA2DP AVRCP" -ForegroundColor Green
        }
    }

    Write-Host "`nDone! Press Enter to refresh..." -ForegroundColor Yellow
    [void](Read-Host)
}
