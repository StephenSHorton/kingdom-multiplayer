<#
.SYNOPSIS
  Removes kingdom-multiplayer using <game>\kingdom-multiplayer.install.json.
.DESCRIPTION
  Deletes only the files install.ps1 recorded, and only while they still match the recorded
  sha256 (a changed file is left alone with a warning unless -Force), then restores any
  version.dll it backed up. kmp.toml is removed only if you never edited it; one the installer only
  added settings to is put back as it was. A content pack you changed stays whole, and packs you
  added yourself are never touched.
  -RemoveUserData also deletes the whole mod home (%LOCALAPPDATA%\kingdom-multiplayer:
  config, logs). Game saves are never touched.
#>
param(
    [string]$GameDir = '',
    [string]$SteamDir = '',
    [switch]$Force,
    [switch]$RemoveUserData,
    [switch]$DryRun,
    [string]$ProcessName = 'KingdomTwoCrowns'
)
. "$PSScriptRoot\common.ps1"

$game = Get-GameDir $GameDir $SteamDir
Write-Step "Game folder: $game"
if (Test-GameRunning $ProcessName) { throw "$ProcessName.exe is running. Close the game first, then run the uninstaller again." }
$manifestPath = Join-Path $game $script:KmpManifestName
if (-not (Test-Path -LiteralPath $manifestPath)) {
    throw "No kingdom-multiplayer install record at $manifestPath. If version.dll was copied by hand, delete it from the game folder yourself."
}
# Written as UTF-8 (a home folder may have an accent in it); 5.1 reads ANSI unless told.
$m = Get-Content -Raw -Encoding UTF8 -LiteralPath $manifestPath | ConvertFrom-Json
$kmpHome = $m.home_dir

function Resolve-Entry($e) {
    if ($e.root -eq 'home') { return (Join-Path $kmpHome $e.rel) }
    return (Join-Path $game $e.rel)
}

$skipped = 0
$keptPacks = @()
foreach ($id in Get-RecordedPackIds $m.files) {
    $dir = Join-Path $kmpHome "packs\$id"
    if (-not (Test-Path -LiteralPath $dir) -or $Force) { continue }
    if (-not (Test-SameFiles (Get-FolderFiles $dir) (Get-RecordedPack $m.files $id))) {
        $keptPacks += "packs/$id/"
        Write-Ok "kept $dir (you changed it)"
    }
}
foreach ($e in @($m.files)) {
    if ($e.root -eq 'home' -and @($keptPacks | Where-Object { $e.rel.StartsWith($_) }).Count) { continue }
    $p = Resolve-Entry $e
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { Write-Ok "already gone: $p"; continue }
    $sha = Get-Sha256 $p
    if ($sha -ne $e.sha256 -and -not $Force) {
        if ($e.root -eq 'home') { Write-Ok "kept $p (you edited it)"; continue }
        Write-Warn2 "$p changed since install (sha256 $sha); left in place. Re-run with -Force to remove it anyway."
        $skipped++
        continue
    }
    if ($DryRun) { Write-Plan "delete $p" } else { Remove-Item -LiteralPath $p -Force; Write-Ok "removed $p" }
}

if (-not $DryRun) {
    foreach ($id in Get-RecordedPackIds $m.files) { Remove-EmptyFolders (Join-Path $kmpHome "packs\$id") }
    $packRoot = Join-Path $kmpHome 'packs'
    if (@(Get-RecordedPackIds $m.files).Count -and (Test-Path -LiteralPath $packRoot) -and -not (Get-ChildItem -LiteralPath $packRoot -Force)) { Remove-Item -LiteralPath $packRoot -Force }
}

# kmp.toml the installer added settings to: the player's own file again, if nobody edited it since.
if ($m.toml_merge) {
    $t = Join-Path $kmpHome 'kmp.toml'
    $b = Join-Path $kmpHome $m.toml_merge.backup
    if ((Test-Path -LiteralPath $b) -and (Test-Path -LiteralPath $t) -and (Get-Sha256 $t) -eq $m.toml_merge.merged_sha256) {
        if ($DryRun) { Write-Plan "put back $t from $b" } else { Move-Item -LiteralPath $b -Destination $t -Force; Write-Ok "put back your $t as it was before the install" }
    } elseif (Test-Path -LiteralPath $b) { Write-Ok "kept $t (you edited it) and your earlier copy $b" }
}

foreach ($b in @($m.backups)) {
    if (-not $b) { continue }
    $src = Join-Path $game $b.backup
    $dst = Join-Path $game $b.original
    if (-not (Test-Path -LiteralPath $src)) { Write-Warn2 "backup $src is missing; cannot restore $($b.original)"; continue }
    if ((Test-Path -LiteralPath $dst) -and -not $DryRun) {
        Write-Warn2 "$dst is still present; backup $($b.backup) not restored"
        $skipped++
        continue
    }
    if ($DryRun) { Write-Plan "restore $($b.backup) -> $($b.original)" }
    else { Move-Item -LiteralPath $src -Destination $dst; Write-Ok "restored $($b.original) from $($b.backup)" }
}

if ($DryRun) {
    if ($RemoveUserData) { Write-Plan "delete $kmpHome" }
    Write-Plan "delete $manifestPath"
    Write-Host 'Dry run: nothing was changed.' -ForegroundColor Green
    exit 0
}

if ($RemoveUserData -and $kmpHome -and (Test-Path -LiteralPath $kmpHome)) {
    Remove-Item -Recurse -Force -LiteralPath $kmpHome
    Write-Ok "removed $kmpHome"
} elseif ($m.home_created -and $kmpHome -and (Test-Path -LiteralPath $kmpHome) -and -not (Get-ChildItem -Force -LiteralPath $kmpHome)) {
    Remove-Item -Force -LiteralPath $kmpHome
    Write-Ok "removed empty $kmpHome"
}

if ($skipped -gt 0) {
    Write-Warn2 "install record kept at $manifestPath ($skipped item(s) left in place)"
    exit 1
}
Remove-Item -LiteralPath $manifestPath -Force
Write-Host 'kingdom-multiplayer uninstalled.' -ForegroundColor Green
