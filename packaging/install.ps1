# Installs or updates Glimt for the current user. No admin rights needed.
#   irm https://github.com/Vonsek/Glimt/releases/latest/download/install.ps1 | iex
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Glimt'
$zip = Join-Path ([System.IO.Path]::GetTempPath()) ("glimt-" + [guid]::NewGuid().ToString('N') + ".zip")
$url = 'https://github.com/Vonsek/Glimt/releases/latest/download/Glimt-Windows-x64.zip'
try {
    Write-Host 'Downloading Glimt...'
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
    Get-Process -Name 'Glimt' -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 500
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Expand-Archive -LiteralPath $zip -DestinationPath $dir -Force
    $exe = Join-Path $dir 'Glimt.exe'
    $shell = New-Object -ComObject WScript.Shell
    $menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Glimt.lnk'
    $link = $shell.CreateShortcut($menu)
    $link.TargetPath = $exe
    $link.WorkingDirectory = $dir
    $link.Description = 'Screenshots and screen recordings'
    $link.Save()
    # Start in the tray with Windows so Print Screen always opens Glimt.
    $startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'Glimt.lnk'
    $link = $shell.CreateShortcut($startup)
    $link.TargetPath = $exe
    $link.Arguments = '--tray'
    $link.WorkingDirectory = $dir
    $link.Save()
    Start-Process -FilePath $exe
    Write-Host "Glimt installed in $dir and started. Press Print Screen to capture."
} finally {
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip }
}
