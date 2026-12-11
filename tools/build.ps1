# The ONLY way agents may run cargo in this repo. Serialises all cargo runs machine-wide
# (named mutex), runs at BelowNormal priority with 4 jobs. Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\build.ps1 build --release -p kmp-loader
param([Parameter(ValueFromRemainingArguments=$true)][string[]]$CargoArgs)
$ErrorActionPreference = 'Stop'
$m = New-Object System.Threading.Mutex($false, 'Global\kingdom-multiplayer-cargo')
Write-Host "[build] waiting for cargo lock..."
[void]$m.WaitOne()
try {
  $env:CARGO_BUILD_JOBS = '4'
  Push-Location (Split-Path $PSScriptRoot -Parent)
  $p = Start-Process -FilePath cargo -ArgumentList $CargoArgs -NoNewWindow -PassThru
  try { $p.PriorityClass = 'BelowNormal' } catch {}
  $p.WaitForExit()
  exit $p.ExitCode
} finally { Pop-Location; $m.ReleaseMutex() }
