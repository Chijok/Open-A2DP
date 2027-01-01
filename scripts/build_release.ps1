#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Builds a self-contained Windows 11 x64 release installer:
      dist\OpenA2DP-Setup-v<version>-x64.exe
.DESCRIPTION
    1. Builds OpenA2dp.sys & OpenA2dpAudio.sys (unless -SkipDrivers is passed).
    2. Builds a2dp-service.exe & a2dp-ui.exe in --release mode.
    3. Stages binaries, drivers, icon, and public test certificate into dist\payload\.
    4. Compiles a2dp-installer.exe with the full payload embedded.
    5. Outputs dist\OpenA2DP-Setup-v<version>-x64.exe and SHA256SUMS.txt.
#>
param(
    [switch]$SkipDrivers
)

$ErrorActionPreference = 'Stop'
$rootDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)

# Parse workspace version from Cargo.toml
$cargoToml = Get-Content (Join-Path $rootDir 'Cargo.toml') -Raw
$version = '0.31.0'
if ($cargoToml -match 'version\s*=\s*"([^"]+)"') {
    $version = $matches[1]
}

Write-Host "=== Building OpenA2DP Release v$version ===" -ForegroundColor Cyan

# Stop running processes so target\release\*.exe is not locked
Stop-ScheduledTask -TaskName 'OpenA2DP-Service' -ErrorAction SilentlyContinue
Get-Process -Name 'a2dp-service','a2dp-ui','a2dp-installer' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

if (-not $SkipDrivers) {
    Write-Host "[1/5] Building & signing OpenA2dp.sys..." -ForegroundColor Cyan
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $rootDir 'driver\build_and_sign.ps1')
    if ($LASTEXITCODE -ne 0) { throw "OpenA2dp.sys build failed" }

    Write-Host "[2/5] Building & signing OpenA2dpAudio.sys..." -ForegroundColor Cyan
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $rootDir 'audio-driver\build_and_install_audio.ps1')
    if ($LASTEXITCODE -ne 0) { throw "OpenA2dpAudio.sys build failed" }
} else {
    Write-Host "[1-2/5] Skipping driver compilation (-SkipDrivers); using existing driver\build and audio-driver\build..." -ForegroundColor Yellow
}

Write-Host "[3/5] Building release service & dashboard (a2dp-service, a2dp-ui)..." -ForegroundColor Cyan
Push-Location $rootDir
cargo build --release -p a2dp-service -p a2dp-ui
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build --release -p a2dp-service -p a2dp-ui failed" }
Pop-Location

Write-Host "[4/5] Staging dist\payload\..." -ForegroundColor Cyan
$distDir = Join-Path $rootDir 'dist'
$payloadDir = Join-Path $distDir 'payload'
if (Test-Path $payloadDir) { Remove-Item $payloadDir -Recurse -Force }
New-Item -ItemType Directory -Path (Join-Path $payloadDir 'drivers\bt') -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $payloadDir 'drivers\audio') -Force | Out-Null

# Binaries & icon
Copy-Item (Join-Path $rootDir 'target\release\a2dp-service.exe') (Join-Path $payloadDir 'a2dp-service.exe') -Force
Copy-Item (Join-Path $rootDir 'target\release\a2dp-ui.exe')      (Join-Path $payloadDir 'a2dp-ui.exe')      -Force
$icoSrc = Join-Path $rootDir 'crates\a2dp-ui\assets\opena2dp.ico'
if (Test-Path $icoSrc) {
    Copy-Item $icoSrc (Join-Path $payloadDir 'opena2dp.ico') -Force
}

# Bluetooth L2CAP driver package
$btOut = Join-Path $rootDir 'driver\build\x64\Release'
foreach ($f in @('OpenA2dp.sys', 'OpenA2dp.inf', 'OpenA2dp.cat')) {
    $src = Join-Path $btOut $f
    if (-not (Test-Path $src)) { throw "Missing Bluetooth driver artifact: $src" }
    Copy-Item $src (Join-Path $payloadDir "drivers\bt\$f") -Force
}

# Native WaveRT audio driver package
$audioOut = Join-Path $rootDir 'audio-driver\build\x64\Release'
foreach ($f in @('OpenA2dpAudio.sys', 'OpenA2dpAudio.inf', 'OpenA2dpAudio.cat')) {
    $src = Join-Path $audioOut $f
    if (-not (Test-Path $src)) { throw "Missing Audio driver artifact: $src" }
    Copy-Item $src (Join-Path $payloadDir "drivers\audio\$f") -Force
}

# Export public test-signing certificate (no private key) so installer can trust drivers on end-user PCs
$cert = Get-ChildItem Cert:\LocalMachine\My | Where-Object { $_.Subject -eq 'CN=OpenA2DP Test Driver' } | Select-Object -First 1
if (-not $cert) {
    $cert = Get-ChildItem Cert:\LocalMachine\Root | Where-Object { $_.Subject -eq 'CN=OpenA2DP Test Driver' } | Select-Object -First 1
}
if ($cert) {
    Export-Certificate -Cert $cert -FilePath (Join-Path $payloadDir 'drivers\OpenA2dpTest.cer') -Force | Out-Null
    Write-Host "  Exported public cert: CN=OpenA2DP Test Driver ($($cert.Thumbprint))" -ForegroundColor DarkGray
} else {
    Write-Warning "CN=OpenA2DP Test Driver certificate not found in LocalMachine\My or Root; installer will skip cert import."
}

Write-Host "[5/5] Compiling self-contained OpenA2DP-Setup-v$version-x64.exe..." -ForegroundColor Cyan
Push-Location $rootDir
cargo build --release -p a2dp-installer
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build --release -p a2dp-installer failed" }
Pop-Location

$setupExe = Join-Path $distDir "OpenA2DP-Setup-v$version-x64.exe"
Copy-Item (Join-Path $rootDir 'target\release\a2dp-installer.exe') $setupExe -Force

$hash = (Get-FileHash $setupExe -Algorithm SHA256).Hash
$sizeMb = [math]::Round((Get-Item $setupExe).Length / 1MB, 2)
"$hash  $(Split-Path -Leaf $setupExe)" | Set-Content (Join-Path $distDir 'SHA256SUMS.txt') -Encoding UTF8

Write-Host ""
if (Get-ScheduledTask -TaskName 'OpenA2DP-Service' -ErrorAction SilentlyContinue) {
    Start-ScheduledTask -TaskName 'OpenA2DP-Service' -ErrorAction SilentlyContinue
}

Write-Host "RELEASE READY!" -ForegroundColor Green
Write-Host "  Installer : $setupExe ($sizeMb MB)" -ForegroundColor Green
Write-Host "  SHA-256   : $hash" -ForegroundColor DarkGray
