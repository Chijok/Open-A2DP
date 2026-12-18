#Requires -RunAsAdministrator
Unregister-ScheduledTask -TaskName 'OpenA2DP-Service' -Confirm:$false -ErrorAction SilentlyContinue
Get-Process -Name 'a2dp-service' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Write-Host "OpenA2DP-Service autostart removed and process stopped." -ForegroundColor Yellow
