#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Compiles OpenA2dpAudio.sys (Pure WDM PortCls WaveRT), generates OpenA2dpAudio.cat,
    signs with CN=OpenA2DP Test Driver, and creates/updates ROOT\OPENA2DP_AUDIO
    using native Windows SetupAPI + Newdev API (no devcon.exe required).
#>
$ErrorActionPreference = 'Stop'
$audioDir = Split-Path -Parent $MyInvocation.MyCommand.Path

# 1. Locate MSVC
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw "vswhere.exe not found." }
$vsRoot = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
if (-not $vsRoot) { throw "Visual Studio C++ Build Tools not found." }
$msvcVer = Get-ChildItem (Join-Path $vsRoot 'VC\Tools\MSVC') -Directory | Sort-Object Name -Descending | Select-Object -First 1
$msvcBin = Join-Path $msvcVer.FullName 'bin\Hostx64\x64'
$cl      = Join-Path $msvcBin 'cl.exe'
$link    = Join-Path $msvcBin 'link.exe'
Write-Host "[1/6] Using MSVC: $($msvcVer.FullName)" -ForegroundColor Cyan

# 2. Locate WDK 10
$kitRoot = "${env:ProgramFiles(x86)}\Windows Kits\10"
$wdkVer  = Get-ChildItem (Join-Path $kitRoot 'Include') -Directory |
    Where-Object { Test-Path (Join-Path $_.FullName 'km\portcls.h') } |
    Sort-Object Name -Descending | Select-Object -First 1
if (-not $wdkVer) { throw "WDK (km\portcls.h) not found under $kitRoot\Include." }

$wdkInc = $wdkVer.FullName
$wdkLib = Join-Path $kitRoot "Lib\$($wdkVer.Name)\km\x64"
Write-Host "[2/6] Using WDK $($wdkVer.Name) (Pure WDM PortCls)" -ForegroundColor Cyan

$outDir = Join-Path $audioDir 'build\x64\Release'
if (Test-Path $outDir) { Remove-Item $outDir -Recurse -Force }
New-Item -ItemType Directory -Path $outDir -Force | Out-Null

$srcPath = Join-Path $audioDir 'src\OpenA2dpAudio.cpp'
$objPath = Join-Path $outDir 'OpenA2dpAudio.obj'
$sysFile = Join-Path $outDir 'OpenA2dpAudio.sys'

$clArgs = @(
    '/nologo', '/c', '/kernel', '/Gz', '/Oi', '/O2', '/W3', '/WX-',
    '/GS', '/guard:cf', '/EHs-c-', '/GR-',
    '/D_AMD64_', '/DAMD64', '/D_WIN64', '/DNTDDI_VERSION=0x0A00000C', '/D_WIN32_WINNT=0x0A00',
    "/I$($audioDir)\include",
    "/I$wdkInc\km",
    "/I$wdkInc\km\crt",
    "/I$wdkInc\shared",
    "/Fo$objPath",
    $srcPath
)
& $cl @clArgs
if ($LASTEXITCODE -ne 0) { throw "cl.exe failed on OpenA2dpAudio.cpp" }

$linkArgs = @(
    '/nologo', '/DRIVER', '/SUBSYSTEM:NATIVE', '/MACHINE:X64',
    '/ENTRY:DriverEntry', '/INTEGRITYCHECK', '/OPT:REF', '/OPT:ICF',
    '/NODEFAULTLIB', '/MERGE:_TEXT=.text;_PAGE=PAGE',
    "/LIBPATH:$wdkLib",
    "/OUT:$sysFile",
    $objPath,
    'portcls.lib',
    'ksguid.lib',
    'ntoskrnl.lib',
    'hal.lib',
    'BufferOverflowFastFailK.lib'
)
& $link @linkArgs
if ($LASTEXITCODE -ne 0) { throw "link.exe failed on OpenA2dpAudio.sys" }

$infDest = Join-Path $outDir 'OpenA2dpAudio.inf'
Copy-Item (Join-Path $audioDir 'OpenA2dpAudio.inf') $infDest -Force
Write-Host "[3/6] Built $sysFile" -ForegroundColor Green

# 3. inf2cat + signtool
$kitBinRoot = Join-Path $kitRoot 'bin'
$inf2cat  = Get-ChildItem -Path $kitBinRoot -Filter 'inf2cat.exe' -Recurse -ErrorAction SilentlyContinue | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
$signtool = Get-ChildItem -Path $kitBinRoot -Filter 'signtool.exe' -Recurse -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match '\\x64\\' } | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName

Write-Host "[4/6] Generating OpenA2dpAudio.cat..." -ForegroundColor Cyan
& $inf2cat /driver:$outDir /os:10_X64 /verbose
if ($LASTEXITCODE -ne 0) { throw "inf2cat failed" }
$catFile = Join-Path $outDir 'OpenA2dpAudio.cat'

$certSubject = 'CN=OpenA2DP Test Driver'
$cert = Get-ChildItem Cert:\LocalMachine\My | Where-Object { $_.Subject -eq $certSubject } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $certSubject -CertStoreLocation Cert:\LocalMachine\My -NotAfter (Get-Date).AddYears(5)
    $cerPath = Join-Path $outDir 'OpenA2dpTest.cer'
    Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
    Import-Certificate -FilePath $cerPath -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath $cerPath -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
}

Write-Host "[5/6] Signing OpenA2dpAudio.sys and OpenA2dpAudio.cat..." -ForegroundColor Cyan
& $signtool sign /v /fd SHA256 /s My /sm /sha1 $cert.Thumbprint $sysFile $catFile
if ($LASTEXITCODE -ne 0) { throw "signtool failed" }

