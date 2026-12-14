use crate::media::{encoder, run, Outcome};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*, GdiPlus as gp},
        System::{DataExchange::*, Memory::*, SystemInformation::GetLocalTime},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    pub fn from_points((x, y): (i32, i32), (r, b): (i32, i32)) -> Self {
        Self {
            x: x.min(r),
            y: y.min(b),
            w: (r - x).abs(),
            h: (b - y).abs(),
        }
    }
    pub fn desktop() -> Self {
        unsafe {
            Self {
                x: GetSystemMetrics(SM_XVIRTUALSCREEN),
                y: GetSystemMetrics(SM_YVIRTUALSCREEN),
                w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    }
    pub fn label(self) -> String {
        format!("{} × {}", self.w, self.h)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Desktop,
    Monitor(usize),
    Region(Area),
    Window { handle: usize, pid: u32 },
}

impl Target {
    pub fn bounds(self) -> Outcome<Area> {
        let mut r = RECT::default();
        unsafe {
            match self {
                Self::Desktop => return Ok(Area::desktop()),
                Self::Region(rect) => return Ok(rect),
                Self::Monitor(id) => {
                    let mut info = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(id as HMONITOR, &mut info) == 0 {
                        return Err("Display disconnected.".into());
                    }
                    r = info.rcMonitor;
                }
                Self::Window { handle, pid } => {
                    let hwnd = handle as HWND;
                    let mut owner = 0;
                    GetWindowThreadProcessId(hwnd, &mut owner);
                    if owner != pid
                        || IsWindowVisible(hwnd) == 0
                        || IsIconic(hwnd) != 0
                        || GetWindowRect(hwnd, &mut r) == 0
                    {
                        return Err("Open or restore the selected window first.".into());
                    }
                }
            }
        }
        Ok(Area::from_points((r.left, r.top), (r.right, r.bottom)))
    }
}

type Choices = Vec<(Target, String)>;
unsafe extern "system" fn monitor_cb(id: HMONITOR, _: HDC, _: *mut RECT, ctx: LPARAM) -> i32 {
    let list = &mut *(ctx as *mut Choices);
    let source = Target::Monitor(id as usize);
    list.push((source, String::new()));
    1
}
pub fn monitors() -> Choices {
    let mut list = Choices::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(monitor_cb),
            &mut list as *mut _ as isize,
        );
    }
    let mut ordered: Vec<_> = list
        .into_iter()
        .filter_map(|(t, _)| Some((t, t.bounds().ok()?)))
        .collect();
    ordered.sort_by_key(|(_, r)| (r.x, r.y));
    let sides = match ordered.as_slice() {
        [(_, a), (_, b)] if (a.x - b.x).abs() >= (a.y - b.y).abs() => ["Left", "Right"],
        [(_, a), (_, b)] if a.y < b.y => ["Top", "Bottom"],
        [_, _] => ["Bottom", "Top"],
        _ => ["", ""],
    };
    ordered
        .into_iter()
        .enumerate()
        .map(|(i, (t, r))| {
            let side = sides.get(i).copied().unwrap_or("");
            let primary = if (r.x, r.y) == (0, 0) {
                " • Main"
            } else {
                ""
            };
            (
                t,
                format!("Display {} {side}{primary}  ·  {}", i + 1, r.label()),
            )
        })
        .collect()
}
pub fn current_display() -> Option<(Target, String)> {
    let mut p = POINT::default();
    unsafe {
        if GetCursorPos(&mut p) == 0 {
            return None;
        }
        let id = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        monitors()
            .into_iter()
            .find(|(t, _)| *t == Target::Monitor(id as usize))
    }
}
unsafe extern "system" fn window_cb(hwnd: HWND, ctx: LPARAM) -> i32 {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let target = Target::Window {
        handle: hwnd as usize,
        pid,
    };
    if pid == std::process::id()
        || target.bounds().is_err()
        || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
    {
        return 1;
    }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        (&mut cloaked as *mut u32).cast(),
        4,
    );
    let mut buf = [0u16; 512];
    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if cloaked == 0 && len > 0 && hwnd != GetShellWindow() {
        let list = &mut *(ctx as *mut Choices);
        list.push((target, String::from_utf16_lossy(&buf[..len as usize])));
    }
    1
}
pub fn windows() -> Choices {
    let mut list = Choices::new();
    unsafe {
        EnumWindows(Some(window_cb), &mut list as *mut _ as isize);
    }
    list
}

