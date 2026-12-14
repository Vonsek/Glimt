#!/usr/bin/env bash
# Builds dist/Glimt-Windows-x64.zip from Linux: Glimt cross-compiled with MinGW plus a
# BtbN FFmpeg build (GPL, shared) in the media folder. Usage: packaging/build-release.sh FFMPEG_ZIP
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
ffzip="$(realpath "$1")"
cargo build --release --locked --target x86_64-pc-windows-gnu --manifest-path "$root/Cargo.toml"
stage="$(mktemp -d)"
unpack="$(mktemp -d)"
unzip -q "$ffzip" -d "$unpack"
bin="$(find "$unpack" -type d -name bin | head -1)"
mkdir -p "$stage/media"
cp "$root/target/x86_64-pc-windows-gnu/release/glimt.exe" "$stage/Glimt.exe"
cp "$bin"/ffmpeg.exe "$bin"/ffprobe.exe "$bin"/*.dll "$stage/media/"
cp "$(dirname "$bin")/LICENSE.txt" "$stage/media/FFMPEG-LICENSE.txt"
cp "$root/README.md" "$stage/README.md"
cp "$root/packaging/uninstall.ps1" "$stage/Uninstall.ps1"
mkdir -p "$root/dist"
rm -f "$root/dist/Glimt-Windows-x64.zip"
(cd "$stage" && zip -q -9 -r "$root/dist/Glimt-Windows-x64.zip" .)
cp "$root/packaging/install.ps1" "$root/dist/install.ps1"
rm -rf "$stage" "$unpack"
ls -la "$root/dist"
