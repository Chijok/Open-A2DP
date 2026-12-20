<#
.SYNOPSIS
    Fetches official Apache-2.0 AOSP C encoders (Qualcomm aptX, aptX HD, and AOSP SBC)
    from Android's Bluetooth module using git sparse-checkout (~250 KB total).
#>
param(
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TargetRoot = Join-Path $RepoRoot "third_party\aosp_aptx"
$AptxDir = Join-Path $TargetRoot "encoder_for_aptx"
$AptxHdDir = Join-Path $TargetRoot "encoder_for_aptxhd"
$SbcDir = Join-Path $TargetRoot "sbc_encoder"

if (-not $Force `
    -and (Test-Path (Join-Path $AptxDir "include")) `
    -and (Test-Path (Join-Path $AptxHdDir "include")) `
    -and (Test-Path (Join-Path $SbcDir "include"))) {
    Write-Host "[OpenA2DP] AOSP aptX, aptX HD & SBC encoders already present in third_party\aosp_aptx (use -Force to re-fetch)." -ForegroundColor Green
    exit 0
}

$TmpDir = Join-Path $RepoRoot "third_party\_aosp_bt_tmp"
if (Test-Path $TmpDir) {
    Remove-Item -Recurse -Force $TmpDir
}

Write-Host "[OpenA2DP] Sparse-cloning Apache-2.0 aptX / aptX HD / SBC encoders from AOSP..." -ForegroundColor Cyan
git clone --filter=blob:none --no-checkout --depth=1 `
    https://android.googlesource.com/platform/packages/modules/Bluetooth `
    $TmpDir

Push-Location $TmpDir
try {
    git sparse-checkout init --cone
    git sparse-checkout set `
        system/embdrv/encoder_for_aptx `
        system/embdrv/encoder_for_aptxhd `
        system/embdrv/sbc/encoder
    git checkout
    $Commit = (git rev-parse HEAD).Trim()
}
finally {
    Pop-Location
}

if (Test-Path $TargetRoot) {
    Remove-Item -Recurse -Force $TargetRoot
}
New-Item -ItemType Directory -Force -Path $TargetRoot | Out-Null

Copy-Item -Recurse -Force (Join-Path $TmpDir "system\embdrv\encoder_for_aptx") $AptxDir
Copy-Item -Recurse -Force (Join-Path $TmpDir "system\embdrv\encoder_for_aptxhd") $AptxHdDir
Copy-Item -Recurse -Force (Join-Path $TmpDir "system\embdrv\sbc\encoder") $SbcDir

$SourceInfo = @"
Source: https://android.googlesource.com/platform/packages/modules/Bluetooth
Paths:
  - system/embdrv/encoder_for_aptx
  - system/embdrv/encoder_for_aptxhd
  - system/embdrv/sbc/encoder
Commit: $Commit
License: Apache-2.0
"@
Set-Content -Path (Join-Path $TargetRoot "SOURCE.txt") -Value $SourceInfo -Encoding UTF8

Remove-Item -Recurse -Force $TmpDir
Write-Host "[OpenA2DP] Done! AOSP aptX, aptX HD & SBC (commit $Commit) ready in third_party\aosp_aptx." -ForegroundColor Green
