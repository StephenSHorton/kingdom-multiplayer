# kingdom-multiplayer test rig: ONE wrapper process that owns a whole game run.
# Takes the rig mutex, checks the game build, snapshots saves + registry, launches the game
# muted / windowed / small with an isolated KMP_HOME, watches it, measures it, kills it by PID,
# restores the registry and verifies the save folders are unchanged. Never leaves the game running.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\rig\run-game.ps1 -RunSeconds 45
#
# Output: tools-run folder under %LOCALAPPDATA%\kingdom-multiplayer\rig\<timestamp>\ with
# kmp logs, Player.log, audio.log, summary.json.
param(
  [int]$RunSeconds = 45,          # how long to keep the game up after the first tick line
  [int]$BootTimeoutSeconds = 120, # give up if no tick line appears by then
  [int]$HardTimeoutSeconds = 300, # watchdog for the whole run
  [string]$Game = 'C:\Program Files (x86)\Steam\steamapps\common\Kingdom Two Crowns',
  # Empty = any GameAssembly.dll sha256 listed in crates/kmp-loader/data/known_builds.txt (as kmp-rig).
  [string]$ExpectedSha = ''
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$runDir = Join-Path $env:LOCALAPPDATA "kingdom-multiplayer\rig\$stamp"
New-Item -ItemType Directory -Force $runDir | Out-Null
$summary = [ordered]@{ run = $stamp; runDir = $runDir; result = 'unknown' }
function Say($m) { $line = "$(Get-Date -Format HH:mm:ss.fff) $m"; Write-Host $line; Add-Content -Path (Join-Path $runDir 'rig.log') -Value $line }

$saveRoot = Join-Path $env:USERPROFILE 'AppData\LocalLow\noio\KingdomTwoCrowns'
$steamUserdata = 'C:\Program Files (x86)\Steam\userdata'
function Snapshot-Saves {
  $h = @{}
  $roots = @((Join-Path $saveRoot 'Release'))
  if (Test-Path $steamUserdata) { $roots += @(Get-ChildItem $steamUserdata -Directory -ErrorAction SilentlyContinue | ForEach-Object { Join-Path $_.FullName '701160' } | Where-Object { Test-Path $_ }) }
  foreach ($r in $roots) {
    if (-not (Test-Path $r)) { continue }
    Get-ChildItem $r -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
      $h[$_.FullName] = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
    }
  }
  return $h
}

