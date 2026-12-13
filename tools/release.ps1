<#
.SYNOPSIS
  Builds the player release zip: dist\kingdom-multiplayer-<version>.zip. Publishes nothing.
  -Test <n> builds a test version instead: <version>-test<n> in the zip name, the installer, the log
  and the version peers compare, with the test page (TEST-VERSION.md) in the zip.
.DESCRIPTION
  1. cargo build --release --package kmp-loader (through tools\build.ps1), in its own
     target\release-zip, with this PC's folders kept out of the dll
  2. python tools\check_game_code_overlap.py --self-test (no game code in tracked files)
  3. python tools\check_contract.py (contract vs dump)
  4. cargo test --workspace (through tools\build.ps1), unless -SkipCargoTests
  5. tools\test-install.ps1 (installer/uninstaller against a fake game folder) and
     tools\test-second-copy.ps1 (second-copy launcher, fake game folder, stand-in exe)
  6. tools\render_packs.py: the content packs with every sprite drawn new from packs\*\src, twice
     and compared, then validate_packs --strict
  7. stages dist\release\kingdom-multiplayer-<version>\ and zips it:
     version.dll, Install.bat, Uninstall.bat, Start second copy.bat, tools\install.ps1,
     tools\uninstall.ps1, tools\second-copy.ps1, tools\common.ps1, tools\kmp.default.toml,
     packs\<id>\, README.md, LICENSE, VERSION, SHA256SUMS.txt; a test version also
     TEST-VERSION.md, Give test steed.bat, tools\give-steed.ps1
  8. tools\check_release.py: what is in the zip (right files, no game art, no debug port, no private
     text, matching versions). A zip that fails is deleted
  The dll's symbols go to dist\<name>.pdb, for reading crash reports; never hand that file out.
  Any failing step stops the release. Version comes from crates\kmp-loader\Cargo.toml.
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1 -Test 1
#>
param([switch]$SkipCargoTests, [ValidateRange(1, 999)][int]$Test = 0)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$build = Join-Path $PSScriptRoot 'build.ps1'

function Step([string]$m) { Write-Host "==> $m" -ForegroundColor Cyan }
function Invoke-Checked([string]$what, [scriptblock]$sb) {
    & $sb
    if ($LASTEXITCODE -ne 0) { throw "release stopped: $what failed (exit $LASTEXITCODE)" }
}

$version = $null
foreach ($line in Get-Content -LiteralPath (Join-Path $root 'crates\kmp-loader\Cargo.toml')) {
    if ($line -match '^\s*version\s*=\s*"(.+)"') { $version = $Matches[1]; break }
}
if (-not $version) { throw 'no version in crates\kmp-loader\Cargo.toml' }
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "version '$version' in crates\kmp-loader\Cargo.toml is not x.y.z" }
if ($Test -gt 0) { $version = "$version-test$Test" }
$name = "kingdom-multiplayer-$version"
Step "release $name"
# A release that stops must not leave an older zip of the same name behind that looks like its result.
foreach ($ext in 'zip', 'pdb') {
    $f = Join-Path $root "dist\$name.$ext"
    if (Test-Path -LiteralPath $f) { Remove-Item -LiteralPath $f -Force }
}

$python = $null
foreach ($c in @('python', 'py', 'python3')) { $cmd = Get-Command $c -ErrorAction SilentlyContinue; if ($cmd) { $python = $cmd.Source; break } }
if (-not $python) { throw 'python not found (needed for the overlap and contract checks)' }

Step 'build kmp-loader (release)'
# The linker writes the full path of the .pdb into a dll, and panics carry source paths: both would
# name this PC's user folder. Only this build gets these flags, so it has a target folder of its own.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$buildEnv = @{
    KMP_RELEASE_VERSION = $(if ($Test -gt 0) { $version } else { $null })
    CARGO_TARGET_DIR = (Join-Path $root 'target\release-zip')
    CARGO_ENCODED_RUSTFLAGS = (@("--remap-path-prefix=$root=crownkit", "--remap-path-prefix=$cargoHome=cargo", '-Clink-arg=/PDBALTPATH:version.pdb') -join [string][char]0x1F)
}
$envBefore = @{}
foreach ($k in $buildEnv.Keys) { $envBefore[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $buildEnv[$k]) }
try {
    Invoke-Checked 'cargo build' { powershell -NoProfile -ExecutionPolicy Bypass -File $build build --release --package kmp-loader }
} finally {
    foreach ($k in $envBefore.Keys) { [Environment]::SetEnvironmentVariable($k, $envBefore[$k]) }
}
$dll = Join-Path $root 'target\release-zip\release\version.dll'
if (-not (Test-Path -LiteralPath $dll)) { throw "build produced no $dll" }

