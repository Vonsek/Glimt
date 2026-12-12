# Downloads the media tools from the FFmpeg Windows build provider. No admin rights or PATH changes.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$build = 'ffmpeg-2026-12-10-git-3166f4523b-essentials_build'
$expected = 'AAB527E45D0A81901F3609D960F1538F7B0E0FBE8EE563CD02D37758AB79033E'
$media = Join-Path $PSScriptRoot 'media'
$archive = Join-Path ([System.IO.Path]::GetTempPath()) ("glimt-" + [guid]::NewGuid().ToString('N') + ".7z")
try {
    if (Test-Path -LiteralPath $media) {
        throw 'A media folder already exists. Move it aside first to avoid replacing any of your files.'
    }
    Write-Output 'Downloading the pinned FFmpeg essentials build...'
    curl.exe --fail --location --silent --show-error --proto '=https' --proto-redir '=https' --retry 2 --retry-delay 4 --max-time 180 "https://www.gyan.dev/ffmpeg/builds/packages/$build.7z" --output $archive
    if ($LASTEXITCODE -ne 0) { throw 'Download failed. See README.md for manual setup.' }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
        throw 'Unexpected archive checksum. No files extracted.'
    }
    New-Item -ItemType Directory -Path $media | Out-Null
    tar.exe -xf $archive -C $media --strip-components 2 "$build/bin/ffmpeg.exe" "$build/bin/ffprobe.exe"
    if ($LASTEXITCODE -ne 0) { throw 'Extraction failed. See README.md for manual setup.' }
    tar.exe -xf $archive -C $media --strip-components 1 "$build/LICENSE"
    if ($LASTEXITCODE -ne 0) { throw 'Could not extract FFmpeg license.' }
    $filters = & (Join-Path $media 'ffmpeg.exe') -hide_banner -h filter=gfxcapture
    if ($LASTEXITCODE -ne 0 -or !($filters -match 'dup_frames')) { throw 'This build lacks the required capture filter.' }
    & (Join-Path $media 'ffprobe.exe') -version | Select-Object -First 1
    if ($LASTEXITCODE -ne 0) { throw 'FFprobe did not start.' }
    Write-Output 'Media tools installed. Open Glimt.exe.'
} finally {
    if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive }
}
