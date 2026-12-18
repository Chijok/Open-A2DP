#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Builds release binaries (a2dp-service + a2dp-ui) and registers a Fast-Startup-safe,
    native windowless background Windows Scheduled Task ("OpenA2DP-Service") with
    AtLogOn + SessionUnlock triggers (no VBScript / wscript.exe).
#>
$ErrorActionPreference = 'Stop'
$rootDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)

# Stop Scheduled Task & running instances BEFORE cargo build so target\release\*.exe is never locked
Stop-ScheduledTask -TaskName 'OpenA2DP-Service' -ErrorAction SilentlyContinue
Get-Process -Name 'a2dp-service','a2dp-ui' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

Write-Host "[1/3] Building release binaries..." -ForegroundColor Cyan
Push-Location $rootDir
cargo build --release -p a2dp-service -p a2dp-ui
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build --release failed" }
Pop-Location

$svcExe = Join-Path $rootDir 'target\release\a2dp-service.exe'
if (-not (Test-Path $svcExe)) { throw "Not found: $svcExe" }

# Clean up legacy VBScript wrapper if present
$legacyVbs = Join-Path $rootDir 'scripts\run_service_hidden.vbs'
if (Test-Path $legacyVbs) { Remove-Item $legacyVbs -Force -ErrorAction SilentlyContinue }

Write-Host "[2/3] Registering native background task OpenA2DP-Service (AtLogOn + SessionUnlock)..." -ForegroundColor Cyan
$taskName = 'OpenA2DP-Service'
Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue

$currentUser = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name

$action = New-ScheduledTaskAction -Execute $svcExe -WorkingDirectory $rootDir

$triggerLogon = New-ScheduledTaskTrigger -AtLogOn -User $currentUser
$triggerLogon.Delay = 'PT5S'

# SessionUnlock trigger (StateChange = 8) ensures autostart survives Fast Startup, Sleep & Hibernate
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

Write-Host "[3/3] Starting OpenA2DP-Service now..." -ForegroundColor Green
Start-ScheduledTask -TaskName $taskName
Start-Sleep -Seconds 2
$proc = Get-Process -Name 'a2dp-service' -ErrorAction SilentlyContinue
if ($proc) {
    Write-Host "SUCCESS! a2dp-service.exe is running natively in background (PID $($proc.Id))." -ForegroundColor Green
    $logFile = Join-Path $env:APPDATA 'OpenA2DP\service.log'
    if (Test-Path $logFile) {
        Write-Host "--- $logFile ---" -ForegroundColor DarkGray
        Get-Content $logFile -Tail 15
    }
} else {
    Write-Warning "Task started, but a2dp-service.exe was not found in Get-Process."
    Get-ScheduledTaskInfo -TaskName $taskName | Format-List LastRunTime, LastTaskResult
}
