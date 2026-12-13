<#
.SYNOPSIS
  Starts a second Kingdom Two Crowns copy on this PC that joins the first copy's game
  (docs/design/TWO-COPIES-PER-PC.md). Both copies use the same Steam account.
.DESCRIPTION
  - finds the game folder the way the installer does; refuses if kingdom-multiplayer is not installed
  - starts KingdomTwoCrowns.exe directly (SteamAppId set, so Steam does not relaunch it), windowed
  - the copy's saves go to %LOCALAPPDATA%\kingdom-multiplayer\profiles\second (never the real save
    folder; the mod refuses to run this copy if it cannot redirect them), its logs and kmp.toml to
    %LOCALAPPDATA%\kingdom-multiplayer\second, its Player.log there too
  - the copy never creates, joins or leaves a Steam lobby; it joins the first copy over 127.0.0.1
    (local_port from your kmp.toml, which is only read) once it is in a game, and again after a leave
  - the window settings the game stores in the registry are put back when the copy exits, so the
    first copy does not start windowed next time
  - one second copy at a time
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\second-copy.ps1
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\second-copy.ps1 -DryRun
#>
param(
    [string]$GameDir = '',
    [string]$SteamDir = '',
    # Main mod home (its kmp.toml is read for local_port). Default %LOCALAPPDATA%\kingdom-multiplayer.
    [string]$HomeDir = '',
    # The second copy's own home. Default <main home>\second.
    [string]$SecondHome = '',
    [int]$Width = 1280,
    [int]$Height = 720,
    # Print the plan as JSON, start nothing, write nothing.
    [switch]$DryRun,
    # Registry key holding the game's window settings (tests pass a scratch key).
    [string]$RegistryKey = 'HKCU:\Software\noio\KingdomTwoCrowns',
    # Process name of the first copy (only for the "is it running" note; tests pass another name).
    [string]$ProcessName = 'KingdomTwoCrowns',
    # Executable started in the game folder (tests start a harmless stand-in, never the game).
    [string]$ExeName = 'KingdomTwoCrowns.exe'
)
. "$PSScriptRoot\common.ps1"

$DefaultLocalPort = 47390

# local_port from a kmp.toml text (top level, before any [section]); default when absent.
function Get-LocalPort([string]$TomlText) {
    $port = $DefaultLocalPort
    foreach ($line in ($TomlText -split "`r?`n")) {
        $l = ($line -replace '#.*$', '').Trim()
        if ($l.StartsWith('[')) { break }
        if ($l -match '^local_port\s*=\s*(\d+)$') { $port = [int]$Matches[1] }
    }
    return $port
}

# Everything from the first [section] of a kmp.toml text on: the second copy must run the same mods
# with the same settings as the first, or the join is refused ("mods differ").
function Get-TomlSections([string]$TomlText) {
    $m = [regex]::Match($TomlText, '(?m)^[ \t]*\[')
    if (-not $m.Success) { return '' }
    return "`r`n" + $TomlText.Substring($m.Index).TrimEnd() + "`r`n"
}

function New-SecondToml([int]$Port, [string]$Sections = '') {
    return "# Written by second-copy.ps1 for the second game copy on this PC. Rewritten on every start.`r`n" +
        "enabled = true`r`nmute_audio = false`r`ntick_hooks = false`r`nctl_port = 0`r`ncoop_hooks = true`r`n" +
        "# The first copy on this PC listens here while it hosts or is joined.`r`nlocal_port = $Port`r`n" + $Sections
}

# The game's window values (Unity "Screenmanager*") under $Key: name -> @{ value; kind }.
function Save-WindowPrefs([string]$Key) {
    $saved = @{}
    if (-not (Test-Path -LiteralPath $Key)) { return $saved }
    $k = Get-Item -LiteralPath $Key
    foreach ($n in $k.GetValueNames()) {
        if ($n -like 'Screenmanager*') {
            $saved[$n] = @{ value = $k.GetValue($n, $null, 'DoNotExpandEnvironmentNames'); kind = $k.GetValueKind($n) }
        }
    }
    return $saved
}

function Restore-WindowPrefs([string]$Key, [hashtable]$Saved) {
    if (-not (Test-Path -LiteralPath $Key)) { return 0 }
    $n = 0
    $k = Get-Item -LiteralPath $Key
    foreach ($name in $k.GetValueNames()) {
        if ($name -like 'Screenmanager*' -and -not $Saved.ContainsKey($name)) {
            Remove-ItemProperty -LiteralPath $Key -Name $name
            $n++
        }
    }
    foreach ($name in $Saved.Keys) {
        $v = $Saved[$name]
        New-ItemProperty -LiteralPath $Key -Name $name -Value $v.value -PropertyType $v.kind -Force | Out-Null
        $n++
    }
    return $n
}