# Clean up any leftover OPENA2DP\AUDIO\* child PDOs from v0.19 so Windows never shows "2- OpenA2DP Audio"
$oldChildren = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'OPENA2DP\AUDIO\*' }
foreach ($dev in $oldChildren) {
    Write-Host "Removing leftover child node $($dev.InstanceId)..." -ForegroundColor Yellow
    pnputil /remove-device "$($dev.InstanceId)" | Out-Null
}

# 4. Install or update ROOT\OPENA2DP_AUDIO device node (no devcon.exe needed)
Write-Host "[6/6] Installing/updating ROOT\OPENA2DP_AUDIO..." -ForegroundColor Cyan

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class RootDeviceInstaller {
    private static readonly Guid MEDIA_CLASS = new Guid("4d36e96c-e325-11ce-bfc1-08002be10318");

    [StructLayout(LayoutKind.Sequential)]
    private struct SP_DEVINFO_DATA {
        public uint cbSize;
        public Guid ClassGuid;
        public uint DevInst;
        public IntPtr Reserved;
    }

    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid ClassGuid, IntPtr hwndParent);

    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool SetupDiCreateDeviceInfoW(
        IntPtr DeviceInfoSet, string DeviceName, ref Guid ClassGuid,
        string DeviceDescription, IntPtr hwndParent, uint CreationFlags, ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool SetupDiSetDeviceRegistryPropertyW(
        IntPtr DeviceInfoSet, ref SP_DEVINFO_DATA DeviceInfoData, uint Property, byte[] PropertyBuffer, uint PropertyBufferSize);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiCallClassInstaller(uint InstallFunction, IntPtr DeviceInfoSet, ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiDestroyDeviceInfoList(IntPtr DeviceInfoSet);

    [DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool UpdateDriverForPlugAndPlayDevicesW(
        IntPtr hwndParent, string HardwareId, string FullInfPath, uint InstallFlags, out bool bRebootRequired);

    public static bool InstallRootDevice(string hwId, string infPath) {
        Guid cls = MEDIA_CLASS;
        IntPtr set = SetupDiCreateDeviceInfoList(ref cls, IntPtr.Zero);
        if (set == new IntPtr(-1)) throw new Exception("SetupDiCreateDeviceInfoList failed: " + Marshal.GetLastWin32Error());
        try {
            SP_DEVINFO_DATA data = new SP_DEVINFO_DATA();
            data.cbSize = (uint)Marshal.SizeOf(typeof(SP_DEVINFO_DATA));
            if (!SetupDiCreateDeviceInfoW(set, "MEDIA", ref cls, "OpenA2DP Audio", IntPtr.Zero, 1 /* DICD_GENERATE_ID */, ref data))
                throw new Exception("SetupDiCreateDeviceInfoW failed: " + Marshal.GetLastWin32Error());

            byte[] hwBytes = System.Text.Encoding.Unicode.GetBytes(hwId + "\0\0");
            if (!SetupDiSetDeviceRegistryPropertyW(set, ref data, 1 /* SPDRP_HARDWAREID */, hwBytes, (uint)hwBytes.Length))
                throw new Exception("SetupDiSetDeviceRegistryPropertyW failed: " + Marshal.GetLastWin32Error());

            if (!SetupDiCallClassInstaller(0x19 /* DIF_REGISTERDEVICE */, set, ref data))
                throw new Exception("SetupDiCallClassInstaller failed: " + Marshal.GetLastWin32Error());
        } finally {
            SetupDiDestroyDeviceInfoList(set);
        }

        return ForceUpdateDriver(hwId, infPath);
    }

    public static bool ForceUpdateDriver(string hwId, string infPath) {
        bool reboot;
        if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hwId, infPath, 1 /* INSTALLFLAG_FORCE */, out reboot)) {
            throw new Exception("UpdateDriverForPlugAndPlayDevicesW failed: " + Marshal.GetLastWin32Error());
        }
        return reboot;
    }
}
"@

$existing = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'ROOT\MEDIA\*' -and $_.FriendlyName -like '*OpenA2DP Audio*' }
$rebootRequired = $false
$audioWasRunning = (Get-Service -Name AudioSrv -ErrorAction SilentlyContinue).Status -eq 'Running'
try {
    if ($audioWasRunning) {
        Write-Host "Temporarily stopping AudioSrv to release OpenA2dpAudio.sys..." -ForegroundColor Cyan
        Stop-Service -Name AudioSrv -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 600
    }
    if (-not $existing) {
        $rebootRequired = [RootDeviceInstaller]::InstallRootDevice('ROOT\OPENA2DP_AUDIO', $infDest)
    } else {
        pnputil /add-driver "$infDest" /install | Out-Host
        $rebootRequired = [RootDeviceInstaller]::ForceUpdateDriver('ROOT\OPENA2DP_AUDIO', $infDest)
    }
} finally {
    if ($audioWasRunning) {
        Start-Service -Name AudioEndpointBuilder -ErrorAction SilentlyContinue
        Start-Service -Name AudioSrv -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 800
    }
}

if ($rebootRequired) {
    Write-Host "WARNING: Windows requires a reboot to finish loading the updated OpenA2dpAudio.sys!" -ForegroundColor Yellow
}

Write-Host ""
Write-Host "Checking OpenA2DP Audio status & driver version..." -ForegroundColor Cyan
Get-PnpDevice -FriendlyName "*OpenA2DP*" | ForEach-Object {
    $ver = (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName 'DEVPKEY_Device_DriverVersion' -ErrorAction SilentlyContinue).Data
    [PSCustomObject]@{
        FriendlyName  = $_.FriendlyName
        Status        = $_.Status
        DriverVersion = $ver
        InstanceId    = $_.InstanceId
    }
} | Format-Table -AutoSize
