<#
.SYNOPSIS
  Offline test of second-copy.ps1 against a fake game folder, fake Steam library, fake mod home
  and a scratch registry key in a temp dir. Never touches the real game, Steam, your saves or
  HKCU\Software\noio. The "game" it starts is a copy of whoami.exe (kmp-test-standin.exe), which exits at once; no
  process named KingdomTwoCrowns.exe is ever started.
  Exit 0 = all cases passed.
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\test-second-copy.ps1
#>
$ErrorActionPreference = 'Stop'
$tools = $PSScriptRoot
$script = Join-Path $tools 'second-copy.ps1'
$base = Join-Path ([System.IO.Path]::GetTempPath()) ('kmp-second-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$regKey = 'HKCU:\Software\kingdom-multiplayer-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
$noProc = 'kmp-no-such-process-' + [guid]::NewGuid().ToString('N').Substring(0, 6)
$failures = @()
$passed = 0

function Write-Bytes([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path -Parent) | Out-Null
    [System.IO.File]::WriteAllBytes($Path, [System.Text.Encoding]::ASCII.GetBytes($Text))
}

function New-World([string]$name, [switch]$NoDll, [switch]$ForeignDll, [switch]$OldDll) {
    $w = Join-Path $base $name
    $steam = Join-Path $w 'Steam'
    $lib = Join-Path $w 'Library2'
    $game = Join-Path $lib 'steamapps\common\Kingdom Two Crowns'
    $vdfLib = $lib -replace '\\', '\\'
    Write-Bytes (Join-Path $steam 'steamapps\libraryfolders.vdf') ("`"libraryfolders`"`r`n{`r`n`t`"0`"`r`n`t{`r`n`t`t`"path`"`t`t`"$vdfLib`"`r`n`t}`r`n}`r`n")
    Write-Bytes (Join-Path $lib 'steamapps\appmanifest_701160.acf') "`"AppState`"`r`n{`r`n`t`"appid`"`t`t`"701160`"`r`n`t`"installdir`"`t`t`"Kingdom Two Crowns`"`r`n}`r`n"
    New-Item -ItemType Directory -Force -Path $game | Out-Null
    Write-Bytes (Join-Path $game 'KingdomTwoCrowns.exe') 'fake exe'
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\whoami.exe') -Destination (Join-Path $game 'kmp-test-standin.exe')
    if (-not $NoDll) {
        $marker = if ($ForeignDll) { 'MZ some other mod' } elseif ($OldDll) { 'MZ fake kmp-loader 0.1.0: kingdom-multiplayer marker' } else { 'MZ fake kmp-loader 0.2.0: kingdom-multiplayer marker KMP_SECOND_COPY' }
        Write-Bytes (Join-Path $game 'version.dll') $marker
    }
    return @{ root = $w; steam = $steam; game = $game; home = (Join-Path $w 'home\kingdom-multiplayer') }
}

function Invoke-Second([hashtable]$w, [string[]]$extra) {
    $a = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $script, '-SteamDir', $w.steam, '-HomeDir', $w.home, '-RegistryKey', $regKey, '-ProcessName', $noProc) + $extra
    $ErrorActionPreference = 'Continue'
    $out = & powershell @a 2>&1 | Out-String
    return @{ code = $LASTEXITCODE; out = $out }
}

function Check([string]$name, [bool]$ok, [string]$detail = '') {
    if ($ok) { $script:passed++; Write-Host "  PASS $name" -ForegroundColor Green }
    else { $script:failures += $name; Write-Host "  FAIL $name $detail" -ForegroundColor Red }
}

try {
    # 1. Dry run: the plan.
    $w = New-World 'plan'
    Write-Bytes (Join-Path $w.home 'kmp.toml') "enabled = true`r`nlocal_port = 47395 # ours`r`n[rules]`r`nlocal_port = 1`r`n"
    $tomlBefore = Get-Content -Raw -LiteralPath (Join-Path $w.home 'kmp.toml')
    $r = Invoke-Second $w @('-DryRun')
    Check 'dry run exits 0' ($r.code -eq 0) $r.out
    $plan = $r.out | ConvertFrom-Json
    Check 'starts the game exe directly' ($plan.exe -eq (Join-Path $w.game 'KingdomTwoCrowns.exe') -and $plan.workdir -eq $w.game) $plan.exe
    Check 'SteamAppId and SteamGameId 701160' ($plan.env.SteamAppId -eq '701160' -and $plan.env.SteamGameId -eq '701160')
    Check 'KMP_SECOND_COPY=1' ($plan.env.KMP_SECOND_COPY -eq '1')
    $second = Join-Path $w.home 'second'
    Check 'own KMP_HOME under the mod home' ($plan.env.KMP_HOME -eq $second) $plan.env.KMP_HOME
    Check 'windowed' (($plan.args -join ' ') -like '-screen-fullscreen 0 -screen-width 1280 -screen-height 720*')
    $li = [array]::IndexOf([string[]]$plan.args, '-logFile')
    Check 'Player.log in its own home' ($li -ge 0 -and $plan.args[$li + 1] -eq (Join-Path $second 'Player.log'))
    Check 'rig-only env removed' (@($plan.env_removed) -contains 'KMP_TEST_PROFILE' -and @($plan.env_removed) -contains 'KMP_CTL_PORT')
    Check 'local_port read from the main kmp.toml (top level only)' ($plan.local_port -eq 47395) "$($plan.local_port)"
    Check 'second toml: ctl off, no mute, same local_port' ($plan.toml -match 'ctl_port = 0' -and $plan.toml -match 'mute_audio = false' -and $plan.toml -match 'local_port = 47395')
    Check 'second toml: the mods and settings of the first copy' ($plan.toml -match '(?s)local_port = 47395.*\[rules\].*local_port = 1')
    Check 'saves in profiles\second' ($plan.saves -like '*\kingdom-multiplayer\profiles\second')
    Check 'dry run wrote nothing' (-not (Test-Path -LiteralPath $second) -and (Get-Content -Raw -LiteralPath (Join-Path $w.home 'kmp.toml')) -eq $tomlBefore)

    # 2. Default port without a kmp.toml.
    $w2 = New-World 'noconfig'
    $p2 = (Invoke-Second $w2 @('-DryRun')).out | ConvertFrom-Json
    Check 'default local_port 47390' ($p2.local_port -eq 47390)

    # 3. Refusals.
    $w3 = New-World 'nodll' -NoDll
    $r3 = Invoke-Second $w3 @('-DryRun')
    Check 'refuses without our version.dll' ($r3.code -ne 0 -and $r3.out -match 'not installed') $r3.out
    $w4 = New-World 'foreign' -ForeignDll
    $r4 = Invoke-Second $w4 @('-DryRun')
    Check 'refuses a foreign version.dll' ($r4.code -ne 0 -and $r4.out -match 'not installed')
    $w9 = New-World 'old' -OldDll
    $r9 = Invoke-Second $w9 @('-DryRun')
    Check 'refuses a 0.1.0 dll (no second-copy mode: it would use the real saves)' ($r9.code -ne 0 -and $r9.out -match 'too old') $r9.out
    $w5 = New-World 'off'
    Write-Bytes (Join-Path $w5.home 'kmp.toml') "local_port = 0`r`n"
    $r5 = Invoke-Second $w5 @('-DryRun')
    Check 'refuses local_port = 0' ($r5.code -ne 0 -and $r5.out -match 'second copies are off')
    $r6 = Invoke-Second $w @('-DryRun', '-SecondHome', $w.home)
    Check 'refuses the main home as its home' ($r6.code -ne 0 -and $r6.out -match 'its own home')
    $r7 = Invoke-Second $w @('-DryRun', '-SecondHome', (Join-Path $w.root 'AppData\LocalLow\noio\x'))
    Check 'refuses a home in the real save tree' ($r7.code -ne 0 -and $r7.out -match 'real save tree')

    # 4. Real start (fake game = whoami.exe), toml written, window values put back.
    New-Item -Path $regKey -Force | Out-Null
    New-ItemProperty -Path $regKey -Name 'Screenmanager Fullscreen mode_h3630240806' -Value 1 -PropertyType DWord | Out-Null
    New-ItemProperty -Path $regKey -Name 'Screenmanager Resolution Width_h182942802' -Value 2560 -PropertyType DWord | Out-Null
    New-ItemProperty -Path $regKey -Name 'OtherPref_h1' -Value 5 -PropertyType DWord | Out-Null
    $r8 = Invoke-Second $w @('-ExeName', 'kmp-test-standin.exe')
    Check 'start exits 0' ($r8.code -eq 0) $r8.out
    Check 'reports the copy exited' ($r8.out -match 'Second copy exited')
    Check 'second kmp.toml written' ((Get-Content -Raw -LiteralPath (Join-Path $second 'kmp.toml')) -match 'local_port = 47395')
    Check 'main kmp.toml untouched' ((Get-Content -Raw -LiteralPath (Join-Path $w.home 'kmp.toml')) -eq $tomlBefore)

    # 5. Window values: snapshot/restore round trip on the scratch key.
    . {
        param()
        $DefaultLocalPort = 47390
        # Load only the functions of second-copy.ps1.
        $src = Get-Content -Raw -LiteralPath $script
        $fn = [regex]::Matches($src, '(?ms)^function (Save-WindowPrefs|Restore-WindowPrefs).*?^}')
        foreach ($m in $fn) { Invoke-Expression $m.Value }
        $saved = Save-WindowPrefs $regKey
        Check 'snapshot takes only Screenmanager values' ($saved.Count -eq 2 -and -not $saved.ContainsKey('OtherPref_h1'))
        Set-ItemProperty -Path $regKey -Name 'Screenmanager Fullscreen mode_h3630240806' -Value 3
        Set-ItemProperty -Path $regKey -Name 'Screenmanager Resolution Width_h182942802' -Value 1280
        New-ItemProperty -Path $regKey -Name 'Screenmanager Resolution Height_h2627697771' -Value 720 -PropertyType DWord | Out-Null
        Set-ItemProperty -Path $regKey -Name 'OtherPref_h1' -Value 6
        $n = Restore-WindowPrefs $regKey $saved
        $k = Get-ItemProperty -Path $regKey
        Check 'window values restored' ($k.'Screenmanager Fullscreen mode_h3630240806' -eq 1 -and $k.'Screenmanager Resolution Width_h182942802' -eq 2560)
        Check 'window value added by the copy removed' ($null -eq $k.'Screenmanager Resolution Height_h2627697771')
        Check 'other prefs left alone' ($k.'OtherPref_h1' -eq 6)
        Check 'restore count' ($n -eq 3) "$n"
    }
} finally {
    Remove-Item -LiteralPath $base -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $regKey) { Remove-Item -LiteralPath $regKey -Recurse -Force }
}
Write-Host ("{0} passed, {1} failed" -f $passed, $failures.Count)
if ($failures.Count -gt 0) { exit 1 }
exit 0
