A big rework: much smaller recordings at full 4K quality, a redesigned panel, and a one-line installer with FFmpeg included.

**Install or update** (PowerShell):
```powershell
irm https://github.com/Vonsek/Glimt/releases/latest/download/install.ps1 | iex
```

### Highlights
- Records with your GPU's most efficient encoder (AV1, HEVC or H.264 on NVIDIA, AMD or Intel) using constant-quality encoding. Still screens cost almost nothing, motion keeps its detail.
- Full resolution, correct colors, faststart MP4s.
- New look for the panel, recording bar and review screen. Settings are remembered.
- Discard a take from the recording bar. Play a recording from the review screen.
- One-click MP4 copies under 10, 25, 50, 100 or 500 MB for Discord and chats, plus GIF.
- Win + Shift + S no longer pops the Start menu after a snip.
- FFmpeg is bundled. No setup script.

FFmpeg in `media` is a GPL build from BtbN/FFmpeg-Builds; its license is included.
