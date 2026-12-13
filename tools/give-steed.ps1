<#
.SYNOPSIS
  Test versions only: puts your monarch on a steed of the new steed pack, through the mod's own
  debug command in the running game. There is no way to find these steeds in the game yet.
.DESCRIPTION
  Needs ctl_port in kmp.toml (0 = off, the default): set ctl_port = 47100 and restart the game. The
  port is on 127.0.0.1 only, so nobody else can reach it, but every program on this PC can while the
  game runs; set it back to 0 when you are done. In co-op only the host can give a steed.
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\give-steed.ps1 -Steed grey_warhorse
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\give-steed.ps1 -Slot 1
#>
param(
    # chaingun or grey_warhorse (or <pack>/<steed>, or one of the game's own steed names with -Vanilla).
    [string]$Steed = 'chaingun',
    # Host only: give it to the player in this slot (0 = you, 1 = the first who joined, ...).
    [int]$Slot = -1,
    [switch]$Vanilla,
    [string]$HomeDir = ''
)
. "$PSScriptRoot\common.ps1"
$toml = Join-Path (Get-KmpHome $HomeDir) 'kmp.toml'
$port = 0
if (Test-Path -LiteralPath $toml) {
    foreach ($line in [System.IO.File]::ReadAllLines($toml)) {
        $l = ($line -replace '#.*$', '').Trim()
        if ($l.StartsWith('[')) { break }
        if ($l -match '^ctl_port\s*=\s*(\d+)$') { $port = [int]$Matches[1] }
    }
}
if ($port -le 0) {
    Write-Host "The debug port is off. Open $toml, change ctl_port = 0 to ctl_port = 47100, save, start the game again, load your campaign and run this again." -ForegroundColor Yellow
    exit 1
}
if (-not $Vanilla -and -not $Steed.Contains('/')) { $Steed = "steeds-extra/$Steed" }
$req = [ordered]@{ cmd = 'debug.grant_steed'; id = 1; type = $Steed }
if ($Slot -ge 0) { $req.slot = $Slot }
try {
    $c = New-Object System.Net.Sockets.TcpClient
    $c.Connect('127.0.0.1', $port)
    $c.ReceiveTimeout = 15000
    $s = $c.GetStream()
    $b = [System.Text.Encoding]::ASCII.GetBytes(($req | ConvertTo-Json -Compress) + "`n")
    $s.Write($b, 0, $b.Length)
    $r = (New-Object System.IO.StreamReader($s)).ReadLine() | ConvertFrom-Json
} catch {
    Write-Host "No answer from the game on port $port. Is it running, and was it started after ctl_port was set? ($($_.Exception.GetBaseException().Message))" -ForegroundColor Yellow
    exit 1
} finally { if ($c) { $c.Close() } }
if ($r -and $r.ok) { Write-Host "Done: $Steed. Look at the game." -ForegroundColor Green; exit 0 }
Write-Host "The game said no: $(if ($r) { $r.error } else { 'empty answer' })" -ForegroundColor Yellow
exit 1
