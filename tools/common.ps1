# Shared helpers for the kingdom-multiplayer install scripts (Windows PowerShell 5.1 compatible,
# ASCII only). Dot-source it:  . "$PSScriptRoot\common.ps1"

$ErrorActionPreference = 'Stop'

$script:KmpAppId = '701160'
$script:KmpExe = 'KingdomTwoCrowns.exe'
$script:KmpInstallDir = 'Kingdom Two Crowns'
$script:KmpManifestName = 'kingdom-multiplayer.install.json'
# Bytes every kmp-loader build contains (log/home folder name); marks a version.dll as ours.
$script:KmpMarker = 'kingdom-multiplayer'

function Write-Step([string]$msg) { Write-Host "==> $msg" -ForegroundColor Cyan }
function Write-Ok([string]$msg) { Write-Host "    OK   $msg" -ForegroundColor Green }
function Write-Warn2([string]$msg) { Write-Host "    WARN $msg" -ForegroundColor Yellow }
function Write-Plan([string]$msg) { Write-Host "    PLAN $msg" -ForegroundColor Magenta }

# Steam install dir from the registry (or -SteamDir), falling back to the default location.
function Get-SteamDir([string]$Override = '') {
    if ($Override) { return $Override }
    foreach ($key in @('HKCU:\Software\Valve\Steam', 'HKLM:\SOFTWARE\WOW6432Node\Valve\Steam', 'HKLM:\SOFTWARE\Valve\Steam')) {
        try {
            $p = Get-ItemProperty -Path $key -ErrorAction Stop
            foreach ($name in @('SteamPath', 'InstallPath')) {
                if ($p.$name -and (Test-Path -LiteralPath $p.$name)) { return ($p.$name -replace '/', '\') }
            }
        } catch {}
    }
    $default = 'C:\Program Files (x86)\Steam'
    if (Test-Path -LiteralPath $default) { return $default }
    return $null
}

# Every Steam library folder listed in steamapps\libraryfolders.vdf (plus the Steam dir itself).
function Get-SteamLibraries([string]$SteamDir = '') {
    $steam = Get-SteamDir $SteamDir
    $libs = @()
    if (-not $steam) { return $libs }
    $libs += $steam
    $vdf = Join-Path $steam 'steamapps\libraryfolders.vdf'
    if (Test-Path -LiteralPath $vdf) {
        foreach ($line in Get-Content -LiteralPath $vdf) {
            if ($line -match '^\s*"path"\s*"(.+)"\s*$') {
                $p = $Matches[1] -replace '\\\\', '\'
                if ((Test-Path -LiteralPath $p) -and ($libs -notcontains $p)) { $libs += $p }
            }
        }
    }
    return $libs
}

# The game folder (contains KingdomTwoCrowns.exe). -GameDir wins when given.
function Get-GameDir([string]$Override = '', [string]$SteamDir = '') {
    if ($Override) {
        if (-not (Test-Path -LiteralPath (Join-Path $Override $script:KmpExe))) { throw "No $script:KmpExe in $Override" }
        return (Resolve-Path -LiteralPath $Override).Path
    }
    foreach ($lib in Get-SteamLibraries $SteamDir) {
        $manifest = Join-Path $lib "steamapps\appmanifest_$script:KmpAppId.acf"
        if (-not (Test-Path -LiteralPath $manifest)) { continue }
        $installdir = $script:KmpInstallDir
        foreach ($line in Get-Content -LiteralPath $manifest) {
            if ($line -match '^\s*"installdir"\s*"(.+)"\s*$') { $installdir = $Matches[1] }
        }
        $dir = Join-Path $lib "steamapps\common\$installdir"
        if (Test-Path -LiteralPath (Join-Path $dir $script:KmpExe)) { return $dir }
    }
    throw "Could not find Kingdom Two Crowns through Steam. Pass -GameDir `"<folder with $script:KmpExe>`"."
}

# Mod home: %LOCALAPPDATA%\kingdom-multiplayer (the loader's default when KMP_HOME is unset).
function Get-KmpHome([string]$Override = '') {
    if ($Override) { return $Override }
    return (Join-Path $env:LOCALAPPDATA 'kingdom-multiplayer')
}

function Test-GameRunning([string]$ProcessName) {
    return [bool](Get-Process -Name $ProcessName -ErrorAction SilentlyContinue)
}

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# True when the file carries the kmp-loader marker bytes.
function Test-OurDll([string]$Path) {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $text = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)
    return $text.Contains($script:KmpMarker)
}

function Write-Utf8NoBom([string]$Path, [string]$Text) {
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Text, $enc)
}
