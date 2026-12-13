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
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

# A content pack folder as a release carries it.
function New-Pack([string]$Dir, [string]$Body = 'v1') {
    Write-Bytes (Join-Path $Dir 'mod.toml') "id = `"test`" # $Body"
    Write-Bytes (Join-Path $Dir 'content\a.toml') "a $Body"
    Write-Bytes (Join-Path $Dir 'sprites\a.png') "png $Body"
}

# The kmp.toml the 0.1.3 installer wrote (the default file up to [difficulty], without local_port).
function Get-OldDefault {
    $t = [System.IO.File]::ReadAllText((Join-Path $tools 'kmp.default.toml'))
    $t = $t.Substring(0, $t.IndexOf('[counter]')).TrimEnd() + "`r`n"
    return [regex]::Replace($t, '(?s)# A second game copy.*?local_port = \d+\r\n', '')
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

    # 6. the player's own kmp.toml keeps its lines and comes back on uninstall; an edited one is kept too
    $w = New-World 'toml'
    Write-Bytes (Join-Path $w.home 'kmp.toml') "tick_hooks = false`r`n# user's own`r`n"
    $before = Get-Tree @($w.home)
    $r = Install $w
    Check 'toml: install exit 0' ($r.code -eq 0) $r.out
    Check 'toml: the player''s lines are kept' ([System.IO.File]::ReadAllText((Join-Path $w.home 'kmp.toml')).StartsWith("tick_hooks = false`r`n") -and [System.IO.File]::ReadAllText((Join-Path $w.home 'kmp.toml')).Contains("# user's own"))
    $r = Uninstall $w
    Check 'toml: survives uninstall' ($r.code -eq 0 -and (Same-Tree $before (Get-Tree @($w.home)))) $r.out
    $w = New-World 'toml-edited'
    $r = Install $w
    Add-Content -LiteralPath (Join-Path $w.home 'kmp.toml') -Value 'mute_audio = true'
    $r = Uninstall $w
    Check 'toml: edited default kept on uninstall' ($r.code -eq 0 -and (Test-Path (Join-Path $w.home 'kmp.toml'))) $r.out

    # 6b. upgrade from a 0.1.3 kmp.toml the player changed: every line stays, missing settings are added
    $w = New-World 'toml-old'
    $old = (Get-OldDefault).Replace('max_players = 8', 'max_players = 5   # us five').Replace('all_aboard = true', 'all_aboard = false')
    Check 'old toml: the fixture lacks the new keys' ($old -notmatch 'local_port|\[mods\]|\[counter\]' -and $old -match 'max_multiplier')
    $tomlPath = Join-Path $w.home 'kmp.toml'
    Write-Bytes $tomlPath $old
    $r = Install $w
    $new = [System.IO.File]::ReadAllText($tomlPath)
    Check 'old toml: install exit 0' ($r.code -eq 0) $r.out
    $want = @($old -split "`r`n" | Where-Object { $_ }); $i = 0
    foreach ($l in ($new -split "`r`n")) { if ($i -lt $want.Count -and $l -ceq $want[$i]) { $i++ } }
    Check 'old toml: every line of the player is still there, in order' ($i -eq $want.Count) "$i of $($want.Count)"
    Check 'old toml: every section once' (@('rules', 'difficulty', 'counter', 'offscreen', 'mods', 'coinfall', 'director' | Where-Object { [regex]::Matches($new, "(?m)^\[$_\]").Count -ne 1 }).Count -eq 0) $new
    Check 'old toml: local_port is above the first section' ($new.IndexOf('local_port = 47390') -gt 0 -and $new.IndexOf('local_port = 47390') -lt $new.IndexOf('[rules]'))
    Check 'old toml: coinfall is there and on (the default since 12-13)' ($new -match '(?s)\[mods\].*\ncoinfall = true')
    $bk = @(Get-ChildItem $w.home -Filter 'kmp.toml.backup-*')
    Check 'old toml: one backup, byte-identical' ($bk.Count -eq 1 -and [System.IO.File]::ReadAllText($bk[0].FullName) -ceq $old)
    $r = Install $w
    Check 'old toml: a second install changes nothing' ([System.IO.File]::ReadAllText($tomlPath) -ceq $new -and @(Get-ChildItem $w.home -Filter 'kmp.toml.backup-*').Count -eq 1) $r.out
    $r = Uninstall $w
    Check 'old toml: uninstall puts the old file back' ($r.code -eq 0 -and [System.IO.File]::ReadAllText($tomlPath) -ceq $old -and @(Get-ChildItem $w.home -Force).Count -eq 1) $r.out
    $null = Install $w
    [System.IO.File]::WriteAllText($tomlPath, [System.IO.File]::ReadAllText($tomlPath).Replace('coinfall = true', 'coinfall = false'))
    $r = Install $w
    Check 'old toml: coinfall = false survives an update' ([System.IO.File]::ReadAllText($tomlPath) -match '\ncoinfall = false') $r.out
    $r = Uninstall $w
    Check 'old toml: edited after the install: kept on uninstall' ($r.code -eq 0 -and [System.IO.File]::ReadAllText($tomlPath) -match '\ncoinfall = false') $r.out

    # 6c. the same with an untouched 0.1.3 default we recorded: replaced by the new default file
    $w = New-World 'toml-ours'
    $tomlPath = Join-Path $w.home 'kmp.toml'
    Write-Bytes $tomlPath (Get-OldDefault)
    Write-Bytes (Join-Path $w.game 'version.dll') 'MZ kingdom-multiplayer 0.1.3'
    $rec = @{ installed_at = 'x'; version = '0.1.3'; home_dir = $w.home; home_created = $true; backups = @(); files = @(
        @{ root = 'game'; rel = 'version.dll'; sha256 = (Get-FileHash (Join-Path $w.game 'version.dll')).Hash.ToLowerInvariant() },
        @{ root = 'home'; rel = 'kmp.toml'; sha256 = (Get-FileHash $tomlPath).Hash.ToLowerInvariant() }) }
    [System.IO.File]::WriteAllText((Join-Path $w.game 'kingdom-multiplayer.install.json'), ($rec | ConvertTo-Json -Depth 5))
    $r = Install $w
    Check 'toml ours: replaced by the new default' ($r.code -eq 0 -and (Get-FileHash $tomlPath).Hash -eq (Get-FileHash (Join-Path $tools 'kmp.default.toml')).Hash) $r.out
    Check 'toml ours: no backup file' (@(Get-ChildItem $w.home -Filter 'kmp.toml.backup-*').Count -eq 0)
    $r = Uninstall $w
    Check 'toml ours: home gone after uninstall' ($r.code -eq 0 -and -not (Test-Path $w.home)) $r.out

    # 6d. odd files: LF line ends, a key only in a comment, an unknown section, an accent in ANSI
    $w = New-World 'toml-odd'
    $tomlPath = Join-Path $w.home 'kmp.toml'
    New-Item -ItemType Directory -Force -Path $w.home | Out-Null
    $odd = [System.Text.Encoding]::GetEncoding(28591).GetBytes("# caf$([char]0xE9)`nenabled = true`n[mods]`ndirector = true`n`n[mine]`nx = 1")
    [System.IO.File]::WriteAllBytes($tomlPath, $odd)
    $r = Install $w
    $t = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($tomlPath))
    Check 'odd toml: LF kept, accent byte kept' ($r.code -eq 0 -and -not $t.Contains("`r") -and $t.StartsWith("# caf$([char]0xE9)`nenabled = true`n")) $r.out
    Check 'odd toml: coinfall joins the [mods] that is there' ($t -match '(?s)\[mods\]\ndirector = true\n#.*?\ncoinfall = true\n\n\[mine\]\nx = 1\n' -and [regex]::Matches($t, '(?m)^\[mods\]').Count -eq 1) $t

    # 6d2. a byte order mark before a first [section], and keys written as section.key at the top
    $w = New-World 'toml-bom'
    $tomlPath = Join-Path $w.home 'kmp.toml'
    $l1 = [System.Text.Encoding]::GetEncoding(28591)
    $bom = $l1.GetString([byte[]](0xEF, 0xBB, 0xBF))
    New-Item -ItemType Directory -Force -Path $w.home | Out-Null
    [System.IO.File]::WriteAllText($tomlPath, $bom + "[rules]`r`nall_aboard = false`r`n", $l1)
    $r = Install $w
    $t = $l1.GetString([System.IO.File]::ReadAllBytes($tomlPath))
    Check 'bom toml: the mark stays first, the section stays whole' ($r.code -eq 0 -and $t.StartsWith($bom) -and $t.LastIndexOf($bom) -eq 0 -and $t -match '(?m)^\[rules\]\r?\nall_aboard = false' -and [regex]::Matches($t, '(?m)^all_aboard').Count -eq 1) $t
    $w = New-World 'toml-dotted'
    $tomlPath = Join-Path $w.home 'kmp.toml'
    Write-Bytes $tomlPath "mods.coinfall = true`r`nrules.all_aboard = false`r`n[rules]`r`nany_crown_loss = true`r`n"
    $r = Install $w
    $t = [System.IO.File]::ReadAllText($tomlPath)
    Check 'dotted toml: no second line for a key that is set' ($r.code -eq 0 -and [regex]::Matches($t, '(?m)^(rules\.)?all_aboard').Count -eq 1 -and [regex]::Matches($t, '(?m)^(mods\.)?coinfall\s*=').Count -eq 1 -and $t -match '(?m)^\[mods\]' -and $t -match '(?m)^extras_host_only') $t

    # 6d3. a Windows user name with accents: uninstall finds the same home folder again
    $w = New-World "J$([char]0xE9)r$([char]0x142)"
    $packs = Join-Path $w.root 'packs'
    New-Pack (Join-Path $packs 'steeds-test')
    $null = Install $w @('-PacksDir', $packs)
    Check 'accents: installed' ((Test-Path (Join-Path $w.home 'kmp.toml')) -and (Test-Path (Join-Path $w.home 'packs\steeds-test\mod.toml')))
    $r = Uninstall $w
    Check 'accents: home gone after uninstall' ($r.code -eq 0 -and -not (Test-Path $w.home)) $r.out

    # 6e. content packs
    $w = New-World 'packs'
    $packs = Join-Path $w.root 'packs'
    New-Pack (Join-Path $packs 'steeds-test')
    $mine = Join-Path $w.home 'packs\my-own'
    New-Pack $mine 'mine'
    Write-Bytes (Join-Path $w.home 'kmp.toml') ([System.IO.File]::ReadAllText((Join-Path $tools 'kmp.default.toml')))
    $before = Get-Tree @($w.home, $w.game)
    $inst = Join-Path $w.home 'packs\steeds-test'
    $pa = @('-PacksDir', $packs)
    $r = Install $w ($pa + '-DryRun')
    Check 'packs: dry run writes nothing and names the pack' ((Same-Tree $before (Get-Tree @($w.home, $w.game))) -and $r.out -match 'pack steeds-test: install') $r.out
    $r = Install $w $pa
    Check 'packs: installed as shipped' ($r.code -eq 0 -and (@(Get-ChildItem $inst -Recurse -File).Count -eq 3) -and [System.IO.File]::ReadAllText((Join-Path $inst 'sprites\a.png')) -eq 'png v1') $r.out
    Remove-Item (Join-Path $packs 'steeds-test\content\a.toml')
    New-Pack (Join-Path $packs 'steeds-test') 'v2'
    Move-Item (Join-Path $packs 'steeds-test\content\a.toml') (Join-Path $packs 'steeds-test\content\b.toml')
    $r = Install $w $pa
    Check 'packs: an update replaces the pack and leaves nothing of the old one' ($r.code -eq 0 -and ((Get-ChildItem $inst -Recurse -File | Sort-Object FullName | ForEach-Object { $_.Name }) -join ' ') -eq 'b.toml mod.toml a.png' -and [System.IO.File]::ReadAllText((Join-Path $inst 'sprites\a.png')) -eq 'png v2') $r.out
    $r = Uninstall $w
    Check 'packs: uninstall leaves the player''s own pack and config, nothing else' ($r.code -eq 0 -and (Same-Tree $before (Get-Tree @($w.home, $w.game))) -and -not (Test-Path $inst)) $r.out
    $null = Install $w $pa
    Write-Bytes (Join-Path $inst 'content\b.toml') 'changed by the player'
    New-Pack (Join-Path $packs 'steeds-test') 'v3'
    $edited = Get-Tree @($inst)
    $r = Install $w $pa
    Check 'packs: a changed pack stays on update, with a message' ($r.code -eq 0 -and (Same-Tree $edited (Get-Tree @($inst))) -and $r.out -match 'steeds-test.*so it') $r.out
    $r = Uninstall $w
    Check 'packs: a changed pack stays on uninstall' ($r.code -eq 0 -and (Same-Tree $edited (Get-Tree @($inst)))) $r.out
    $w = New-World 'packs-drop'
    $packs = Join-Path $w.root 'packs'
    New-Pack (Join-Path $packs 'one'); New-Pack (Join-Path $packs 'two')
    $null = Install $w @('-PacksDir', $packs)
    Write-Bytes (Join-Path $w.home 'packs\one\content\extra.toml') 'the player added this'
    $r = Uninstall $w
    Check 'packs: a pack with an added file stays whole, the other goes' ($r.code -eq 0 -and @(Get-ChildItem (Join-Path $w.home 'packs\one') -Recurse -File).Count -eq 4 -and -not (Test-Path (Join-Path $w.home 'packs\two'))) $r.out
    Remove-Item -Recurse -Force $w.home
    $null = Install $w @('-PacksDir', $packs)
    Remove-Item -Recurse -Force (Join-Path $packs 'two')
    $r = Install $w @('-PacksDir', $packs)
    Check 'packs: a pack the new version lacks is removed' ($r.code -eq 0 -and -not (Test-Path (Join-Path $w.home 'packs\two')) -and (Test-Path (Join-Path $w.home 'packs\one'))) $r.out
    $r = Uninstall $w
    Check 'packs: home folder gone after uninstall' ($r.code -eq 0 -and -not (Test-Path $w.home)) $r.out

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
