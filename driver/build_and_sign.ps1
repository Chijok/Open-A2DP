#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Compiles OpenA2dp.sys (KMDF 1.15 L2CAP Bluetooth Profile Driver),
    generates OpenA2dp.cat, signs with CN=OpenA2DP Test Driver,
    and stages it into the Windows Driver Store without hijacking all headphones.
#>
$ErrorActionPreference = 'Stop'
$driverDir = Split-Path -Parent $MyInvocation.MyCommand.Path

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw "vswhere.exe not found." }
$vsRoot = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
if (-not $vsRoot) { throw "Visual Studio C++ Build Tools not found." }
$msvcVer = Get-ChildItem (Join-Path $vsRoot 'VC\Tools\MSVC') -Directory | Sort-Object Name -Descending | Select-Object -First 1
$msvcBin = Join-Path $msvcVer.FullName 'bin\Hostx64\x64'
$cl      = Join-Path $msvcBin 'cl.exe'
$link    = Join-Path $msvcBin 'link.exe'
Write-Host "[1/5] Using MSVC: $($msvcVer.FullName)" -ForegroundColor Cyan

$kitRoot = "${env:ProgramFiles(x86)}\Windows Kits\10"
$wdkVer  = Get-ChildItem (Join-Path $kitRoot 'Include') -Directory |
    Where-Object { Test-Path (Join-Path $_.FullName 'km\bthddi.h') } |
    Sort-Object Name -Descending | Select-Object -First 1
if (-not $wdkVer) { throw "WDK (km\bthddi.h) not found under $kitRoot\Include." }

$wdkInc  = $wdkVer.FullName
$wdkLib  = Join-Path $kitRoot "Lib\$($wdkVer.Name)\km\x64"
$kmdfInc = Join-Path $kitRoot 'Include\wdf\kmdf\1.15'
$kmdfLib = Join-Path $kitRoot 'Lib\wdf\kmdf\x64\1.15'
if (-not (Test-Path $kmdfInc)) { throw "KMDF 1.15 not found at $kmdfInc" }
Write-Host "[2/5] Using WDK $($wdkVer.Name) + KMDF 1.15" -ForegroundColor Cyan

$outDir = Join-Path $driverDir 'build\x64\Release'
if (Test-Path $outDir) { Remove-Item $outDir -Recurse -Force }
New-Item -ItemType Directory -Path $outDir -Force | Out-Null

$incFlags = @(
    "/I$($driverDir)\include",
    "/I$wdkInc\km",
    "/I$wdkInc\km\crt",
    "/I$wdkInc\shared",
    "/I$kmdfInc"
)

$sources = @(
    'src\Driver.cpp',
    'src\L2capClient.cpp'
)

$objs = @()
foreach ($src in $sources) {
    $srcPath = Join-Path $driverDir $src
    $objName = [IO.Path]::GetFileNameWithoutExtension($src) + '.obj'
    $objPath = Join-Path $outDir $objName
    $objs += $objPath

    $clArgs = @(
        '/nologo', '/c', '/kernel', '/Gz', '/Oi', '/O2', '/W3', '/WX-',
        '/GS', '/guard:cf', '/EHs-c-', '/GR-',
        '/D_AMD64_', '/DAMD64', '/D_WIN64', '/DNTDDI_VERSION=0x0A00000C', '/D_WIN32_WINNT=0x0A00',
        "/Fo$objPath"
    ) + $incFlags + @($srcPath)

    & $cl @clArgs
    if ($LASTEXITCODE -ne 0) { throw "cl.exe failed on $src" }
}

$sysFile = Join-Path $outDir 'OpenA2dp.sys'
$linkArgs = @(
    '/nologo', '/DRIVER', '/SUBSYSTEM:NATIVE', '/MACHINE:X64',
    '/ENTRY:FxDriverEntry', '/INTEGRITYCHECK', '/OPT:REF', '/OPT:ICF',
    '/NODEFAULTLIB', '/MERGE:_TEXT=.text;_PAGE=PAGE',
    "/LIBPATH:$wdkLib",
    "/LIBPATH:$kmdfLib",
    "/OUT:$sysFile"
) + $objs + @(
    'ntoskrnl.lib',
    'hal.lib',
    'wmilib.lib',
    'BufferOverflowFastFailK.lib',
    'WdfDriverEntry.lib',
    'WdfLdr.lib'
)

& $link @linkArgs
if ($LASTEXITCODE -ne 0) { throw "link.exe failed" }

$infDest = Join-Path $outDir 'OpenA2dp.inf'
Copy-Item (Join-Path $driverDir 'OpenA2dp.inf') $infDest -Force
Write-Host "[3/5] Built $sysFile" -ForegroundColor Green

$kitBinRoot = Join-Path $kitRoot 'bin'
$inf2cat  = Get-ChildItem -Path $kitBinRoot -Filter 'inf2cat.exe' -Recurse -ErrorAction SilentlyContinue | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
$signtool = Get-ChildItem -Path $kitBinRoot -Filter 'signtool.exe' -Recurse -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match '\\x64\\' } | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName

Write-Host "[4/5] Generating OpenA2dp.cat..." -ForegroundColor Cyan
& $inf2cat /driver:$outDir /os:10_X64 /verbose
if ($LASTEXITCODE -ne 0) { throw "inf2cat failed" }
$catFile = Join-Path $outDir 'OpenA2dp.cat'

$certSubject = 'CN=OpenA2DP Test Driver'
$cert = Get-ChildItem Cert:\LocalMachine\My | Where-Object { $_.Subject -eq $certSubject } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $certSubject -CertStoreLocation Cert:\LocalMachine\My -NotAfter (Get-Date).AddYears(5)
    $cerPath = Join-Path $outDir 'OpenA2dpTest.cer'
    Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
    Import-Certificate -FilePath $cerPath -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath $cerPath -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
}
Write-Host "[5/5] Signing OpenA2dp.sys and OpenA2dp.cat..." -ForegroundColor Cyan
& $signtool sign /v /fd SHA256 /s My /sm /sha1 $cert.Thumbprint $sysFile $catFile
if ($LASTEXITCODE -ne 0) { throw "signtool failed" }

Write-Host ""
Write-Host "SUCCESS! Staging OpenA2dp.inf into Windows Driver Store..." -ForegroundColor Green
pnputil /add-driver "$infDest"

Write-Host ""
Write-Host "Driver staged (other SBC/AAC headphones stay on stock Microsoft A2DP)." -ForegroundColor Cyan
Write-Host "Run .\scripts\manage_devices.ps1 to assign OpenA2DP to specific headphones." -ForegroundColor Yellow
