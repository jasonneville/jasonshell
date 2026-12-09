param(
  # Cargo target dirs to manage, relative to repo root.
  [string[]]$TargetPaths = @('src-tauri\target'),
  # Wipe a whole target dir when it is still bigger than this after scratch + stale pruning.
  [double]$MaxSizeGB = 120,
  # Workspace artifact sets (one crate build hash) untouched this many days are deleted whole.
  # Trade-off: a workspace crate still built but not edited for this long is pruned too and
  # rebuilds once on next use. Raise this if that rebuild hurts more than the disk use.
  [int]$StaleDays = 2,
  # Scratch dirs (leaked per-test temp roots) older than this are always removed.
  [int]$ScratchMaxAgeHours = 24,
  # Total time per run to wait for in-progress builds before giving up (shared across all checks).
  [int]$BusyWaitMinutes = 40,
  [switch]$DryRun
)

# pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\clean-target.ps1 [-DryRun] [-MaxSizeGB 40]
# Registered every 4 h by scripts\register-target-cleanup-task.ps1. Over the cap the whole target
# is wiped, so a full Blaze build above the cap is wiped again at the next cycle (by design).
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$logDir = Join-Path $env:LOCALAPPDATA 'JasonShell'
$logFile = Join-Path $logDir 'target-cleanup.log'
New-Item -ItemType Directory -Force $logDir | Out-Null

function Write-CleanupLog {
  param([string]$Message)
  $line = '{0:yyyy-MM-dd HH:mm:ss} {1}{2}' -f (Get-Date), ($(if ($DryRun) { '[dry-run] ' } else { '' })), $Message
  Write-Host $line
  Add-Content -Path $logFile -Value $line
}

function Get-DirSizeBytes {
  param([string]$Path)
  if (-not (Test-Path -LiteralPath $Path)) { return 0 }
  $opts = [System.IO.EnumerationOptions]::new()
  $opts.RecurseSubdirectories = $true
  $opts.IgnoreInaccessible = $true
  $opts.AttributesToSkip = [System.IO.FileAttributes]::ReparsePoint
  $sum = 0L
  foreach ($f in [System.IO.DirectoryInfo]::new($Path).EnumerateFiles('*', $opts)) { $sum += $f.Length }
  return $sum
}