$mutex = New-Object System.Threading.Mutex($false, 'Global\kingdom-multiplayer-rig')
Say 'waiting for rig mutex'
$got = $false
try { $got = $mutex.WaitOne([TimeSpan]::FromMinutes(10)) } catch [System.Threading.AbandonedMutexException] { $got = $true; Say 'rig mutex was abandoned by a dead run; taken' }
if (-not $got) { Say 'rig mutex busy; abort'; exit 3 }
$proc = $null
$regBackup = Join-Path $runDir 'noio-registry.reg'
$regKey = 'HKCU\Software\noio\KingdomTwoCrowns'
$hadRegKey = $false
try {
  if (Get-Process KingdomTwoCrowns -ErrorAction SilentlyContinue) { throw 'KingdomTwoCrowns is already running; refusing to start another run' }
  $sha = (Get-FileHash (Join-Path $Game 'GameAssembly.dll') -Algorithm SHA256).Hash.ToLower()
  $summary.gameAssemblySha256 = $sha
  $knownShas = @(Get-Content (Join-Path $repo 'crates\kmp-loader\data\known_builds.txt') | ForEach-Object { ($_ -split '#')[0].Trim() } |
    Where-Object { $_ -match '^build\s' } | ForEach-Object { ($_ -split '\s+')[4].ToLower() })
  if ($ExpectedSha) { $knownShas = @($ExpectedSha.ToLower()) }
  if ($knownShas -notcontains $sha.ToLower()) { throw "GameAssembly.dll sha256 $sha is not in known_builds.txt (TARGET.md); STOP" }
  if (-not (Test-Path (Join-Path $Game 'version.dll'))) { throw 'version.dll is not installed in the game folder' }

  Add-Type -Path (Join-Path $PSScriptRoot 'AudioSessions.cs')

  # Registry snapshot (Unity writes Screenmanager values from -screen-* args).
  cmd /c "reg query `"$regKey`" >nul 2>&1"
  if ($LASTEXITCODE -eq 0) {
    cmd /c "reg export `"$regKey`" `"$regBackup`" /y >nul 2>&1"
    if ($LASTEXITCODE -ne 0) { throw 'registry export failed; refusing to launch' }
    $hadRegKey = $true; Say "registry exported to $regBackup"
  }
  $before = Snapshot-Saves
  Say "save snapshot: $($before.Count) files"

  # Isolated mod home + config.
  $kmpHome = Join-Path $runDir 'kmp-home'
  New-Item -ItemType Directory -Force $kmpHome | Out-Null
  Set-Content -Path (Join-Path $kmpHome 'kmp.toml') -Encoding ASCII -Value @(
    'enabled = true', 'mute_audio = true', 'tick_hooks = true',
    'tick_methods = ["SteamManager.Update", "Game.Update", "Menu.Update"]', 'log_max_kb = 8192')
  $env:KMP_HOME = $kmpHome
  $env:SteamAppId = '701160'
  $env:SteamGameId = '701160'
  $playerLog = Join-Path $runDir 'Player.log'
  $gameArgs = @('-screen-fullscreen', '0', '-screen-width', '960', '-screen-height', '540', '-logFile', "`"$playerLog`"")
  $proc = Start-Process -FilePath (Join-Path $Game 'KingdomTwoCrowns.exe') -WorkingDirectory $Game -ArgumentList $gameArgs -PassThru
  $summary.pid = $proc.Id
  Say "started pid $($proc.Id)"

  $kmpLog = Join-Path $kmpHome 'logs\kmp.log'
  $t0 = Get-Date
  $firstTick = $null
  $peakMax = 0.0
  $emergencyMuted = $false
  $sessionsSeen = 0
  $audioLog = Join-Path $runDir 'audio.log'
  while ($true) {
    Start-Sleep -Milliseconds 200
    $elapsed = ((Get-Date) - $t0).TotalSeconds
    if ($proc.HasExited) { Say "game exited on its own (code $($proc.ExitCode))"; $summary.result = 'exited'; break }
    try {
      $s = [KmpRig.Audio]::Query([uint32]$proc.Id)
      foreach ($x in $s) {
        $sessionsSeen = [Math]::Max($sessionsSeen, $s.Count)
        if ($x.Peak -gt $peakMax) { $peakMax = $x.Peak }
        Add-Content $audioLog ("{0:N1}s state={1} peak={2:N4} muted={3} vol={4:N2}" -f $elapsed, $x.State, $x.Peak, $x.Muted, $x.Volume)
        if ($x.Peak -gt 0.01 -and -not $emergencyMuted) { $n = [KmpRig.Audio]::SetMute([uint32]$proc.Id, $true); $emergencyMuted = $true; Say "EMERGENCY session mute (peak $($x.Peak)), $n sessions" }
      }
    } catch { Add-Content $audioLog "query failed: $_" }
    if (-not $firstTick -and (Test-Path $kmpLog) -and (Select-String -Path $kmpLog -Pattern ' tick t\+' -Quiet)) { $firstTick = Get-Date; Say "first tick line after $([int]$elapsed)s" }
    if (-not $firstTick -and $elapsed -gt $BootTimeoutSeconds) { Say 'no tick line before boot timeout'; $summary.result = 'no-tick'; break }
    if ($firstTick -and ((Get-Date) - $firstTick).TotalSeconds -ge $RunSeconds) { $summary.result = 'ran'; break }
    if ($elapsed -gt $HardTimeoutSeconds) { Say 'hard timeout'; $summary.result = 'timeout'; break }
  }

  if (-not $proc.HasExited) {
    $p = Get-Process -Id $proc.Id
    $summary.workingSetMB = [math]::Round($p.WorkingSet64 / 1MB, 1)
    $summary.privateMB = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    $summary.peakWorkingSetMB = [math]::Round($p.PeakWorkingSet64 / 1MB, 1)
    try {
      $paths = (Get-Counter -ListSet 'GPU Process Memory').PathsWithInstances | Where-Object { $_ -like "*pid_$($proc.Id)_*Dedicated Usage" }
      if ($paths) { $summary.gpuDedicatedMB = [math]::Round(((Get-Counter -Counter $paths).CounterSamples | Measure-Object CookedValue -Sum).Sum / 1MB, 1) }
      $paths = (Get-Counter -ListSet 'GPU Process Memory').PathsWithInstances | Where-Object { $_ -like "*pid_$($proc.Id)_*Shared Usage" }
      if ($paths) { $summary.gpuSharedMB = [math]::Round(((Get-Counter -Counter $paths).CounterSamples | Measure-Object CookedValue -Sum).Sum / 1MB, 1) }
    } catch { Say "gpu counter failed: $_" }
    try { $summary.nvidiaSmi = (& nvidia-smi --query-gpu=memory.used,memory.total --format=csv,noheader) -join '; ' } catch {}
    Say ("game RAM: ws={0} MB private={1} MB peak ws={2} MB; GPU dedicated={3} MB shared={4} MB; nvidia-smi total used: {5}" -f $summary.workingSetMB, $summary.privateMB, $summary.peakWorkingSetMB, $summary.gpuDedicatedMB, $summary.gpuSharedMB, $summary.nvidiaSmi)
  }
  $summary.audioPeakMax = $peakMax
  $summary.audioSessionsSeen = $sessionsSeen
  $summary.audioEmergencyMuted = $emergencyMuted
} catch {
  Say "ERROR: $_"
  $summary.result = "error: $_"
} finally {
  $ErrorActionPreference = 'Continue'  # cleanup must run to the end; native stderr must not abort it
  if ($proc -and -not $proc.HasExited) {
    if ($emergencyMuted) { try { [void][KmpRig.Audio]::SetMute([uint32]$proc.Id, $false) } catch {} }  # do not leave a persisted per-app mute
    $kids = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($proc.Id)" -ErrorAction SilentlyContinue
    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    foreach ($k in $kids) { Stop-Process -Id $k.ProcessId -Force -ErrorAction SilentlyContinue }
    try { $proc.WaitForExit(15000) | Out-Null } catch {}
    Say "killed pid $($proc.Id) (+$(@($kids).Count) children)"
  }
  Start-Sleep -Milliseconds 500
  $left = Get-Process KingdomTwoCrowns, UnityCrashHandler64 -ErrorAction SilentlyContinue
  if ($left) { $left | Stop-Process -Force -ErrorAction SilentlyContinue; Say "killed leftovers: $($left.Id -join ',')" }
  if ($hadRegKey) {
    cmd /c "reg delete `"$regKey`" /f >nul 2>&1"
    cmd /c "reg import `"$regBackup`" >nul 2>&1"
    $restoreOk = ($LASTEXITCODE -eq 0)
    $summary.registryRestored = $restoreOk
    Say "registry restored from $regBackup (ok=$restoreOk)"
  }
  if ($before) {
    $after = Snapshot-Saves
    $changed = @()
    foreach ($k in $after.Keys) { if (-not $before.ContainsKey($k)) { $changed += "added $k" } elseif ($before[$k] -ne $after[$k]) { $changed += "changed $k" } }
    foreach ($k in $before.Keys) { if (-not $after.ContainsKey($k)) { $changed += "removed $k" } }
    $summary.saveChanges = $changed
    Say "save folders: $($changed.Count) changes $($changed -join '; ')"
  }
  $summary | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $runDir 'summary.json')
  try { $mutex.ReleaseMutex() } catch {}
  Say "done: $($summary.result)"
}
