# Removes Glimt for the current user. Recordings and screenshots stay where they are.
$ErrorActionPreference = 'Stop'
Get-Process -Name 'Glimt' -ErrorAction SilentlyContinue | Stop-Process -Force
foreach ($link in @(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Glimt.lnk'),
    (Join-Path ([Environment]::GetFolderPath('Startup')) 'Glimt.lnk'))) {
    if (Test-Path -LiteralPath $link) { Remove-Item -LiteralPath $link }
}
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Glimt'
if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
Write-Host 'Glimt removed.'