# ---------------------------------------------------------------- plan
$game = Get-GameDir $GameDir $SteamDir
$dll = Join-Path $game 'version.dll'
if (-not (Test-Path -LiteralPath $dll) -or -not (Test-OurDll $dll)) {
    throw "kingdom-multiplayer is not installed in $game (no version.dll of ours). Run Install.bat first."
}
# 0.1.0 does not know second-copy mode: started this way it would use the real saves and the normal
# Steam lobby flow. Only a dll that reads KMP_SECOND_COPY (0.2.0 and later) may be started.
$dllText = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($dll))
if (-not $dllText.Contains('KMP_SECOND_COPY')) {
    throw "The installed kingdom-multiplayer is too old for a second copy (needs 0.2.0 or later). Install the newer release first."
}
$mainHome = Get-KmpHome $HomeDir
if (-not $SecondHome) { $SecondHome = Join-Path $mainHome 'second' }
$full = [System.IO.Path]::GetFullPath($SecondHome).TrimEnd('\')
if ($full -ieq [System.IO.Path]::GetFullPath($mainHome).TrimEnd('\')) { throw "The second copy needs its own home, not $mainHome." }
if ($full -match '\\LocalLow\\' -or $full -match '\\noio(\\|$)') { throw "$full is inside the game's real save tree." }
$mainToml = Join-Path $mainHome 'kmp.toml'
$port = $DefaultLocalPort
$sections = ''
if (Test-Path -LiteralPath $mainToml) {
    $mainText = Get-Content -Raw -LiteralPath $mainToml
    $port = Get-LocalPort $mainText
    $sections = Get-TomlSections $mainText
}
if ($port -le 0 -or $port -gt 65535) { throw "local_port = $port in ${mainToml}: second copies are off. Set local_port = $DefaultLocalPort (or another free port) and start the first copy again." }

$exe = Join-Path $game $ExeName
$logFile = Join-Path $SecondHome 'Player.log'
$gameArgs = @('-screen-fullscreen', '0', '-screen-width', "$Width", '-screen-height', "$Height", '-logFile', $logFile)
$envSet = [ordered]@{ SteamAppId = $script:KmpAppId; SteamGameId = $script:KmpAppId; KMP_SECOND_COPY = '1'; KMP_HOME = $SecondHome }
$envRemove = @('KMP_TEST_PROFILE', 'KMP_CTL_PORT', 'KMP_DISABLE', 'KMP_PLAYFAB', 'KMP_FPS', 'KMP_WINDOW_POS')
$profileDir = Join-Path $env:LOCALAPPDATA 'kingdom-multiplayer\profiles\second'

if ($DryRun) {
    [ordered]@{
        exe = $exe; workdir = $game; args = $gameArgs; env = $envSet; env_removed = $envRemove
        home = $SecondHome; toml = (New-SecondToml $port $sections); local_port = $port; saves = $profileDir; registry_key = $RegistryKey
    } | ConvertTo-Json -Depth 4
    exit 0
}

# ---------------------------------------------------------------- run
$mutex = New-Object System.Threading.Mutex($false, 'Local\kingdom-multiplayer-second-copy')
if (-not $mutex.WaitOne(0)) { throw 'A second copy is already running (one at a time).' }
try {
    Write-Step "Game folder: $game"
    Write-Step "Second copy home: $SecondHome (saves: $profileDir)"
    if (-not (Test-GameRunning $ProcessName)) {
        Write-Warn2 "The first copy is not running. Start it and host or join; this copy joins it on 127.0.0.1:$port once both are in a game."
    }
    New-Item -ItemType Directory -Force -Path $SecondHome | Out-Null
    Write-Utf8NoBom (Join-Path $SecondHome 'kmp.toml') (New-SecondToml $port $sections)
    $saved = Save-WindowPrefs $RegistryKey

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe
    $psi.WorkingDirectory = $game
    $psi.UseShellExecute = $false
    $psi.Arguments = ($gameArgs | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
    foreach ($k in $envSet.Keys) { $psi.EnvironmentVariables[$k] = $envSet[$k] }
    foreach ($k in $envRemove) { if ($psi.EnvironmentVariables.ContainsKey($k)) { $psi.EnvironmentVariables.Remove($k) } }
    $p = [System.Diagnostics.Process]::Start($psi)
    Write-Ok "Second copy started (pid $($p.Id)). It joins the first copy by itself. Close its window to stop it."
    $p.WaitForExit()
    $n = Restore-WindowPrefs $RegistryKey $saved
    Write-Ok "Second copy exited (code $($p.ExitCode)); $n window setting(s) put back."
} finally {
    $mutex.ReleaseMutex()
    $mutex.Dispose()
}