function Remove-DirFast {
  param([string]$Path)
  if ($DryRun) { return }
  # Locked files (running exe, scanner) must not abort the run; leftovers go next time.
  $ErrorActionPreference = 'Continue'
  # rmdir is far faster than Remove-Item on huge trees; robocopy mirror of an
  # empty dir handles leftovers with long paths that rmdir cannot delete.
  cmd /c rmdir /s /q "`"$Path`"" 2>$null | Out-Null
  if (Test-Path -LiteralPath $Path) {
    $empty = Join-Path $env:TEMP ("jasonshell-empty-" + [guid]::NewGuid())
    New-Item -ItemType Directory $empty | Out-Null
    # /R:0 /W:0: never retry locked files (default is 1M retries x 30 s).
    robocopy $empty $Path /MIR /R:0 /W:0 /NFL /NDL /NJH /NJS /NP | Out-Null
    cmd /c rmdir /s /q "`"$Path`"" 2>$null | Out-Null
    cmd /c rmdir /s /q "`"$empty`"" 2>$null | Out-Null
  }
}

# Each `<crate>-<16 hex>` is one build flavor (test/check/clippy/features). Cargo + the Blaze
# (ra-jit-rustc) wrapper never prune old flavors, and Blaze keeps every codegen unit (.o/.bc).
# A flavor untouched for $StaleDays is removed everywhere it lives (deps files, .fingerprint,
# .ra-jit-units, build). Deleting its .fingerprint too makes Cargo rebuild it cleanly if needed.
function Remove-StaleArtifactSets {
  param([string]$ProfileDir)
  $deps = Join-Path $ProfileDir 'deps'
  if (-not (Test-Path -LiteralPath $deps)) { return }
  # Wait for idle BEFORE scanning: a set rebuilt during the wait must not be judged by old mtimes.
  if (Assert-NotBusy 'before stale prune') { return 0L }
  $cutoff = (Get-Date).AddDays(-$StaleDays)
  # Key on the 16-hex unit hash alone: it is unique per unit and sidesteps `lib` prefixes
  # (deps files are `lib<crate>-<hash>.rlib`, dirs are `<crate>-<hash>`).
  $hashed = '^[A-Za-z0-9_-]+-(?<key>[0-9a-f]{16})(?:\..*)?$'

  # Newest write time per artifact set, across every place the set lives.
  # Only workspace crates (the ones Blaze wraps) are eligible: they rebuild on every edit, so their
  # mtimes mean "last used". Dependency rlibs are built once and never rewritten; age says nothing.
  $newest = @{}
  $files = @{}
  $workspace = [System.Collections.Generic.HashSet[string]]::new()
  foreach ($f in Get-ChildItem -LiteralPath $deps -File -Force) {
    if ($f.Name -match $hashed) {
      $key = $Matches.key
      if ($f.Extension -in '.o', '.bc') { [void]$workspace.Add($key) }
      if (-not $files.ContainsKey($key)) { $files[$key] = [System.Collections.Generic.List[string]]::new() }
      $files[$key].Add($f.FullName)
      if (-not $newest.ContainsKey($key) -or $f.LastWriteTime -gt $newest[$key]) { $newest[$key] = $f.LastWriteTime }
    }
  }
  $dirSets = foreach ($sub in '.ra-jit-units', 'build', '.fingerprint') {
    $root = Join-Path $ProfileDir $sub
    if (Test-Path -LiteralPath $root) {
      Get-ChildItem -LiteralPath $root -Directory -Force | Where-Object Name -match $hashed
    }
  }
  foreach ($d in $dirSets) {
    $null = $d.Name -match $hashed
    $key = $Matches.key
    if ($d.Parent.Name -eq '.ra-jit-units') { [void]$workspace.Add($key) }
    $t =(Get-ChildItem -LiteralPath $d.FullName -Recurse -File -Force -ErrorAction SilentlyContinue |
      Measure-Object LastWriteTime -Maximum).Maximum
    if (-not $t) { $t = $d.LastWriteTime }
    if (-not $newest.ContainsKey($key) -or $t -gt $newest[$key]) { $newest[$key] = $t }
  }

  $stale = @($newest.Keys | Where-Object { $workspace.Contains($_) -and $newest[$_] -lt $cutoff })
  if (-not $stale) { return 0L }
  $staleSet = [System.Collections.Generic.HashSet[string]]::new([string[]]$stale)
  $bytes = 0L
  foreach ($key in $stale) {
    if ($files.ContainsKey($key)) {
      foreach ($p in $files[$key]) {
        $bytes += (Get-Item -LiteralPath $p -Force).Length
        if (-not $DryRun) { Remove-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue }
      }
    }
  }
  foreach ($d in $dirSets) {
    $null = $d.Name -match $hashed
    if ($staleSet.Contains($Matches.key)) {
      $bytes += Get-DirSizeBytes $d.FullName
      Remove-DirFast $d.FullName
    }
  }
  # Incremental session dirs are keyed by a different hash; prune by age alone.
  $inc = Join-Path $ProfileDir 'incremental'
  if (Test-Path -LiteralPath $inc) {
    foreach ($d in Get-ChildItem -LiteralPath $inc -Directory -Force | Where-Object LastWriteTime -lt $cutoff) {
      $bytes += Get-DirSizeBytes $d.FullName
      Remove-DirFast $d.FullName
    }
  }
  Write-CleanupLog ("STALE: {0} removed {1} artifact sets (~{2} GB) untouched {3}+ days" -f `
    $ProfileDir, $stale.Count, [math]::Round($bytes / 1GB, 1), $StaleDays)
  return $bytes
}