Step 'game-code overlap check'
Invoke-Checked 'overlap check' { & $python -I (Join-Path $root 'tools\check_game_code_overlap.py') --self-test }

Step 'release tools self-tests'
Invoke-Checked 'render_packs self-test' { & $python -I (Join-Path $root 'tools\render_packs.py') --self-test }
Invoke-Checked 'check_release self-test' { & $python -I (Join-Path $root 'tools\check_release.py') --self-test }

Step 'contract check'
Invoke-Checked 'contract check' { & $python -I (Join-Path $root 'tools\check_contract.py') }

if (-not $SkipCargoTests) {
    Step 'unit tests (cargo test --workspace)'
    Invoke-Checked 'cargo test' { powershell -NoProfile -ExecutionPolicy Bypass -File $build test --workspace }
}

Step 'installer test (fake game folder)'
Invoke-Checked 'installer test' { powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'test-install.ps1') }
Step 'second-copy launcher test (fake game folder)'
Invoke-Checked 'second-copy test' { powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'test-second-copy.ps1') }

Step 'stage'
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist "release\$name"
$zip = Join-Path $dist "$name.zip"
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $stage 'tools') | Out-Null
Copy-Item -LiteralPath $dll -Destination (Join-Path $stage 'version.dll')
foreach ($f in 'Install.bat', 'Uninstall.bat', 'Start second copy.bat', 'README.md', 'LICENSE') {
    Copy-Item -LiteralPath (Join-Path $root $f) -Destination (Join-Path $stage $f)
}
foreach ($f in 'install.ps1', 'uninstall.ps1', 'second-copy.ps1', 'common.ps1', 'kmp.default.toml') {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $f) -Destination (Join-Path $stage "tools\$f")
}
if ($Test -gt 0) {
    Copy-Item -LiteralPath (Join-Path $root 'docs\TEST-VERSION.md') -Destination (Join-Path $stage 'TEST-VERSION.md')
    Copy-Item -LiteralPath (Join-Path $root 'Give test steed.bat') -Destination (Join-Path $stage 'Give test steed.bat')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'give-steed.ps1') -Destination (Join-Path $stage 'tools\give-steed.ps1')
}
Step 'content packs (sprites drawn from packs\*\src)'
Invoke-Checked 'render_packs' { & $python -I (Join-Path $root 'tools\render_packs.py') (Join-Path $stage 'packs') }
[System.IO.File]::WriteAllText((Join-Path $stage 'VERSION'), "$version`r`n", (New-Object System.Text.UTF8Encoding($false)))
$sums = foreach ($f in Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName) {
    '{0}  {1}' -f (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $f.FullName.Substring($stage.Length + 1).Replace('\', '/')
}
[System.IO.File]::WriteAllText((Join-Path $stage 'SHA256SUMS.txt'), (($sums -join "`r`n") + "`r`n"), (New-Object System.Text.UTF8Encoding($false)))

Step 'zip'
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
# Compress-Archive on Windows PowerShell 5.1 writes backslash entry names; write '/' (zip spec).
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$parent = Split-Path -Parent $stage
$archive = [System.IO.Compression.ZipFile]::Open($zip, 'Create')
try {
    foreach ($f in Get-ChildItem -LiteralPath $stage -Recurse -File) {
        $entry = $f.FullName.Substring($parent.Length + 1).Replace('\', '/')
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $f.FullName, $entry)
    }
} finally { $archive.Dispose() }
Step 'what is in the zip'
& $python -I (Join-Path $root 'tools\check_release.py') $zip
if ($LASTEXITCODE -ne 0) {
    Remove-Item -LiteralPath $zip -Force
    throw 'release stopped: the zip failed its check and was deleted'
}
Copy-Item -LiteralPath ([System.IO.Path]::ChangeExtension($dll, '.pdb')) -Destination (Join-Path $dist "$name.pdb") -Force
$count = (Get-ChildItem -LiteralPath $stage -Recurse -File).Count
Write-Host ("Built {0} ({1} files, {2:N0} KB), version.dll sha256 {3}. Not published." -f $zip, $count, ((Get-Item -LiteralPath $zip).Length / 1KB), (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLowerInvariant()) -ForegroundColor Green
