<#
.SYNOPSIS
  Installs kingdom-multiplayer (version.dll) into the Kingdom Two Crowns game folder.
.DESCRIPTION
  - finds the game through Steam's libraryfolders.vdf (or -GameDir)
  - refuses while KingdomTwoCrowns.exe is running
  - an existing version.dll that is not ours (another mod) is refused with a clear message;
    -Force backs it up to version.dll.kmp-backup-<timestamp> and installs over it
    (uninstall.ps1 puts it back). An older kingdom-multiplayer version.dll is replaced.
  - writes a default kmp.toml into %LOCALAPPDATA%\kingdom-multiplayer only if none exists
  - records every written file (with sha256) and every backup in
    <game>\kingdom-multiplayer.install.json; uninstall.ps1 undoes exactly that
  Never touches the game's own files or your saves.
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\install.ps1
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\install.ps1 -DryRun
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\install.ps1 -GameDir "D:\Games\Kingdom Two Crowns"
#>
param(
    [string]$GameDir = '',
    [string]$SteamDir = '',
    # Mod home (config + logs). Default %LOCALAPPDATA%\kingdom-multiplayer.
    [string]$HomeDir = '',
    # version.dll to install. Default: next to the release folder, else target\release in the repo.
    [string]$DllPath = '',
    [switch]$Force,
    # Print what would happen, write nothing.
    [switch]$DryRun,
    # Process name checked for "game is running" (tests pass another name).
    [string]$ProcessName = 'KingdomTwoCrowns'
)
. "$PSScriptRoot\common.ps1"

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$game = Get-GameDir $GameDir $SteamDir
$kmpHome = Get-KmpHome $HomeDir
Write-Step "Game folder: $game"
Write-Step "Mod home:    $kmpHome"
if (Test-GameRunning $ProcessName) { throw "$ProcessName.exe is running. Close the game first, then run the installer again." }

# ---------------------------------------------------------------- source files
if (-not $DllPath) {
    foreach ($c in @((Join-Path $root 'version.dll'), (Join-Path $root 'target\release\version.dll'))) {
        if (Test-Path -LiteralPath $c) { $DllPath = $c; break }
    }
}
if (-not $DllPath -or -not (Test-Path -LiteralPath $DllPath)) { throw "version.dll to install not found (looked next to the release folder and in target\release). Pass -DllPath." }
$DllPath = (Resolve-Path -LiteralPath $DllPath).Path
if (-not (Test-OurDll $DllPath)) { throw "$DllPath is not a kingdom-multiplayer build (marker missing)." }
$defaultToml = Join-Path $PSScriptRoot 'kmp.default.toml'
if (-not (Test-Path -LiteralPath $defaultToml)) { throw "Missing $defaultToml" }

$version = 'dev'
$verFile = Join-Path $root 'VERSION'
$cargo = Join-Path $root 'crates\kmp-loader\Cargo.toml'
if (Test-Path -LiteralPath $verFile) { $version = (Get-Content -Raw -LiteralPath $verFile).Trim() }
elseif (Test-Path -LiteralPath $cargo) {
    foreach ($line in Get-Content -LiteralPath $cargo) { if ($line -match '^\s*version\s*=\s*"(.+)"') { $version = $Matches[1]; break } }
}

# ---------------------------------------------------------------- previous install
$manifestPath = Join-Path $game $script:KmpManifestName
$prev = $null
if (Test-Path -LiteralPath $manifestPath) {
    $prev = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    Write-Step "Updating an install from $($prev.installed_at) (version $($prev.version))"
}

$target = Join-Path $game 'version.dll'
$backups = @()
if ($prev -and $prev.backups) { $backups = @($prev.backups) }
$replacedOurs = $null
$newBackup = $null
if (Test-Path -LiteralPath $target) {
    $curSha = Get-Sha256 $target
    $prevEntry = $null
    if ($prev) { $prevEntry = @($prev.files | Where-Object { $_.root -eq 'game' -and $_.rel -eq 'version.dll' }) | Select-Object -First 1 }
    if ($prevEntry -and $prevEntry.sha256 -eq $curSha) {
        Write-Ok "version.dll is our previous install; replacing it"
    } elseif (Test-OurDll $target) {
        $replacedOurs = $curSha
        Write-Ok "version.dll is an older kingdom-multiplayer build (sha256 $curSha); replacing it"
    } elseif (-not $Force) {
        throw ("version.dll in the game folder belongs to another mod or tool (sha256 $curSha). " +
               "Kingdom Two Crowns mods that use version.dll cannot run side by side with this one. " +
               "Remove that mod first, or run with -Force to back it up (uninstall.ps1 restores it).")
    } else {
        $newBackup = 'version.dll.kmp-backup-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
        Write-Warn2 "version.dll belongs to another mod; -Force: backing it up to $newBackup"
    }
}

$files = @()
if ($prev) {
    # keep home files we created before (kmp.toml) on the record
    $files += @($prev.files | Where-Object { $_.root -eq 'home' })
}

if ($DryRun) {
    if ($newBackup) { Write-Plan "back up $target -> $newBackup" }
    Write-Plan "copy $DllPath -> $target"
    $toml = Join-Path $kmpHome 'kmp.toml'
    if (-not (Test-Path -LiteralPath $toml)) { Write-Plan "write default $toml" } else { Write-Plan "keep existing $toml" }
    Write-Plan "write install record $manifestPath"
    Write-Host 'Dry run: nothing was written.' -ForegroundColor Green
    exit 0
}

# ---------------------------------------------------------------- write
if ($newBackup) {
    Copy-Item -LiteralPath $target -Destination (Join-Path $game $newBackup)
    $backups += [pscustomobject]@{ original = 'version.dll'; backup = $newBackup; sha256 = (Get-Sha256 (Join-Path $game $newBackup)) }
    Write-Ok "backed up the other version.dll to $newBackup"
}
Copy-Item -LiteralPath $DllPath -Destination $target -Force
$files += [pscustomobject]@{ root = 'game'; rel = 'version.dll'; sha256 = (Get-Sha256 $target) }
Write-Ok "installed version.dll ($version)"

$homeCreated = $false
if ($prev -and $prev.home_created) { $homeCreated = $true }
$toml = Join-Path $kmpHome 'kmp.toml'
if (-not (Test-Path -LiteralPath $toml)) {
    if (-not (Test-Path -LiteralPath $kmpHome)) { New-Item -ItemType Directory -Force -Path $kmpHome | Out-Null; $homeCreated = $true }
    Copy-Item -LiteralPath $defaultToml -Destination $toml
    $files = @($files | Where-Object { -not ($_.root -eq 'home' -and $_.rel -eq 'kmp.toml') })
    $files += [pscustomobject]@{ root = 'home'; rel = 'kmp.toml'; sha256 = (Get-Sha256 $toml) }
    Write-Ok "wrote default config $toml"
} else {
    Write-Ok "kept existing config $toml"
}

$manifest = [ordered]@{
    installed_at = (Get-Date).ToString('s')
    version = $version
    game_dir = $game
    home_dir = $kmpHome
    home_created = $homeCreated
    replaced_ours_sha256 = $replacedOurs
    files = @($files)
    backups = @($backups)
}
Write-Utf8NoBom $manifestPath ($manifest | ConvertTo-Json -Depth 5)
Write-Ok "install record: $manifestPath ($(@($files).Count) files, $(@($backups).Count) backups)"
Write-Host ''
Write-Host "kingdom-multiplayer $version installed. Start the game through Steam as usual. Log: $kmpHome\logs\kmp.log" -ForegroundColor Green