# Never delete under an active build. Busy = a compiler/linker process, or a cargo process whose
# command line is a build-type subcommand. An idle `cargo run` / `tauri dev` and the running
# `jason-shell` app stay up for days and do NOT count (blocking on them meant the cleanup never
# ran); their open files (the app exe) are locked, so deletes just skip them.
# rust-analyzer is deliberately not listed: it runs whenever an editor is open.
function Get-BuildProcesses {
  $tools = @(Get-Process -Name rustc, 'ra-jit-rustc', 'clippy-driver', rustdoc, 'build-script-*', link, 'lld-link', 'rust-lld' -ErrorAction SilentlyContinue)
  # Only cargo.exe itself, and only its first subcommand (args after `cargo run --` are ignored;
  # long-lived helpers like cargo-watch are not matched — their child cargo.exe is).
  $cargo = @(Get-CimInstance Win32_Process -Filter "Name='cargo.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -match '^"?[^"]*?cargo(\.exe)?"?\s+(\+\S+\s+)?(build|b|check|c|test|t|clippy|doc|bench|install|rustc|nextest)(\s|$)' })
  @($tools.Name) + @($cargo.Name)
}

# One wait budget for the whole run ($BusyWaitMinutes total), so waits plus the wipe fit inside
# the task's 2h limit. Idle = two clean polls 10 s apart (cargo has short gaps between rustc
# invocations). Returns $true (and logs) if still busy. Dry runs never count as busy.
$script:busyDeadline = (Get-Date).AddMinutes($BusyWaitMinutes)
function Assert-NotBusy {
  param([string]$Stage)
  if ($DryRun) { return $false }
  while ($true) {
    $busy = Get-BuildProcesses
    if (-not $busy) {
      Start-Sleep -Seconds 10
      $busy = Get-BuildProcesses
      if (-not $busy) { return $false }
    }
    if ((Get-Date) -ge $script:busyDeadline) { break }
    Start-Sleep -Seconds 60
  }
  Write-CleanupLog ("SKIP {0}: still building after the {1} min wait budget ({2})" -f $Stage, $BusyWaitMinutes, (($busy | Sort-Object -Unique) -join ', '))
  return $true
}

if (Assert-NotBusy 'run') { exit 0 }

$drive = (Get-Item $repoRoot).PSDrive
$freeBefore = $drive.Free
$cutoff = (Get-Date).AddHours(-$ScratchMaxAgeHours)
$scratchPatterns = @('acc08-*', 'apps-identity-round-trip-*', 'tmp', 'slot-tests')

foreach ($rel in $TargetPaths) {
  $target = Join-Path $repoRoot $rel
  if (-not (Test-Path -LiteralPath $target)) { Write-CleanupLog "MISS: $rel"; continue }

  $scratch = Get-ChildItem -LiteralPath $target -Directory -Force |
    Where-Object { $n = $_.Name; ($scratchPatterns | Where-Object { $n -like $_ }) -and $_.LastWriteTime -lt $cutoff }
  # Dry runs delete nothing, so track what a real run would have freed for an honest WIPE preview.
  $wouldFree = 0L
  foreach ($dir in $scratch) {
    if ($DryRun) { $wouldFree += Get-DirSizeBytes $dir.FullName }
    Remove-DirFast $dir.FullName
  }
  if ($scratch) { Write-CleanupLog ("SCRATCH: {0} removed {1} dirs" -f $rel, @($scratch).Count) }

  foreach ($profileName in 'debug', 'release') {
    $profileDir = Join-Path $target $profileName
    if (Test-Path -LiteralPath $profileDir) {
      $freed = Remove-StaleArtifactSets $profileDir
      if ($DryRun) { $wouldFree += [long]$freed }
    }
  }

  $sizeGB = [math]::Round(((Get-DirSizeBytes $target) - $wouldFree) / 1GB, 1)
  if ($sizeGB -gt $MaxSizeGB) {
    if (Assert-NotBusy 'before wipe') { continue }
    Write-CleanupLog ("WIPE: {0} is {1} GB > {2} GB cap" -f $rel, $sizeGB, $MaxSizeGB)
    Remove-DirFast $target
  } else {
    Write-CleanupLog ("KEEP: {0} is {1} GB <= {2} GB cap" -f $rel, $sizeGB, $MaxSizeGB)
  }
}

$freedGB = [math]::Round(((Get-Item $repoRoot).PSDrive.Free - $freeBefore) / 1GB, 1)
Write-CleanupLog ("DONE: freed ~{0} GB, {1} GB free on {2}:" -f $freedGB, [math]::Round($drive.Free / 1GB, 1), $drive.Name)
