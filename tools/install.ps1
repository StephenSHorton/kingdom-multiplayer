<#
.SYNOPSIS
  Installs kingdom-multiplayer (version.dll) into the Kingdom Two Crowns game folder.
.DESCRIPTION
  - finds the game through Steam's libraryfolders.vdf (or -GameDir)
  - refuses while KingdomTwoCrowns.exe is running
  - an existing version.dll that is not ours (another mod) is refused with a clear message;
    -Force backs it up to version.dll.kmp-backup-<timestamp> and installs over it
    (uninstall.ps1 puts it back). An older kingdom-multiplayer version.dll is replaced.
  - content packs of the release (packs\<id>) go to %LOCALAPPDATA%\kingdom-multiplayer\packs\<id>.
    A pack of that name that is yours, or that you changed, is left alone with a message
  - kmp.toml in %LOCALAPPDATA%\kingdom-multiplayer: written if none exists; one we wrote and you
    never changed is brought up to date; one you changed keeps every line, and only settings it
    does not have yet are added, at their defaults, after a copy is kept next to it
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
    # Folder of content packs to install. Default: packs\ of a release folder; none from the repo
    # (its packs have no rendered sprites).
    [string]$PacksDir = '',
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

if (-not $PacksDir -and (Test-Path -LiteralPath $verFile)) {
    $PacksDir = Join-Path $root 'packs'
    if (-not (Test-Path -LiteralPath $PacksDir)) { throw "Missing $PacksDir. Unzip the whole release again." }
}

