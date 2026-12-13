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
        foreach ($line in Get-Content -Encoding UTF8 -LiteralPath $vdf) {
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
        foreach ($line in Get-Content -Encoding UTF8 -LiteralPath $manifest) {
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

# Every plain file below $Dir: relative path with '/' -> sha256. $null when $Dir is not a plain
# folder or holds a link (then it is not something we may compare, replace or delete).
function Get-FolderFiles([string]$Dir) {
    $h = [ordered]@{}
    if (-not (Test-Path -LiteralPath $Dir -PathType Container)) { return $null }
    $base = (Get-Item -LiteralPath $Dir -Force)
    foreach ($i in @($base) + @(Get-ChildItem -LiteralPath $Dir -Recurse -Force | Sort-Object FullName)) {
        if ($i.Attributes -band [System.IO.FileAttributes]::ReparsePoint) { return $null }
        if (-not $i.PSIsContainer) { $h[$i.FullName.Substring($base.FullName.TrimEnd('\').Length + 1).Replace('\', '/')] = (Get-Sha256 $i.FullName) }
    }
    return $h
}

function Test-SameFiles($a, $b) {
    if ($null -eq $a -or $null -eq $b -or $a.Count -ne $b.Count) { return $false }
    foreach ($k in $a.Keys) { if (-not $b.Contains($k) -or $b[$k] -ne $a[$k]) { return $false } }
    return $true
}

# The files an install record lists for one content pack (home packs\<id>\): relative path -> sha256.
function Get-RecordedPack($Files, [string]$Id) {
    $h = [ordered]@{}
    $prefix = "packs/$Id/"
    foreach ($e in @($Files)) { if ($e -and $e.root -eq 'home' -and $e.rel.StartsWith($prefix)) { $h[$e.rel.Substring($prefix.Length)] = $e.sha256 } }
    return $h
}

function Get-RecordedPackIds($Files) {
    return @(@($Files) | Where-Object { $_ -and $_.root -eq 'home' -and $_.rel -match '^packs/([^/]+)/' } | ForEach-Object { ($_.rel -split '/')[1] } | Select-Object -Unique)
}

# Removes $Dir and its subfolders where they are empty; never a file.
function Remove-EmptyFolders([string]$Dir) {
    if (-not (Test-Path -LiteralPath $Dir -PathType Container)) { return }
    if ((Get-Item -LiteralPath $Dir -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint) { return }
    foreach ($d in @(Get-ChildItem -LiteralPath $Dir -Directory -Force)) { Remove-EmptyFolders $d.FullName }
    if (-not (Get-ChildItem -LiteralPath $Dir -Force)) { Remove-Item -LiteralPath $Dir -Force }
}

# kmp.toml as text with every byte kept (the file may be UTF-8 or an ANSI save).
function Read-Bytes1([string]$Path) { return [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($Path)) }
function Write-Bytes1([string]$Path, [string]$Text) { [System.IO.File]::WriteAllBytes($Path, [System.Text.Encoding]::GetEncoding(28591).GetBytes($Text)) }

# A kmp.toml as sections: name ('' = before the first [section]), raw lines, keys in order (full
# name as the loader sees it, 'mods.coinfall') with the comment lines above each, and the index of
# the last key line.
function Split-KmpToml([string]$Text) {
    $sections = New-Object System.Collections.ArrayList
    $cur = @{ name = ''; lines = New-Object System.Collections.ArrayList; keys = New-Object System.Collections.ArrayList; last = -1 }
    [void]$sections.Add($cur)
    $comments = @()
    foreach ($line in ($Text -split "`r?`n")) {
        if ($line -match '^\s*\[([^\]]+)\]\s*(#.*)?$') {
            $cur = @{ name = $Matches[1].Trim(); lines = New-Object System.Collections.ArrayList; keys = New-Object System.Collections.ArrayList; last = 0 }
            [void]$sections.Add($cur)
            [void]$cur.lines.Add($line)
            $comments = @()
            continue
        }
        [void]$cur.lines.Add($line)
        if ($line -match '^\s*#') { $comments += $line }
        elseif ($line -match '^\s*([A-Za-z0-9_.-]+)\s*=') {
            [void]$cur.keys.Add(@{ key = $Matches[1]; full = $(if ($cur.name) { "$($cur.name).$($Matches[1])" } else { $Matches[1] }); line = $line; text = @($comments) + $line })
            $cur.last = $cur.lines.Count - 1
            $comments = @()
        } else { $comments = @() }
    }
    return , $sections
}

# Adds to a player's kmp.toml every section and key of the default file it lacks, at the default
# value with the default file's comments. Every line the player has stays as it is, in its place.
function Merge-KmpToml([string]$Old, [string]$Default, [string]$Note) {
    $nl = if ($Old.Contains("`r`n") -or -not $Old.Contains("`n")) { "`r`n" } else { "`n" }
    # A byte order mark stays the first thing in the file, whatever is added before the first line.
    $bom = [string][char]0xEF + [char]0xBB + [char]0xBF
    $hadBom = $Old.StartsWith($bom, [System.StringComparison]::Ordinal)
    $mine = Split-KmpToml $(if ($hadBom) { $Old.Substring(3) } else { $Old })
    $keys = @($mine | ForEach-Object { $_.keys } | ForEach-Object { $_.full })
    $added = @()
    $append = @()
    foreach ($d in (Split-KmpToml $Default)) {
        $have = @($mine | Where-Object { $_.name -ceq $d.name })
        if ($have.Count -eq 0) {
            # A key the player set as `section.key = ...` further up must not be set again below it.
            $set = @($d.keys | Where-Object { $keys -ccontains $_.full } | ForEach-Object { $_.line })
            $append += @('') + @(((@($d.lines | Where-Object { $set -cnotcontains $_ }) -join "`n").TrimEnd()) -split "`n")
            $added += "[$($d.name)]"
            continue
        }
        $new = @()
        foreach ($k in $d.keys) {
            if ($keys -ccontains $k.full) { continue }
            $new += $k.text
            $added += $(if ($d.name) { "[$($d.name)] $($k.key)" } else { $k.key })
        }
        if ($new.Count) { $have[-1].lines.InsertRange($have[-1].last + 1, [object[]]$new) }
    }
    if ($added.Count -eq 0) { return @{ text = $Old; added = @() } }
    $text = (@($mine | ForEach-Object { $_.lines }) -join $nl)
    if ($append.Count) { $text = $text.TrimEnd("`r", "`n") + $nl + $nl + "# $Note" + $nl + ($append -join $nl).TrimStart("`r", "`n") + $nl }
    if ($hadBom) { $text = $bom + $text }
    return @{ text = $text; added = $added }
}

function Write-Utf8NoBom([string]$Path, [string]$Text) {
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Text, $enc)
}
