param([ValidateSet('install','undo')][string]$Action)
$ErrorActionPreference = 'Stop'
$orig  = '8baa64e455110e6dae04ba95ef38b069d869bbc95827d78d46b81cf6fb00c3c7'
$fixed = '4ef8ef7192be72c126cf428b20c5924f53f8ff2a1435fe2544e2c2ae7bb53e00'
$server = Join-Path $env:LOCALAPPDATA 'FreeRealmsExpanded\server'
$live   = Join-Path $server 'bin\osfr-gateway.exe'
$backup = Join-Path $PSScriptRoot 'osfr-gateway.original.exe'
$new    = Join-Path $PSScriptRoot 'osfr-gateway.fixed.exe'
function Get-Sha($p) { (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash.ToLower() }
function Stop-WithMessage($m) { Write-Host $m; exit 1 }
$busy = Get-Process | Where-Object { $_.ProcessName -match '^(osfr-gateway|osfr-login|osfr-account.*|FreeRealms.*)$' }
if ($busy) { Stop-WithMessage "Close the game first. Still running: $(($busy.ProcessName | Sort-Object -Unique) -join ', ')" }
$now = Get-Sha $live
if ($Action -eq 'install') {
  if ($now -eq $fixed) { Write-Host 'The housing fix is already installed.'; exit 0 }
  if ($now -ne $orig) { Stop-WithMessage 'Your server is a different version from the one this fix was made for. Nothing was changed.' }
  if ((Get-Sha $new) -ne $fixed) { Stop-WithMessage 'The fixed server file is damaged. Nothing was changed.' }
  $save = Join-Path $PSScriptRoot ('save-backup-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
  Copy-Item -LiteralPath (Join-Path $server 'state') -Destination $save -Recurse
  Copy-Item -LiteralPath $live -Destination $backup -Force
  if ((Get-Sha $backup) -ne $orig) { Stop-WithMessage 'The backup did not copy correctly. Nothing was changed.' }
  $source = $new; $want = $fixed; $done = "Housing fix installed. Your save was backed up to $save"
} else {
  if ($now -eq $orig) { Write-Host 'The original server is already in place.'; exit 0 }
  if ($now -ne $fixed) { Stop-WithMessage 'Your server has been updated since the fix. Nothing was changed.' }
  if (-not (Test-Path -LiteralPath $backup) -or (Get-Sha $backup) -ne $orig) { Stop-WithMessage 'The original backup is missing or damaged. Nothing was changed.' }
  $source = $backup; $want = $orig; $done = 'Original server restored. Your save was left as it is.'
}
Copy-Item -LiteralPath $source -Destination $live -Force
if ((Get-Sha $live) -ne $want) { Stop-WithMessage 'The copy did not finish correctly. Run this again.' }
Write-Host $done