# ---------------------------------------------------------------- previous install
$manifestPath = Join-Path $game $script:KmpManifestName
$prev = $null
if (Test-Path -LiteralPath $manifestPath) {
    $prev = Get-Content -Raw -Encoding UTF8 -LiteralPath $manifestPath | ConvertFrom-Json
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
$prevFiles = @()
if ($prev) {
    $prevFiles = @($prev.files)
    # keep home files we created before (kmp.toml) on the record; packs are decided below
    $files += @($prevFiles | Where-Object { $_.root -eq 'home' -and $_.rel -notlike 'packs/*' })
}

# ---------------------------------------------------------------- packs: what to do with each
$packRoot = Join-Path $kmpHome 'packs'
$packPlan = @()
$newIds = @()
if ($PacksDir) { $newIds = @(Get-ChildItem -LiteralPath $PacksDir -Directory | Sort-Object Name | ForEach-Object { $_.Name }) }
foreach ($id in @($newIds + (Get-RecordedPackIds $prevFiles) | Select-Object -Unique)) {
    $dst = Join-Path $packRoot $id
    $new = $null
    if ($newIds -contains $id) {
        $new = Get-FolderFiles (Join-Path $PacksDir $id)
        if ($null -eq $new -or -not $new.Contains('mod.toml')) { throw "$(Join-Path $PacksDir $id) is not a content pack (no mod.toml)." }
    }
    $rec = Get-RecordedPack $prevFiles $id
    $there = Test-Path -LiteralPath $dst
    $cur = Get-FolderFiles $dst
    $unchanged = ($rec.Count -gt 0) -and (Test-SameFiles $cur $rec)
    $do = if (-not $there) { if ($new) { 'install' } else { 'forget' } }
        elseif ($unchanged) { if ($new) { 'replace' } else { 'remove' } }
        else { 'keep' }
    $packPlan += @{ id = $id; dst = $dst; src = $(if ($new) { Join-Path $PacksDir $id }); new = $new; rec = $rec; do = $do; same = ($new -and (Test-SameFiles $cur $new)) }
}

# ---------------------------------------------------------------- kmp.toml: what to do with it
$toml = Join-Path $kmpHome 'kmp.toml'
$tomlDo = 'write'
$tomlMerge = $null
$merged = $null
$backupToml = $false
if (Test-Path -LiteralPath $toml) {
    $curToml = Get-Sha256 $toml
    $entry = @($files | Where-Object { $_.rel -eq 'kmp.toml' }) | Select-Object -First 1
    if ($entry -and $entry.sha256 -eq $curToml) {
        $tomlDo = 'write'   # ours, never edited: the new default file replaces it
    } else {
        $tomlDo = 'keep'
        $oldText = Read-Bytes1 $toml
        $backupToml = $true
        if ($prev -and $prev.toml_merge) { $tomlMerge = $prev.toml_merge }
        if ($tomlMerge -and $prev.toml_merge.merged_sha256 -eq $curToml) {
            $b = Join-Path $kmpHome $prev.toml_merge.backup
            # not edited since our last additions: add to the player's own file again
            if (Test-Path -LiteralPath $b) { $oldText = Read-Bytes1 $b; $backupToml = $false }
        }
        if ($oldText.Contains([string][char]0)) {
            Write-Warn2 "kmp.toml is not a plain text file the mod can read (saved as `"Unicode`"?). Left as it is; save it as UTF-8."
        } else {
            $merged = Merge-KmpToml $oldText (Read-Bytes1 $defaultToml) "Added by the Crownkit $version installer: settings this file did not have yet, at their defaults."
            if ($merged.added.Count -gt 0) { $tomlDo = 'merge' }
        }
    }
}

if ($DryRun) {
    if ($newBackup) { Write-Plan "back up $target -> $newBackup" }
    Write-Plan "copy $DllPath -> $target"
    switch ($tomlDo) {
        'write' { Write-Plan "write default $toml" }
        'keep' { Write-Plan "keep existing $toml" }
        'merge' { Write-Plan "keep every line of $toml and add what it lacks: $($merged.added -join ', ')" }
    }
    foreach ($p in $packPlan) { Write-Plan "pack $($p.id): $($p.do) ($($p.dst))" }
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
if (-not (Test-Path -LiteralPath $kmpHome)) { New-Item -ItemType Directory -Force -Path $kmpHome | Out-Null; $homeCreated = $true }
if ($tomlDo -eq 'write') {
    Copy-Item -LiteralPath $defaultToml -Destination $toml
    $files = @($files | Where-Object { -not ($_.root -eq 'home' -and $_.rel -eq 'kmp.toml') })
    $files += [pscustomobject]@{ root = 'home'; rel = 'kmp.toml'; sha256 = (Get-Sha256 $toml) }
    Write-Ok "wrote default config $toml"
} elseif ($tomlDo -eq 'merge') {
    if ($backupToml) {
        $name = 'kmp.toml.backup-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
        Copy-Item -LiteralPath $toml -Destination (Join-Path $kmpHome $name)
        $tomlMerge = [pscustomobject]@{ backup = $name; merged_sha256 = '' }
    }
    Write-Bytes1 $toml $merged.text
    $tomlMerge = [pscustomobject]@{ backup = $tomlMerge.backup; merged_sha256 = (Get-Sha256 $toml) }
    Write-Ok "kept your config $toml and added new settings, all at their defaults: $($merged.added -join ', ')"
    Write-Ok "your file as it was: $(Join-Path $kmpHome $tomlMerge.backup)"
} else {
    Write-Ok "kept existing config $toml"
}

foreach ($p in $packPlan) {
    if ($p.do -eq 'keep') {
        if ($p.same -and $p.rec.Count -eq 0) { Write-Ok "pack $($p.id): the same pack is already in $($p.dst); left as it is" }
        elseif ($p.new) { Write-Warn2 "pack $($p.id): $($p.dst) is your own or was changed, so it stays. To get this version's pack, move that folder away and run the installer again." }
        else { Write-Ok "pack $($p.id): not in this version; you changed it, so it stays in $($p.dst)" }
        continue
    }
    if ($p.do -eq 'replace' -or $p.do -eq 'remove') {
        foreach ($rel in $p.rec.Keys) { Remove-Item -LiteralPath (Join-Path $p.dst $rel) -Force }
        Remove-EmptyFolders $p.dst
    }
    if ($p.do -eq 'remove') { Write-Ok "pack $($p.id): not in this version; removed"; continue }
    if ($p.do -eq 'forget') { continue }
    foreach ($rel in $p.new.Keys) {
        $to = Join-Path $p.dst $rel
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $to) | Out-Null
        Copy-Item -LiteralPath (Join-Path $p.src $rel) -Destination $to -Force
    }
    $got = Get-FolderFiles $p.dst
    if (-not (Test-SameFiles $got $p.new)) { throw "pack $($p.id): $($p.dst) does not match the release after copying." }
    foreach ($rel in $got.Keys) { $files += [pscustomobject]@{ root = 'home'; rel = "packs/$($p.id)/$rel"; sha256 = $got[$rel] } }
    Write-Ok "pack $($p.id): $($got.Count) files in $($p.dst)"
}
if (Test-Path -LiteralPath $packRoot) { if (-not (Get-ChildItem -LiteralPath $packRoot -Force)) { Remove-Item -LiteralPath $packRoot -Force } }

$manifest = [ordered]@{
    installed_at = (Get-Date).ToString('s')
    version = $version
    game_dir = $game
    home_dir = $kmpHome
    home_created = $homeCreated
    replaced_ours_sha256 = $replacedOurs
    files = @($files)
    backups = @($backups)
    toml_merge = $tomlMerge
}
Write-Utf8NoBom $manifestPath ($manifest | ConvertTo-Json -Depth 5)
Write-Ok "install record: $manifestPath ($(@($files).Count) files, $(@($backups).Count) backups)"
Write-Host ''
if ($version -match '-test\d+$') { Write-Host "This is a TEST VERSION ($version), not the public release. Read TEST-VERSION.md; everyone you play with needs this same zip." -ForegroundColor Yellow }
Write-Host "Settings: $toml"
Write-Host "kingdom-multiplayer $version installed. Start the game through Steam as usual. Log: $kmpHome\logs\kmp.log" -ForegroundColor Green