pub fn new_path(video: bool, custom: Option<&Path>) -> Outcome<PathBuf> {
    let mut path = [0u16; 260];
    let (dir, ext) = if video {
        (CSIDL_MYVIDEO, "mp4")
    } else {
        (CSIDL_MYPICTURES, "png")
    };
    let mut t = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut t);
        if custom.is_none()
            && SHGetFolderPathW(null_mut(), dir as i32, null_mut(), 0, path.as_mut_ptr()) < 0
        {
            return Err("Could not locate the Windows media folder.".into());
        }
    }
    let folder = custom.map(Path::to_owned).unwrap_or_else(|| {
        PathBuf::from(String::from_utf16_lossy(
            &path[..path.iter().position(|v| *v == 0).unwrap_or(path.len())],
        ))
        .join("Glimt")
    });
    fs::create_dir_all(&folder).map_err(|e| {
        format!(
            "Cannot save to {}. Choose another folder.\n{e}",
            folder.display()
        )
    })?;
    let dest = folder.join(format!(
        "Glimt {:04}-{:02}-{:02} {:02}.{:02}.{:02}-{:03}.{ext}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    ));
    if dest.exists() {
        return Err("File name already in use.".into());
    }
    Ok(dest)
}

struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}

fn grab(area: Area) -> Outcome<Bitmap> {
    unsafe {
        let desktop = GetDC(null_mut());
        if desktop.is_null() {
            return Err("Could not access the display.".into());
        }
        let buffer = CreateCompatibleDC(desktop);
        let bitmap = Bitmap(CreateCompatibleBitmap(desktop, area.w, area.h));
        let old = SelectObject(buffer, bitmap.0);
        let success = !old.is_null()
            && crate::hdr::paint(buffer, area, |part| {
                BitBlt(
                    buffer,
                    part.x - area.x,
                    part.y - area.y,
                    part.w,
                    part.h,
                    desktop,
                    part.x,
                    part.y,
                    SRCCOPY | CAPTUREBLT,
                ) != 0
            });
        SelectObject(buffer, old);
        DeleteDC(buffer);
        ReleaseDC(null_mut(), desktop);
        if !success {
            return Err("Could not capture screen.".into());
        }
        Ok(bitmap)
    }
}

fn save_or_load(file: &Path, bitmap: Option<Bitmap>) -> Outcome<Bitmap> {
    let path: Vec<_> = file.as_os_str().encode_wide().chain([0]).collect();
    const PNG: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
    unsafe {
        let mut token = 0;
        let config = gp::GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        if gp::GdiplusStartup(&mut token, &config, null_mut()) != 0 {
            return Err("GDI+ could not start.".into());
        }
        let mut image = null_mut();
        let mut result = bitmap.unwrap_or(Bitmap(null_mut()));
        let loading = result.0.is_null();
        let mut status = if loading {
            gp::GdipCreateBitmapFromFile(path.as_ptr(), &mut image)
        } else {
            gp::GdipCreateBitmapFromHBITMAP(result.0, null_mut(), &mut image)
        };
        if status == 0 {
            status = if loading {
                gp::GdipCreateHBITMAPFromBitmap(image, &mut result.0, 0xff000000)
            } else {
                gp::GdipSaveImageToFile(image.cast(), path.as_ptr(), &PNG, null())
            };
            gp::GdipDisposeImage(image.cast());
        }
        gp::GdiplusShutdown(token);
        if status != 0 {
            return Err(format!("PNG error {status}."));
        }
        Ok(result)
    }
}

