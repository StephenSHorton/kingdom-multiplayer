# Soak: one real host instance (through kmp-rig, rig mutex, muted, isolated profile) + N fake
# clients (kmp-fakeclient, no game). Measures the host before, during the joins and in steady
# state, then writes a report. See docs/SOAK.md.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\soak.ps1 -Fakes 3 -Duration 120
#
# Builds nothing: it snapshots target\release\{version.dll,kmp-rig.exe,kmp-fakeclient.exe} into
# the soak folder first (build them with tools\build.ps1 before). Talks to the host's control
# port directly over TCP (127.0.0.1 only) and kills only its own rig run.
param(
  [int]$Fakes = 2,
  [int]$Duration = 120,
  [ValidateSet('sweep', 'pace', 'wander', 'still')][string]$Pattern = 'sweep',
  [int]$Port = 47360,          # kmp-net host port
  [int]$BasePort = 47180,      # rig control port of instance 0
  [int]$HostDelay = 180,       # seconds between `newgame done` and `host` (TESTING.md)
  [int]$Baseline = 30,         # seconds of host-only measurement before the fakes
  [int]$After = 15,            # seconds of host measurement after the fakes leave
  [int]$SampleSec = 5,
  [int]$MaxPlayers = 0,        # 0 = max(4, Fakes + 1)
  [int]$Fps = 0,               # rig --fps (0 = game default, vsync)
  [string]$Dll = '',           # default: target\release\version.dll (snapshotted)
  [string]$FakeArgs = '',      # extra kmp-fakeclient args, e.g. "--amp 8 --speed 4"
  [int]$RigAttempts = 30,      # launch attempts while another run holds the rig mutex (~70 s each)
  [string]$ProfilePrefix = 'soak'  # rig --profile-prefix: own profiles, fresh campaign (rig0 may hold another agent's seeded save)
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$rel = Join-Path $repo 'target\release'
$home0 = Join-Path $env:LOCALAPPDATA 'kingdom-multiplayer'
$stamp = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$soak = Join-Path $home0 "soak\soak-$stamp"
New-Item -ItemType Directory -Force $soak | Out-Null
$logPath = Join-Path $soak 'soak.log'
# A reader holding soak.log open (tail -f) must not abort the run: log writes never throw.
function Say($m) { $l = "[{0:HH:mm:ss}] {1}" -f (Get-Date), $m; Write-Host $l; try { [IO.File]::AppendAllText($logPath, "$l`r`n") } catch {} }
function Sha($p) { (Get-FileHash -Algorithm SHA256 $p).Hash.ToLower() }

if ($MaxPlayers -eq 0) { $MaxPlayers = [Math]::Min(12, [Math]::Max(4, $Fakes + 1)) }  # 12 = hard limit
if ($Dll -eq '') { $Dll = Join-Path $rel 'version.dll' }

# ---- snapshot binaries (builds by other agents must not change them mid-run)
$bin = Join-Path $soak 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null
Copy-Item $Dll (Join-Path $bin 'version.dll')
Copy-Item (Join-Path $rel 'kmp-rig.exe') (Join-Path $bin 'kmp-rig.exe')
Copy-Item (Join-Path $rel 'kmp-fakeclient.exe') (Join-Path $bin 'kmp-fakeclient.exe')
$rig = Join-Path $bin 'kmp-rig.exe'
$fakeExe = Join-Path $bin 'kmp-fakeclient.exe'
$dllSha = Sha (Join-Path $bin 'version.dll')
Say "soak $soak : fakes=$Fakes duration=${Duration}s pattern=$Pattern max_players=$MaxPlayers dll sha256 $dllSha"

# ---- control channel (TCP line JSON)
function Ctl([hashtable]$req, [int]$timeoutMs = 15000) {
  $c = New-Object System.Net.Sockets.TcpClient
  try {
    $c.ReceiveTimeout = $timeoutMs; $c.SendTimeout = 5000
    $c.Connect('127.0.0.1', $BasePort)
    $s = $c.GetStream()
    $w = New-Object System.IO.StreamWriter($s); $w.NewLine = "`n"; $w.AutoFlush = $true
    $r = New-Object System.IO.StreamReader($s)
    $req['timeout_ms'] = $timeoutMs
    $w.WriteLine(($req | ConvertTo-Json -Compress -Depth 5))
    $line = $r.ReadLine()
    if ($null -eq $line) { return $null }
    return ($line | ConvertFrom-Json)
  } catch { return $null } finally { $c.Close() }
}

$run = $null; $rigProc = $null; $fakeProc = $null; $hostPid = $null
$samples = New-Object System.Collections.ArrayList
$result = [ordered]@{ soak = $soak; fakes = $Fakes; duration_s = $Duration; pattern = $Pattern; max_players = $MaxPlayers; dll_sha256 = $dllSha; ok = $false }

function Sample([string]$phase) {
  $t = Get-Date
  $ping = Ctl @{ cmd = 'ping' } 5000
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $st = Ctl @{ cmd = 'status' } 10000
  $statusMs = $sw.ElapsedMilliseconds
  $net = Ctl @{ cmd = 'net' } 5000
  $cpu = $null; $ws = $null
  try { $p = Get-Process -Id $script:hostPid -ErrorAction Stop; $cpu = $p.TotalProcessorTime.TotalMilliseconds; $ws = $p.WorkingSet64 } catch {}
  $np = $null; if ($net -and $net.np) { $np = $net.np }
  $o = [ordered]@{
    t = $t; phase = $phase
    ticks = $(if ($ping) { [double]$ping.ticks } else { $null })
    cpu_ms = $cpu; ws_mb = $(if ($ws) { [math]::Round($ws / 1MB) } else { $null })
    status_ms = $(if ($st) { $statusMs } else { $null })
    bytes_out = $(if ($net -and $net.stats) { [double]$net.stats.bytes_out } else { $null })
    bytes_in = $(if ($net -and $net.stats) { [double]$net.stats.bytes_in } else { $null })
    pkts_out = $(if ($net -and $net.stats) { [double]$net.stats.pkts_out } else { $null })
    pkts_in = $(if ($net -and $net.stats) { [double]$net.stats.pkts_in } else { $null })
    relayed = $(if ($np -and $np.counters) { [double]$np.counters.relayed_msgs } else { $null })
    routed = $(if ($np -and $np.counters) { [double]$np.counters.routed_pkts } else { $null })
    peers = $(if ($net -and $net.peers) { @($net.peers).Count } else { 0 })
    # every global slot's monarch x as the host sees it (fakes walk theirs)
    xs = $(if ($st -and $st.coop -and $st.coop.players) { (@($st.coop.players) | ForEach-Object { '{0}:{1}' -f $_.slot, $(if ($null -ne $_.x) { [math]::Round([double]$_.x, 2) } else { 'null' }) }) -join ' ' } else { $null })
  }
  [void]$script:samples.Add([pscustomobject]$o)
  return $o
}

try {
  # ---- RAM floor: 12 GB free + one instance
  $free = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory * 1KB
  if ($free -lt 14GB) { throw ("only {0:N1} GB RAM free; need 12 GB floor + 2 GB" -f ($free / 1GB)) }

  # ---- launch the host instance through the rig (holds the rig mutex; installs our dll)
  $ttl = $HostDelay + $Baseline + $Duration + $After + 120 * $Fakes + 900
  $rigOut = Join-Path $soak 'rig-launch.txt'
  $rigArgs = @('launch', '--count', '1', '--base-port', "$BasePort", '--ttl', "$ttl", '--dll', (Join-Path $bin 'version.dll'), '--max-players', "$MaxPlayers")
  if ($Fps -gt 0) { $rigArgs += @('--fps', "$Fps") }
  if ($ProfilePrefix) { $rigArgs += @('--profile-prefix', $ProfilePrefix) }
  Say "kmp-rig $($rigArgs -join ' ')"
  # Another agent's run holds the rig mutex: the supervisor gives up after 60 s; retry.
  for ($try = 1; $try -le $RigAttempts; $try++) {
    $run = $null
    $rigProc = Start-Process -FilePath $rig -ArgumentList $rigArgs -NoNewWindow -PassThru -RedirectStandardOutput $rigOut -RedirectStandardError (Join-Path $soak 'rig-launch.err')
    $null = $rigProc.Handle  # PS 5.1: without a cached handle ExitCode reads empty
    $rigProc.WaitForExit()
    $txt = (Get-Content $rigOut -Raw) + (Get-Content (Join-Path $soak 'rig-launch.err') -Raw -ErrorAction SilentlyContinue)
    if ($txt -match 'run (\S+run-\d+)') { $run = $Matches[1] }
    if ($rigProc.ExitCode -eq 0) { break }
    $busy = $txt -match '(?i)mutex'
    if ($run -and (Test-Path (Join-Path $run 'rig.log'))) { $busy = $busy -or ((Get-Content (Join-Path $run 'rig.log') -Raw) -match '(?i)mutex') -and -not ((Get-Content (Join-Path $run 'rig.log') -Raw) -match 'rig mutex taken') }
    if (-not $busy) { throw "kmp-rig launch failed (exit $($rigProc.ExitCode)); see $rigOut" }
    Say "rig busy (another run holds the mutex), attempt $try; retrying"
    Start-Sleep -Seconds 10
  }
  if ($rigProc.ExitCode -ne 0) { throw "kmp-rig launch never got the rig mutex" }
  if (-not $run) { throw "no run folder in $rigOut" }
  $result.run = $run
  Say "rig run $run ready"
  $kmpLog = Join-Path $run 'i0\home\logs\kmp.log'
  $playerLog = Join-Path $run 'i0\Player.log'

  $ping = Ctl @{ cmd = 'ping' }
  if (-not $ping) { throw "host control port $BasePort does not answer" }
  $hostPid = [int]$ping.pid
  $st = Ctl @{ cmd = 'status' }
  $build = $st.build
  if ($build.loader_sha256 -and $build.loader_sha256 -ne $dllSha) { throw "host runs loader $($build.loader_sha256), not our snapshot $dllSha" }
  $result.host_pid = $hostPid; $result.loader_version = $build.loader_version; $result.game_assembly_sha256 = $build.game_assembly_sha256
  Say "host pid $hostPid loader $($build.loader_version) game $($build.game_assembly_sha256)"

  # ---- new campaign, wait, host
  [void](Ctl @{ cmd = 'newgame' })
  $deadline = (Get-Date).AddSeconds(240)
  while (-not ((Test-Path $kmpLog) -and (Select-String -Path $kmpLog -Pattern 'newgame done' -Quiet))) {
    if ((Get-Date) -gt $deadline) { throw 'newgame did not finish in 240 s' }
    Start-Sleep -Seconds 2
  }
  Say "newgame done; waiting $HostDelay s before hosting"
  Start-Sleep -Seconds $HostDelay
  $h = Ctl @{ cmd = 'host'; port = $Port }
  if (-not $h -or -not $h.ok) { throw "host failed: $($h | ConvertTo-Json -Compress)" }
  $deadline = (Get-Date).AddSeconds(60)
  while ($true) {
    $st = Ctl @{ cmd = 'status' }
    if ($st -and $st.coop -and $st.coop.join_available) { break }
    if ((Get-Date) -gt $deadline) { throw 'join_available never turned true' }
    Start-Sleep -Seconds 1
  }
  Say "hosting on 127.0.0.1:$Port"

  # ---- baseline
  $end = (Get-Date).AddSeconds($Baseline)
  [void](Sample 'baseline')
  while ((Get-Date) -lt $end) { Start-Sleep -Seconds $SampleSec; [void](Sample 'baseline') }

  # ---- fakes
  $fakeLog = Join-Path $soak 'fakes.log'
  $fakeJson = Join-Path $soak 'fakes.json'
  $fa = @('run', '--host', "127.0.0.1:$Port", '--count', "$Fakes", '--duration', "$Duration", '--move-pattern', $Pattern, '--report', $fakeJson, '--sample-s', "$SampleSec")
  # The host refuses any other loader build: speak its full version (crate version + dll build id).
  if ($build.loader_full) { $fa += @('--mod-version', $build.loader_full) }
  elseif ($build.loader_version) { $fa += @('--mod-version', $build.loader_version) }
  # The host refuses a joiner whose mods list differs: send the host's own list.
  $mods = Ctl @{ cmd = 'mods' } 5000
  if ($mods -and $mods.net -and $mods.net.mine) {
    $ml = @($mods.net.mine.mods | ForEach-Object { "$($_.id)=$($_.version)" }) -join ','
    if ($ml) { $fa += @('--mods', $ml) }
  }
  if ($build.game_assembly_sha256) { $fa += @('--build-sha', $build.game_assembly_sha256) }
  # The game handshake's protocol version: the host's own (M7 sets a modded value).
  $pv = Ctl @{ cmd = 'protover' } 5000
  if ($pv -and $pv.value) { $fa += @('--game-proto', "$($pv.value)"); $result.game_protocol = $pv.value }
  if ($FakeArgs) { $fa += ($FakeArgs -split '\s+' | Where-Object { $_ }) }
  Say "kmp-fakeclient $($fa -join ' ')"
  $fakeProc = Start-Process -FilePath $fakeExe -ArgumentList $fa -NoNewWindow -PassThru -RedirectStandardOutput $fakeLog -RedirectStandardError (Join-Path $soak 'fakes.err')
  $null = $fakeProc.Handle
  $phase = 'join'
  while (-not $fakeProc.HasExited) {
    Start-Sleep -Seconds $SampleSec
    if ($phase -eq 'join' -and (Test-Path $fakeLog) -and (Select-String -Path $fakeLog -Pattern 'steady phase' -Quiet)) { $phase = 'steady'; Say 'fakes settled: steady phase' }
    $s = Sample $phase
    Say ("{0}: peers {1} ticks {2} status {3} ms relayed {4} x {5}" -f $phase, $s.peers, $s.ticks, $s.status_ms, $s.relayed, $s.xs)
  }
  $result.fake_exit = $fakeProc.ExitCode
  $netFinal = Ctl @{ cmd = 'net' }
  $netFinal | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 (Join-Path $soak 'net-final.json')
  Say "fakes exited ($($fakeProc.ExitCode)); host after-window $After s"
  $end = (Get-Date).AddSeconds($After)
  while ((Get-Date) -lt $end) { Start-Sleep -Seconds $SampleSec; [void](Sample 'after') }
  $result.host_alive_after = [bool](Get-Process -Id $hostPid -ErrorAction SilentlyContinue)
  $stEnd = Ctl @{ cmd = 'status' }
  $stEnd | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 (Join-Path $soak 'status-final.json')
  $result.ok = $true
} catch {
  $result.error = "$_"
  Say "ERROR: $_"
} finally {
  if ($fakeProc -and -not $fakeProc.HasExited) { try { $fakeProc.Kill() } catch {} }
  # ---- kill our run only
  if ($run) {
    $cur = (Get-Content (Join-Path $home0 'rig\current') -Raw -ErrorAction SilentlyContinue)
    if ($cur -and ($cur.Trim() -eq $run)) {
      & $rig kill *>&1 | Out-File -Encoding utf8 (Join-Path $soak 'rig-kill.txt')
    } else {
      Say "rig current is '$cur', not our run $run; NOT killing (supervisor TTL ends it)"
    }
    Start-Sleep -Seconds 3
    if (Test-Path (Join-Path $run 'isolation.txt')) { Copy-Item (Join-Path $run 'isolation.txt') $soak; Copy-Item (Join-Path $run 'dll.txt') $soak -ErrorAction SilentlyContinue }
    foreach ($f in @('i0\Player.log', 'i0\home\logs\kmp.log')) { $p = Join-Path $run $f; if (Test-Path $p) { Copy-Item $p (Join-Path $soak ($f -replace '[\\]', '-')) } }
  }
  $left = @(Get-Process -Name KingdomTwoCrowns -ErrorAction SilentlyContinue)
  $result.game_processes_left = $left.Count
  Say "KingdomTwoCrowns.exe processes left: $($left.Count)"
}

# ---- report
$samples | Export-Csv -NoTypeInformation -Encoding utf8 (Join-Path $soak 'samples.csv')
function Window([string]$ph) {
  $w = @($samples | Where-Object { $_.phase -eq $ph -and $_.ticks -ne $null -and $_.cpu_ms -ne $null })
  if ($w.Count -lt 2) { return $null }
  $a = $w[0]; $b = $w[-1]
  $dt = ($b.t - $a.t).TotalSeconds
  if ($dt -le 0) { return $null }
  $d = { param($k) if ($null -ne $a.$k -and $null -ne $b.$k) { ($b.$k - $a.$k) / $dt } else { $null } }
  $fps = (& $d 'ticks') / 2
  $st = @($w | ForEach-Object { $_.status_ms } | Where-Object { $_ -ne $null } | Sort-Object)
  [ordered]@{
    phase = $ph; seconds = [math]::Round($dt, 1); samples = $w.Count
    fps = [math]::Round($fps, 1); frame_ms = $(if ($fps -gt 0) { [math]::Round(1000 / $fps, 2) } else { $null })
    cpu_pct_one_core = [math]::Round((& $d 'cpu_ms') / 10, 1)
    ws_mb_last = $b.ws_mb
    status_ms_p50 = $(if ($st.Count) { $st[[int](($st.Count - 1) / 2)] } else { $null }); status_ms_max = $(if ($st.Count) { $st[-1] } else { $null })
    host_bytes_out_per_s = $(if ($null -ne (& $d 'bytes_out')) { [math]::Round((& $d 'bytes_out'), 0) } else { $null })
    host_bytes_in_per_s = $(if ($null -ne (& $d 'bytes_in')) { [math]::Round((& $d 'bytes_in'), 0) } else { $null })
    host_pkts_out_per_s = $(if ($null -ne (& $d 'pkts_out')) { [math]::Round((& $d 'pkts_out'), 1) } else { $null })
    relayed_msgs_per_s = $(if ($null -ne (& $d 'relayed')) { [math]::Round((& $d 'relayed'), 1) } else { $null })
    routed_pkts_per_s = $(if ($null -ne (& $d 'routed')) { [math]::Round((& $d 'routed'), 1) } else { $null })
    peers_max = ($w | Measure-Object -Property peers -Maximum).Maximum
  }
}
$result.windows = @('baseline', 'join', 'steady', 'after' | ForEach-Object { Window $_ } | Where-Object { $_ })
if (Test-Path (Join-Path $soak 'fakes.json')) {
  $fj = Get-Content (Join-Path $soak 'fakes.json') -Raw | ConvertFrom-Json
  $result.fakes_ready = $fj.ready
  $result.per_fake = @($fj.fakes | ForEach-Object {
      [ordered]@{ idx = $_.idx; peer = $_.peer; slot = $_.slot; phase = $_.phase; fail = $_.fail; ready_ms = $_.phases_ms.ready; world_sync_bytes = $_.world_sync_bytes
        in_Bps = $(if ($_.steady) { $_.steady.bytes_in_per_s }); out_Bps = $(if ($_.steady) { $_.steady.bytes_out_per_s }); msgs_in_per_s = $(if ($_.steady) { $_.steady.msgs_in_per_s }); relayed_in_per_s = $(if ($_.steady) { $_.steady.relayed_in_per_s })
        hb_rtt_p50 = $_.hb_rtt_ms.p50; hb_rtt_max = $_.hb_rtt_ms.max; partial_walks = $_.counters.partial_walks; puppets = @($_.puppets).Count }
    })
}
$nf = Join-Path $soak 'net-final.json'
if (Test-Path $nf) {
  $n = Get-Content $nf -Raw | ConvertFrom-Json
  if ($n.np -and $n.np.counters) { $result.np_counters = $n.np.counters }
  if ($n.stats) { $result.kmp_stats = $n.stats }
}
$pl = Join-Path $soak 'i0-Player.log'
if (Test-Path $pl) {
  $result.player_log = [ordered]@{}
  foreach ($k in @('Exception:', 'unknown connection', 'non-network activated', 'Failed to call remote method', 'Client connected!', 'Catchup Complete!')) {
    $result.player_log[$k] = @(Select-String -Path $pl -SimpleMatch $k).Count
  }
}
$result | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 (Join-Path $soak 'report.json')

$md = New-Object System.Collections.ArrayList
[void]$md.Add("# Soak $stamp")
[void]$md.Add('')
[void]$md.Add("fakes $Fakes, pattern $Pattern, steady $Duration s, max_players $MaxPlayers, loader $($result.loader_version) sha256 $dllSha, run $run, ok $($result.ok) $($result.error)")
[void]$md.Add('')
[void]$md.Add('| window | s | fps | frame ms | CPU % of one core | status ms p50/max | host out B/s | host in B/s | relayed msg/s | routed pkt/s | peers max |')
[void]$md.Add('|---|---|---|---|---|---|---|---|---|---|---|')
foreach ($w in $result.windows) { [void]$md.Add("| $($w.phase) | $($w.seconds) | $($w.fps) | $($w.frame_ms) | $($w.cpu_pct_one_core) | $($w.status_ms_p50)/$($w.status_ms_max) | $($w.host_bytes_out_per_s) | $($w.host_bytes_in_per_s) | $($w.relayed_msgs_per_s) | $($w.routed_pkts_per_s) | $($w.peers_max) |") }
if ($result.per_fake) {
  [void]$md.Add('')
  [void]$md.Add('| fake | peer | slot | phase | ready ms | world sync B | in B/s | out B/s | msgs in/s | relayed in/s | hb rtt p50/max | partial walks | puppets |')
  [void]$md.Add('|---|---|---|---|---|---|---|---|---|---|---|---|---|')
  foreach ($f in $result.per_fake) { [void]$md.Add("| $($f.idx) | $($f.peer) | $($f.slot) | $($f.phase) $($f.fail) | $($f.ready_ms) | $($f.world_sync_bytes) | $($f.in_Bps) | $($f.out_Bps) | $($f.msgs_in_per_s) | $($f.relayed_in_per_s) | $($f.hb_rtt_p50)/$($f.hb_rtt_max) | $($f.partial_walks) | $($f.puppets) |") }
}
if ($result.np_counters) { [void]$md.Add(''); [void]$md.Add('np counters: ' + ($result.np_counters | ConvertTo-Json -Compress)) }
if ($result.player_log) { [void]$md.Add(''); [void]$md.Add('Player.log: ' + ($result.player_log | ConvertTo-Json -Compress)) }
[void]$md.Add(''); [void]$md.Add("game processes left: $($result.game_processes_left); isolation: see isolation.txt")
$md | Set-Content -Encoding utf8 (Join-Path $soak 'report.md')
Say "report: $(Join-Path $soak 'report.md')"
if ($result.ok) { exit 0 } else { exit 1 }
