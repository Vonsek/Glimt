# Glimt

A small native Windows capture tool written in Rust. Freeze the entire desktop, mark up a crop, or record a window, one display, a region or all displays. The UI, screenshot editor and clipboard use Windows directly. Video uses separate FFmpeg processes.

## Get started

1. Download **Glimt-Windows-x64.zip** from [Releases](https://github.com/Vonsek/Glimt/releases/latest) and extract it to a writable folder.
2. Open **Glimt.exe** on Windows 11 x64. The desktop snipping editor works without media tools.
3. For window snapshots, video, audio and GIF export, run **Setup-Media.ps1** from the extracted folder in PowerShell. It downloads the pinned Windows FFmpeg essentials build from [Gyan](https://www.gyan.dev/ffmpeg/builds/), verifies SHA-256 and extracts the binaries and license under **media**. It leaves the system PATH unchanged. Close Glimt before updating files.

If you already have FFmpeg and FFprobe, Glimt checks next to the executable, then its **media** subfolder, then PATH. For manual setup, extract **ffmpeg.exe** and **ffprobe.exe** from a current [Windows build](https://www.gyan.dev/ffmpeg/builds/) into **media**. Check that running `ffmpeg -hide_banner -h filter=gfxcapture` lists `dup_frames`. Older capture builds can stall on a motionless window.

## Capture a screenshot

Press **Print Screen**. Both displays freeze at their physical resolution. Drag in either direction, including across a monitor boundary. Release to edit. The image stays in memory until you confirm.

| Control | Action |
| --- | --- |
| Pen, Arrow, Box, Oval | Drag over the selection to draw. |
| Text | Click to place text, then type. Shift + Enter adds a line. |
| Color dot and stroke size | Cycle colors and line widths for new marks. |
| Ctrl + Z or Undo | Remove the last mark. Undo again with no marks to clear the crop. |
| Crop | Draw a new selection on the original frozen frame. |
| Tab | Hide or restore the toolbar to reach the area underneath. |
| Enter or Save & copy | Save a PNG and copy the same pixels to the clipboard. With no selection, use all displays. |
| Esc or right-click | Discard the frozen frame. |

Use **Ctrl + V** to paste. The toolbar and selection border are excluded. The folder icon opens the destination picker. The main panel also supports direct PNG capture of an individual display, a window or a previously chosen region.

Desktop screenshots use DXGI on SDR and HDR displays. Glimt retries blank or cursor-only frames, then uses legacy capture on unavailable outputs. On HDR monitors the editor converts floating-point frames to sRGB using each display's Windows SDR white level. This conversion applies only to desktop snapshots. If an exclusive fullscreen game still produces a black image, try borderless fullscreen. Protected content can remain black.

## Record

1. Click **Record** in the frozen toolbar to return to live video. A selected area carries over. You can also use **Recording** in the main panel.
2. Without a crop, recording defaults to the display under the pointer when you press Print Screen or enter Recording. The mint rectangle marks the selected screen. Glimt numbers screens by position. Open **Record from** to select all displays, a single display, an area or a visible window. Restore minimized windows before selecting them.
3. Toggle **Microphone** and **System audio** independently. Both start off. The inputs use the Windows default devices. System audio captures the playback device even for a single-window recording.
4. Choose **30 FPS**, **60 FPS** (default) or **120 FPS**. The choice lasts until you quit Glimt. Actual frame delivery depends on the display refresh rate, capture area and encoder. The file may contain repeated frames, especially across multiple 4K displays.
5. Choose **Light** for gameplay up to 1080p, **Balanced** (default) for full resolution with a bitrate limit, or **High** for maximum detail and larger files. This setting affects the original. It lasts until you quit Glimt.
6. Click **Start recording**. Press **Ctrl + Shift + F10** from your game to stop without clicking. Glimt registers this shortcut only during recording. If another app owns it, use **Print Screen** or the shortcut on the stop bar.
7. Select a size limit of **19** (default), **50**, **100**, **200** or **500 MB**, then click **H.264** or **AV1**. Changing the limit returns the selection to Original. Each combination has its own output file unless the original already fits.

| Format | Result |
| --- | --- |
| Original | MP4 saved automatically at the selected recording quality and frame rate. No fixed file size cap. |
| H.264 | MP4 up to the selected limit. Choose 19 MB for the original Discord preset. An H.264 original within budget is reused. |
| AV1 | MP4 up to the selected limit. Requires a compatible player. Software encoding can take longer. |
| GIF | Silent looping animation at 12 fps, up to 800 × 600. No 19 MB limit. |

Choose a format, then **Copy file** or **Show file**. Exports keep the original. Both size-limited presets adapt bitrate, dimensions and frame rate to the duration and check the final byte count. A larger limit or a shorter clip gives each second more detail. Actual upload limits depend on the receiving account or server. Glimt does not upload recordings.

Single-display crops can stay on the GPU. Regions spanning several displays still use desktop capture. For a 4K source at 60 FPS, Balanced targets 20 Mbps at 4K and Light targets 8 Mbps at 1080p. Both allow short bitrate peaks up to 1.5 times the target. File size varies with motion, duration and audio. High keeps the previous QP 16 NVIDIA settings and can use substantially more disk space.

Recording tries NVIDIA hardware encoding first, including HEVC for frames wider or taller than 4096 pixels. A software H.264 fallback is available on startup failure. Some odd dimensions require a one-pixel adjustment. Protected windows may appear black. Capturing multiple 4K displays, long GIFs or software encoding can be resource intensive. Audio capture writes temporary PCM tracks to the destination during recording, then mixes them to AAC. Allow enough disk space for the original and the temporary files.

## Location and shortcuts

**Save to** accepts a drive or folder. By default screenshots use **Pictures\Glimt** and videos use **Videos\Glimt**. Choosing a custom folder applies to both. Glimt remembers it in `%LOCALAPPDATA%\Glimt\folder.txt`. Converted files sit beside their original.

Close the panel with **X**, **Alt + F4** or **Esc** to keep Glimt in the system tray with its shortcuts active. Click the tray icon to reopen the panel. To stop Glimt and release its shortcuts, right-click the tray icon and choose **Quit Glimt** when idle. If Windows cannot create a tray icon, **X** exits and **Esc** minimizes instead. Launch with `Glimt.exe --tray` to start minimized. Glimt leaves Windows startup settings alone.

While running, Glimt handles both **Print Screen** and **Win + Shift + S** using a [Windows keyboard callback](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc). Some keyboards send the second shortcut from their screenshot key. Both shortcuts open Glimt or stop an active recording. Other keys pass through. The callback stores no keystroke history. If the callback is unavailable, the panel shows the fallback shortcut or the tray option.

## Build and verify

Use Rust for x86_64-pc-windows-msvc, Visual Studio C++ Build Tools and a Windows SDK with rc.exe. The build turns [glimt.svg](assets/glimt.svg) into a multi-resolution Windows icon. The SVG renderer is a build dependency only.

```powershell
cargo build --locked --release
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
$env:PATH = (Resolve-Path .\media).Path + ';' + $env:PATH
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

Builds, test captures and personal settings stay out of version control. The release includes the app and the optional setup script. FFmpeg and FFprobe are external tools with their own [license information](https://ffmpeg.org/legal.html).
