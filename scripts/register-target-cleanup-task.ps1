param(
  [string]$At = '03:00',
  [double]$MaxSizeGB = 120,
  # Blaze/ra-jit builds can add hundreds of GB a day; daily alone cannot keep up.
  [int]$EveryHours = 4,
  [switch]$Unregister
)

# pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\register-target-cleanup-task.ps1 [-At 03:00] [-EveryHours 4] [-MaxSizeGB 120] [-Unregister]
# Registers a per-user repeating Windows scheduled task (no admin) that runs clean-target.ps1.
# User %TEMP% upkeep is separate and repo-independent: %USERPROFILE%\DiskUpkeep\clean-user-temp.ps1.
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

$action = New-ScheduledTaskAction -Execute $shell -WorkingDirectory (Split-Path -Parent $PSScriptRoot) `
  -Argument ("-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File `"{0}`" -MaxSizeGB {1}" -f $script, $MaxSizeGB)
$trigger = New-ScheduledTaskTrigger -Once -At $At -RepetitionInterval (New-TimeSpan -Hours $EveryHours)
# StartWhenAvailable: run on next boot/wake if the PC was off at the scheduled time.
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -DontStopIfGoingOnBatteries -AllowStartIfOnBatteries `
  -ExecutionTimeLimit (New-TimeSpan -Hours 2) -MultipleInstances IgnoreNew

Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings `
  -Description 'Trims JasonShell src-tauri\target every few hours (stale Blaze/Cargo artifact sets, full wipe over size cap).' -Force | Out-Null
Write-Host "Registered '$taskName' from $At every $EveryHours h (cap $MaxSizeGB GB). Log: $env:LOCALAPPDATA\JasonShell\target-cleanup.log"
