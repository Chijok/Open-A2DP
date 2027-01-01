# Fetches portable C99 LHDC v5 encoder (Apache-2.0, AOSP-derived) into third_party\lhdcv5
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$targetDir = Join-Path $repoRoot 'third_party\lhdcv5'

if (Test-Path (Join-Path $targetDir 'include\lhdcv5_enc.h')) {
    Write-Host "third_party\lhdcv5 already present." -ForegroundColor Green
    exit 0
}

New-Item -ItemType Directory -Path (Join-Path $repoRoot 'third_party') -Force | Out-Null
Write-Host "Cloning WillyBilly06/LHDC-V5-Encoder (Apache-2.0) into third_party\lhdcv5..." -ForegroundColor Cyan
git clone --depth 1 https://github.com/WillyBilly06/LHDC-V5-Encoder.git "$targetDir"
if ($LASTEXITCODE -ne 0) {
    throw "git clone failed for LHDC-V5-Encoder"
}
Write-Host "Done! Now rebuild a2dp-service to link LHDC v5." -ForegroundColor Green
