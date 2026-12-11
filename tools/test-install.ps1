<#
.SYNOPSIS
  Offline test of install.ps1 / uninstall.ps1 against a fake game folder, fake Steam
  library and fake mod home in a temp dir. Never touches the real game, Steam or
  %LOCALAPPDATA%. Exit 0 = all cases passed.
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\test-install.ps1
#>
$ErrorActionPreference = 'Stop'
$tools = $PSScriptRoot
$base = Join-Path ([System.IO.Path]::GetTempPath()) ('kmp-install-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$failures = @()
$passed = 0
$selfProc = (Get-Process -Id $PID).ProcessName
$noProc = 'kmp-no-such-process-' + [guid]::NewGuid().ToString('N').Substring(0, 6)

function Write-Bytes([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path -Parent) | Out-Null
    [System.IO.File]::WriteAllBytes($Path, [System.Text.Encoding]::ASCII.GetBytes($Text))
}

# Fresh fake world: steam root with a second library holding the game, a mod home, our dll.
function New-World([string]$name) {
    $w = Join-Path $base $name
    $steam = Join-Path $w 'Steam'
    $lib = Join-Path $w 'Library2'
    $game = Join-Path $lib 'steamapps\common\Kingdom Two Crowns'
    $vdfLib = $lib -replace '\\', '\\'
    Write-Bytes (Join-Path $steam 'steamapps\libraryfolders.vdf') ("`"libraryfolders`"`r`n{`r`n`t`"0`"`r`n`t{`r`n`t`t`"path`"`t`t`"$vdfLib`"`r`n`t}`r`n}`r`n")
    Write-Bytes (Join-Path $lib 'steamapps\appmanifest_701160.acf') "`"AppState`"`r`n{`r`n`t`"appid`"`t`t`"701160`"`r`n`t`"installdir`"`t`t`"Kingdom Two Crowns`"`r`n}`r`n"
    Write-Bytes (Join-Path $game 'KingdomTwoCrowns.exe') 'fake exe'
    Write-Bytes (Join-Path $game 'GameAssembly.dll') 'fake game assembly'
    Write-Bytes (Join-Path $game 'KingdomTwoCrowns_Data\globalgamemanagers') 'fake data'
    $dll = Join-Path $w 'src\version.dll'
    Write-Bytes $dll 'MZ fake kmp-loader build: kingdom-multiplayer marker v2'
    return @{ root = $w; steam = $steam; game = $game; home = (Join-Path $w 'home\kingdom-multiplayer'); dll = $dll }
}

function Get-Tree([string[]]$dirs) {
    $h = [ordered]@{}
    foreach ($d in $dirs) {
        if (-not (Test-Path -LiteralPath $d)) { continue }
        foreach ($f in Get-ChildItem -LiteralPath $d -Recurse -File -Force | Sort-Object FullName) {
            $h[$f.FullName] = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash
        }
    }
    return $h
}

function Same-Tree($a, $b) {
    if ($a.Count -ne $b.Count) { return $false }
    foreach ($k in $a.Keys) { if (-not $b.Contains($k) -or $b[$k] -ne $a[$k]) { return $false } }
    return $true
}

function Invoke-Script([string]$script, [string[]]$argv) {
    # child errors arrive on stderr; PS 5.1 turns them into terminating errors under 'Stop'
    $ErrorActionPreference = 'Continue'
    $out = & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $tools $script) @argv 2>&1 | Out-String
    return @{ code = $LASTEXITCODE; out = $out }
}
function Install($w, [string[]]$extra = @()) {
    Invoke-Script 'install.ps1' (@('-SteamDir', $w.steam, '-HomeDir', $w.home, '-DllPath', $w.dll, '-ProcessName', $noProc) + $extra)
}
function Uninstall($w, [string[]]$extra = @()) {
    Invoke-Script 'uninstall.ps1' (@('-GameDir', $w.game, '-ProcessName', $noProc) + $extra)
}

function Check([string]$case, [bool]$cond, [string]$detail = '') {
    if ($cond) { $script:passed++; Write-Host "  ok   $case" -ForegroundColor Green }
    else { $script:failures += "$case $detail"; Write-Host "  FAIL $case $detail" -ForegroundColor Red }
}

try {
    Write-Host "test dir: $base"

    # 1. clean install found through libraryfolders.vdf, then uninstall -> byte-identical tree
    $w = New-World 'clean'
    $before = Get-Tree @($w.game, (Split-Path $w.home -Parent))
    $r = Install $w
    Check 'clean: install exit 0' ($r.code -eq 0) $r.out
    Check 'clean: found game via libraryfolders.vdf' ($r.out -match [regex]::Escape($w.game))
    Check 'clean: version.dll installed' ((Get-FileHash (Join-Path $w.game 'version.dll')).Hash -eq (Get-FileHash $w.dll).Hash)
    Check 'clean: kmp.toml written' ((Get-FileHash (Join-Path $w.home 'kmp.toml')).Hash -eq (Get-FileHash (Join-Path $tools 'kmp.default.toml')).Hash)
    $man = Get-Content -Raw (Join-Path $w.game 'kingdom-multiplayer.install.json') | ConvertFrom-Json
    Check 'clean: manifest lists 2 files' (@($man.files).Count -eq 2)
    $r = Uninstall $w
    Check 'clean: uninstall exit 0' ($r.code -eq 0) $r.out
    Check 'clean: tree byte-identical after uninstall' (Same-Tree $before (Get-Tree @($w.game, (Split-Path $w.home -Parent))))
    Check 'clean: home folder removed (we created it)' (-not (Test-Path $w.home))

    # 2. dry run writes nothing
    $w = New-World 'dryrun'
    $before = Get-Tree @($w.root)
    $r = Install $w @('-DryRun')
    Check 'dryrun: exit 0' ($r.code -eq 0) $r.out
    Check 'dryrun: nothing written' (Same-Tree $before (Get-Tree @($w.root)))

    # 3. foreign version.dll refused, untouched
    $w = New-World 'foreign'
    Write-Bytes (Join-Path $w.game 'version.dll') 'MZ some other mod loader'
    $before = Get-Tree @($w.game, (Split-Path $w.home -Parent))
    $r = Install $w
    Check 'foreign: refused (non-zero exit)' ($r.code -ne 0)
    Check 'foreign: clear message' ($r.out -match 'another mod')
    Check 'foreign: tree untouched' (Same-Tree $before (Get-Tree @($w.game, (Split-Path $w.home -Parent))))

    # 4. foreign + -Force: backed up; reinstall keeps the original backup; uninstall restores it
    $r = Install $w @('-Force')
    Check 'force: exit 0' ($r.code -eq 0) $r.out
    $bk = @(Get-ChildItem $w.game -Filter 'version.dll.kmp-backup-*')
    Check 'force: one backup' ($bk.Count -eq 1)
    Write-Bytes $w.dll 'MZ fake kmp-loader build: kingdom-multiplayer marker v3'
    $r = Install $w
    Check 'force: reinstall (update) exit 0' ($r.code -eq 0) $r.out
    Check 'force: still one backup after update' (@(Get-ChildItem $w.game -Filter 'version.dll.kmp-backup-*').Count -eq 1)
    Check 'force: updated dll installed' ((Get-FileHash (Join-Path $w.game 'version.dll')).Hash -eq (Get-FileHash $w.dll).Hash)
    $r = Uninstall $w
    Check 'force: uninstall exit 0' ($r.code -eq 0) $r.out
    Check 'force: other mod restored byte-identical' (Same-Tree $before (Get-Tree @($w.game, (Split-Path $w.home -Parent))))

    # 5. unmanifested older build of ours is adopted (replaced without -Force, not restored)
    $w = New-World 'adopt'
    Write-Bytes (Join-Path $w.game 'version.dll') 'MZ hand-copied dev build kingdom-multiplayer v1'
    $r = Install $w
    Check 'adopt: exit 0 without -Force' ($r.code -eq 0) $r.out
    Check 'adopt: no backup made' (@(Get-ChildItem $w.game -Filter 'version.dll.kmp-backup-*').Count -eq 0)
    $r = Uninstall $w
    Check 'adopt: uninstall leaves no version.dll' ($r.code -eq 0 -and -not (Test-Path (Join-Path $w.game 'version.dll'))) $r.out

    # 6. pre-existing kmp.toml untouched and kept; an edited one is kept too
    $w = New-World 'toml'
    Write-Bytes (Join-Path $w.home 'kmp.toml') "tick_hooks = false`r`n# user's own`r`n"
    $before = Get-Tree @($w.home)
    $r = Install $w
    Check 'toml: install exit 0' ($r.code -eq 0) $r.out
    Check 'toml: existing kmp.toml untouched' (Same-Tree $before (Get-Tree @($w.home)))
    $r = Uninstall $w
    Check 'toml: survives uninstall' ($r.code -eq 0 -and (Same-Tree $before (Get-Tree @($w.home)))) $r.out
    $w = New-World 'toml-edited'
    $r = Install $w
    Add-Content -LiteralPath (Join-Path $w.home 'kmp.toml') -Value 'mute_audio = true'
    $r = Uninstall $w
    Check 'toml: edited default kept on uninstall' ($r.code -eq 0 -and (Test-Path (Join-Path $w.home 'kmp.toml'))) $r.out

    # 7. game running -> refused (process name injected: this test's own process)
    $w = New-World 'running'
    $before = Get-Tree @($w.root)
    $r = Invoke-Script 'install.ps1' @('-GameDir', $w.game, '-HomeDir', $w.home, '-DllPath', $w.dll, '-ProcessName', $selfProc)
    Check 'running: install refused' ($r.code -ne 0 -and $r.out -match 'Close the game') $r.out
    Check 'running: nothing written' (Same-Tree $before (Get-Tree @($w.root)))
    $null = Install $w
    $r = Invoke-Script 'uninstall.ps1' @('-GameDir', $w.game, '-ProcessName', $selfProc)
    Check 'running: uninstall refused' ($r.code -ne 0 -and (Test-Path (Join-Path $w.game 'version.dll'))) $r.out

    # 8. version.dll replaced by something else after install -> uninstall leaves it, keeps record
    $w = New-World 'changed'
    $null = Install $w
    Write-Bytes (Join-Path $w.game 'version.dll') 'MZ replaced by another mod'
    $r = Uninstall $w
    Check 'changed: uninstall exits non-zero' ($r.code -ne 0) $r.out
    Check 'changed: foreign file left in place' ((Get-Content -Raw (Join-Path $w.game 'version.dll')) -eq 'MZ replaced by another mod')
    Check 'changed: record kept' (Test-Path (Join-Path $w.game 'kingdom-multiplayer.install.json'))

    # 9. uninstall with no record fails cleanly
    $w = New-World 'norecord'
    $r = Uninstall $w
    Check 'norecord: fails with message' ($r.code -ne 0 -and $r.out -match 'No kingdom-multiplayer install record') $r.out

    # 10. source dll without our marker refused
    $w = New-World 'badsrc'
    Write-Bytes $w.dll 'MZ not ours'
    $r = Install $w
    Check 'badsrc: refused' ($r.code -ne 0 -and -not (Test-Path (Join-Path $w.game 'version.dll'))) $r.out
} finally {
    if (Test-Path -LiteralPath $base) { Remove-Item -Recurse -Force -LiteralPath $base }
}

Write-Host ''
if ($failures.Count) { Write-Host "test-install: $passed passed, $($failures.Count) FAILED" -ForegroundColor Red; exit 1 }
Write-Host "test-install: $passed passed, 0 failed" -ForegroundColor Green
exit 0
