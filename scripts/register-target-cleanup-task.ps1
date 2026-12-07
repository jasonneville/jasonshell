param(
  [string]$At = '03:00',
  [double]$MaxSizeGB = 120,
  [switch]$Unregister
)

# pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\register-target-cleanup-task.ps1 [-At 03:00] [-MaxSizeGB 40] [-Unregister]
# Registers a per-user daily Windows scheduled task that runs clean-target.ps1. No admin needed.
$ErrorActionPreference = 'Stop'
$taskName = 'JasonShell Cargo Target Cleanup'

if ($Unregister) {
  Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
  Write-Host "Removed task '$taskName'."
  exit 0
}

$script = Join-Path $PSScriptRoot 'clean-target.ps1'
$shell = (Get-Command pwsh -ErrorAction SilentlyContinue).Source
if (-not $shell) { $shell = (Get-Command powershell).Source }

$action = New-ScheduledTaskAction -Execute $shell `
  -Argument ("-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File `"{0}`" -MaxSizeGB {1}" -f $script, $MaxSizeGB) `
  -WorkingDirectory (Split-Path -Parent $PSScriptRoot)
$trigger = New-ScheduledTaskTrigger -Daily -At $At
# StartWhenAvailable: run on next boot/wake if the PC was off at the scheduled time.
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -DontStopIfGoingOnBatteries -AllowStartIfOnBatteries `
  -ExecutionTimeLimit (New-TimeSpan -Hours 2) -MultipleInstances IgnoreNew

Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings `
  -Description 'Trims JasonShell src-tauri\target daily (scratch dirs + full wipe over size cap).' -Force | Out-Null
Write-Host "Registered '$taskName' daily at $At (cap $MaxSizeGB GB). Log: $env:LOCALAPPDATA\JasonShell\target-cleanup.log"