fn copy_bitmap(owner: usize, image: &Bitmap) -> bool {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(
            image.0,
            size_of::<BITMAP>() as i32,
            (&mut info as *mut BITMAP).cast(),
        ) == 0
        {
            return false;
        }
        let (w, h) = (info.bmWidth, info.bmHeight);
        let header = size_of::<BITMAPINFOHEADER>();
        let stride = (w as usize * 3 + 3) & !3;
        let memory = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, header + stride * h as usize);
        let ptr = GlobalLock(memory);
        if ptr.is_null() {
            GlobalFree(memory);
            return false;
        }
        let mut dib = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: header as u32,
                biWidth: w,
                biHeight: h,
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = GetDC(null_mut());
        let rows = GetDIBits(
            dc,
            image.0,
            0,
            h as u32,
            ptr.add(header),
            &mut dib,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        ptr.cast::<BITMAPINFOHEADER>().write(dib.bmiHeader);
        GlobalUnlock(memory);
        if rows != h {
            GlobalFree(memory);
            return false;
        }
        for _ in 0..8 {
            if OpenClipboard(owner as HWND) != 0 {
                // CF_DIB is independent of the process that owns the source HBITMAP.
                let ok = EmptyClipboard() != 0 && !SetClipboardData(8, memory).is_null();
                CloseClipboard();
                if ok {
                    return true;
                }
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        GlobalFree(memory);
        false
    }
}

/// A GDI surface owned by the UI thread, always addressed in physical pixels.
pub struct Surface {
    pub dc: HDC,
    bitmap: Bitmap,
    old: HGDIOBJ,
}
impl Surface {
    fn attach(bitmap: Bitmap) -> Outcome<Self> {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let old = SelectObject(dc, bitmap.0);
            if old.is_null() {
                DeleteDC(dc);
                return Err("Not enough graphics memory.".into());
            }
            Ok(Self { dc, bitmap, old })
        }
    }
    pub fn freeze(area: Area) -> Outcome<Self> {
        unsafe {
            DwmFlush();
        }
        Self::attach(grab(area)?)
    }
    pub fn blank(w: i32, h: i32) -> Outcome<Self> {
        unsafe {
            let dc = GetDC(null_mut());
            let bitmap = Bitmap(CreateCompatibleBitmap(dc, w, h));
            ReleaseDC(null_mut(), dc);
            Self::attach(bitmap)
        }
    }
    pub fn cut(&self, area: Area) -> Outcome<Shot> {
        let mut crop = Self::blank(area.w, area.h)?;
        unsafe {
            if BitBlt(
                crop.dc, 0, 0, area.w, area.h, self.dc, area.x, area.y, SRCCOPY,
            ) == 0
            {
                return Err("Could not crop the image.".into());
            }
            GdiFlush();
        }
        Ok(Shot(std::mem::replace(
            &mut crop.bitmap,
            Bitmap(null_mut()),
        )))
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteDC(self.dc);
        }
    }
}
pub struct Shot(Bitmap);
// The bitmap is detached and flushed before transfer. It is never shared between threads.
unsafe impl Send for Shot {}
impl Shot {
    pub fn save(self, file: &Path) -> Outcome<()> {
        save_or_load(file, Some(self.0)).map(drop)
    }
    pub fn copy(&self, owner: usize) -> bool {
        copy_bitmap(owner, &self.0)
    }
}

pub fn snapshot(target: Target, path: &Path, clipboard: Option<usize>) -> Outcome<bool> {
    let area = target.bounds()?;
    unsafe {
        DwmFlush();
    }
    let bitmap = if let Target::Window { handle, .. } = target {
        run(encoder()?.args(["-filter_complex",&format!("gfxcapture=hwnd={handle}:dup_frames=0:capture_border=1:capture_cursor=0,hwdownload,format=bgra,format=rgb24"),"-frames:v","1","-update","1"]).arg(path))?;
        None
    } else {
        Some(grab(area)?)
    };
    let image = save_or_load(path, bitmap)?;
    Ok(clipboard.is_some_and(|hwnd| copy_bitmap(hwnd, &image)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn displays_have_unique_numbers_and_positions() {
        let displays = monitors();
        for (i, (_, name)) in displays.iter().enumerate() {
            assert!(name.starts_with(&format!("Display {} ", i + 1)), "{name}");
            if displays.len() == 2 {
                assert!(
                    ["Left", "Right", "Top", "Bottom"]
                        .iter()
                        .any(|side| name.contains(side)),
                    "{name}"
                );
            }
        }
    }
    #[test]
    fn drag_across_origin_in_reverse() {
        assert_eq!(
            Area::from_points((1440, 800), (-2000, -10)),
            Area {
                x: -2000,
                y: -10,
                w: 3440,
                h: 810
            }
        );
    }
}
