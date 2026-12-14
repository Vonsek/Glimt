# Glimt

A small, fast screenshot and screen recording tool for Windows 11, written in Rust. Press **Print Screen** to freeze the desktop, crop and mark up. Switch to **Record** to capture a display, a window or an area in full resolution, with small files.

## Install

Open PowerShell and run:

```powershell
irm https://github.com/Vonsek/Glimt/releases/latest/download/install.ps1 | iex
```

This installs Glimt for your user in `%LOCALAPPDATA%\Programs\Glimt`, adds it to the Start menu and to startup (in the tray), and opens it. Run the same line again to update. `Uninstall.ps1` in that folder removes it. Recordings and screenshots are never touched.

You can also download **Glimt-Windows-x64.zip** from [Releases](https://github.com/Vonsek/Glimt/releases/latest), extract it anywhere and run **Glimt.exe**. FFmpeg is included in the **media** folder; nothing else to set up.

## Screenshots

Press **Print Screen** (or **Win + Shift + S**). All displays freeze at their physical resolution. Drag to select, even across monitors, then mark up.

| Control | Action |
| --- | --- |
| Pen, Arrow, Box, Oval | Drag over the selection to draw. |
| Text | Click to place text, then type. Shift + Enter adds a line. |
| Color dot and stroke size | Cycle colors and line widths. |
| Ctrl + Z or Undo | Remove the last mark. Undo again with no marks to clear the crop. |
| Tab | Hide or restore the toolbar. |
| Enter or Save & copy | Save a PNG and copy it to the clipboard. |
| Record | Record the selected area instead. |
| Esc or right-click | Discard. |

HDR displays are converted to sRGB using each display's Windows SDR white level.

## Recording

1. Open the panel and choose **Record**. Pick the display, a window or an area under **Record**.
2. Toggle **Microphone** and **System audio**.
3. Choose **Quality**, **Frame rate** and **Format**. Glimt remembers them.
4. Click **Start recording**. Stop with the **Stop** button, **Print Screen**, or **Ctrl + Shift + F10** from inside a game. The trash button discards the take after a second click.
5. When it is saved, **Copy file** puts it on the clipboard for pasting into Discord, Explorer or a chat. **Play** opens it, **Folder** shows it.

### Small files at full quality

Recordings use your graphics card's hardware encoder and keep the full source resolution, 4K included. On first launch Glimt runs a short test of each encoder and picks the most efficient one your GPU supports: **AV1** (NVIDIA RTX 40/50, AMD RX 7000+, Intel Arc), then **HEVC**, then **H.264**. Frames go from the capture straight to the encoder on the GPU, with no copy through system memory.

Instead of a fixed bitrate, Glimt uses constant-quality encoding. Still screens, text and slow scrolling cost almost nothing, while fast motion gets the bits it needs. That is what makes files small without blocky motion or smeared text. Colors are tagged (BT.709) so every player shows them the same.

| Quality | Use |
| --- | --- |
| Smaller | Long recordings, tutorials, meetings. |
| Balanced (default) | Visually lossless for most content. |
| Best | Fine detail and fast games, larger files. |

If the GPU encoder cannot start, Glimt falls back automatically: to a system-memory copy, then another hardware codec, then the CPU.

### Sharing

On the review screen, pick a size (**10 MB** fits Discord without Nitro) and click **MP4** to make an H.264 copy that plays everywhere and stays under that size, or **GIF** for a silent loop. Copies sit beside the original, which is never changed.

## Location and shortcuts

**Save to** accepts any folder. By default screenshots go to **Pictures\Glimt** and videos to **Videos\Glimt**. Settings live in `%LOCALAPPDATA%\Glimt`.

Closing the panel keeps Glimt in the tray with its shortcuts active. Right-click the tray icon and choose **Quit Glimt** to exit. `Glimt.exe --tray` starts hidden. `Glimt.exe --review <video>` opens the sharing screen for an existing video.

## Build and verify

Use Rust for x86_64-pc-windows-msvc, Visual Studio C++ Build Tools and a Windows SDK with rc.exe. The build turns [glimt.svg](assets/glimt.svg) into a multi-resolution Windows icon. The SVG renderer is a build dependency only.

```powershell
cargo build --locked --release
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
$env:PATH = (Resolve-Path .\media).Path + ';' + $env:PATH   # FFmpeg + FFprobe
cargo test --locked
```

The tests use synthetic audio and video. Additional manual checks require an interactive test desktop. Close Glimt before running the UI check. It replaces the clipboard with a synthetic crop, temporarily displays a white test surface and records a few seconds of the desktop. Use a test desktop free of sensitive information. The audio check briefly opens both endpoints and discards samples.

```powershell
cargo run --example check_desktop
cargo run --release --example check_color
cargo run --example check_audio
cargo run --example check_video
cargo run --example check_video -- screen --fps=120
cargo run --example check_video -- static
cargo run --example check_video -- window --desktop-audio
cargo run --example check_ui -- target/release/glimt.exe --resident-check
cargo run --example check_ui -- target\release\glimt.exe --send-key
```

Builds, test captures and personal settings stay out of version control. The release bundles a GPL build of FFmpeg from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) in the **media** folder, with its license. See the [FFmpeg legal page](https://ffmpeg.org/legal.html).

### Cross-build from Linux

`packaging/build-release.sh <ffmpeg-win64-gpl-shared.zip>` builds the app with MinGW (`rustup target add x86_64-pc-windows-gnu`, `mingw-w64`) and writes `dist/Glimt-Windows-x64.zip` plus `dist/install.ps1`. The test binaries also run under Wine with the bundled FFmpeg on `WINEPATH`.
