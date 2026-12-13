use glimt::{
    media::Outcome,
    screen::{monitors, wide, windows, Area, Target},
};
use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*, GdiPlus as gp},
        System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

pub const TRAY: u32 = WM_APP + 10;
pub const REDRAW: u32 = WM_APP + 11;
pub const CLOSE: u32 = WM_APP + 12;
pub const WAKE: u32 = WM_APP + 13;
pub const EVENT: u32 = WM_APP + 14;
pub const RESTORE_TRAY: u32 = WM_APP + 15;
pub const QUIT: u32 = WM_APP + 16;
const OPEN_MENU: usize = 1;
const QUIT_MENU: usize = 2;
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
pub const CLASS: *const u16 = w!("Glimt.Control.1");

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    // Pass events to the outer message loop, keeping Rust state out of reentrant callbacks.
    match msg {
        WM_PAINT => {
            ValidateRect(hwnd, null());
            PostMessageW(hwnd, REDRAW, 0, 0);
        }
        WM_ERASEBKGND => return 1,
        WM_CLOSE => {
            PostMessageW(hwnd, CLOSE, 0, 0);
        }
        WM_COMMAND if lp == 0 && wp == OPEN_MENU => {
            PostMessageW(hwnd, WAKE, 0, 0);
        }
        WM_COMMAND if lp == 0 && wp == QUIT_MENU => {
            PostMessageW(hwnd, QUIT, 0, 0);
        }
        _ if msg != 0 && TASKBAR_CREATED.get() == Some(&msg) => {
            PostMessageW(hwnd, RESTORE_TRAY, 0, 0);
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            PostMessageW(hwnd, WAKE, 1, 0);
        }
        TRAY => {
            PostMessageW(hwnd, WAKE, 2, lp);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

pub struct Window {
    pub handle: HWND,
    pub shortcut: &'static str,
    pub stop_key: bool,
    key: Option<crate::hotkey::Shortcut>,
    tray: NOTIFYICONDATAW,
    gdip: usize,
}

impl Window {
    pub fn create() -> Outcome<Option<Self>> {
        unsafe {
            let existing = FindWindowW(CLASS, w!("Glimt"));
            if !existing.is_null() {
                PostMessageW(existing, WAKE, 0, 0);
                return Ok(None);
            }
            let module = GetModuleHandleW(null());
            let mut icon = LoadImageW(
                module,
                std::ptr::without_provenance(101),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            );
            if icon.is_null() {
                icon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module,
                lpszClassName: CLASS,
                hIcon: icon,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err("Could not register the window.".into());
            }
            let handle = CreateWindowExW(
                WS_EX_APPWINDOW,
                CLASS,
                w!("Glimt"),
                WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if handle.is_null() {
                return Err("Could not create the window.".into());
            }
            let mut gdip = 0;
            let info = gp::GdiplusStartupInput {
                GdiplusVersion: 1,
                ..Default::default()
            };
            if gp::GdiplusStartup(&mut gdip, &info, null_mut()) != 0 {
                return Err("Could not start GDI+.".into());
            }
            let rounded = DWMWCP_ROUND;
            DwmSetWindowAttribute(
                handle,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&rounded as *const i32).cast(),
                4,
            );
            let key = crate::hotkey::Shortcut::bind(handle as usize);
            let shortcut = if key.is_some() {
                "Print Screen"
            } else if RegisterHotKey(
                handle,
                2,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                VK_F9 as u32,
            ) != 0
            {
                "Ctrl + Shift + F9"
            } else {
                "System tray"
            };
            TASKBAR_CREATED.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated")));
            let mut tray = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: handle,
                uID: 1,
                uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
                uCallbackMessage: TRAY,
                hIcon: icon,
                ..Default::default()
            };
            let title = wide(&format!("Glimt  ·  {shortcut}"));
            tray.szTip[..title.len()].copy_from_slice(&title);
            if Shell_NotifyIconW(NIM_ADD, &tray) == 0 {
                tray.uID = 0;
            }
            Ok(Some(Self {
                handle,
                shortcut,
                key,
                stop_key: false,
                tray,
                gdip,
            }))
        }
    }
    pub fn enable_stop(&mut self, active: bool) {
        unsafe {
            if active && !self.stop_key {
                self.stop_key = RegisterHotKey(
                    self.handle,
                    3,
                    MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                    VK_F10 as u32,
                ) != 0;
            } else if !active && self.stop_key {
                UnregisterHotKey(self.handle, 3);
                self.stop_key = false;
            }
        }
    }
    pub fn has_tray(&self) -> bool {
        self.tray.uID != 0
    }
    pub fn restore_tray(&mut self) {
        unsafe {
            self.tray.uID = 1;
            if Shell_NotifyIconW(NIM_ADD, &self.tray) == 0
                && Shell_NotifyIconW(NIM_MODIFY, &self.tray) == 0
            {
                self.tray.uID = 0;
            }
        }
    }
    pub fn tray_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                self.alert("Could not open the tray menu.");
                return;
            }
            let mut point = POINT::default();
            if AppendMenuW(menu, MF_STRING, OPEN_MENU, w!("Open Glimt")) != 0
                && AppendMenuW(menu, MF_STRING, QUIT_MENU, w!("Quit Glimt")) != 0
                && GetCursorPos(&mut point) != 0
            {
                SetForegroundWindow(self.handle);
                TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON,
                    point.x,
                    point.y,
                    0,
                    self.handle,
                    null(),
                );
                PostMessageW(self.handle, WM_NULL, 0, 0);
            } else {
                self.alert("Could not open the tray menu.");
            }
            DestroyMenu(menu);
        }
    }
    pub fn hide(&self) {
        unsafe {
            ShowWindow(
                self.handle,
                if self.tray.uID == 0 {
                    SW_MINIMIZE
                } else {
                    SW_HIDE
                },
            );
        }
    }
    pub fn alert(&self, text: &str) {
        unsafe {
            MessageBoxW(
                self.handle,
                wide(text).as_ptr(),
                w!("Glimt"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    pub fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.handle).max(96) as f32 / 96. }
    }
    pub fn show(&self, size: (i32, i32), bar: bool, center: bool, display: Option<usize>) {
        unsafe {
            let monitor = display
                .map(|id| id as HMONITOR)
                .unwrap_or_else(|| MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST));
            let (mut dpi, mut dy) = (96, 96);
            let s = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy) == 0 {
                dpi as f32 / 96.
            } else {
                self.scale()
            };
            let (w, h) = (
                (size.0 as f32 * s).round() as i32,
                (size.1 as f32 * s).round() as i32,
            );
            let mut pos = RECT::default();
            GetWindowRect(self.handle, &mut pos);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                if display.is_some() {
                    self.show(size, bar, center, None);
                } else {
                    self.alert("Display unavailable.");
                }
                return;
            }
            let r = info.rcWork;
            let x = if center {
                (r.left + r.right - w) / 2
            } else {
                pos.left.clamp(r.left, r.left.max(r.right - w))
            };
            let y = if bar {
                r.top + 16
            } else if center {
                (r.top + r.bottom - h) / 2
            } else {
                pos.top.clamp(r.top, r.top.max(r.bottom - h))
            };
            if bar && SetWindowDisplayAffinity(self.handle, WDA_EXCLUDEFROMCAPTURE) == 0 {
                self.hide();
                return;
            }
            if !bar {
                SetWindowDisplayAffinity(self.handle, WDA_NONE);
            }
            SetWindowPos(
                self.handle,
                if bar { HWND_TOPMOST } else { HWND_NOTOPMOST },
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE,
            );
            ShowWindow(
                self.handle,
                if bar { SW_SHOWNOACTIVATE } else { SW_RESTORE },
            );
            if !bar {
                SetForegroundWindow(self.handle);
            }
        }
    }
    pub fn reveal(&self, path: &Path) -> Outcome<()> {
        let args = wide(&format!("/select,\"{}\"", path.display()));
        unsafe {
            if ShellExecuteW(
                self.handle,
                w!("open"),
                w!("explorer.exe"),
                args.as_ptr(),
                null(),
                SW_SHOWNORMAL,
            ) as usize
                <= 32
            {
                return Err(format!("Could not show {}", path.display()));
            }
        }
        Ok(())
    }
    pub fn copy_file(&self, path: &Path) -> Outcome<()> {
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
        unsafe {
            let head = size_of::<DROPFILES>();
            let mem = GlobalAlloc(GMEM_MOVEABLE, head + name.len() * 2);
            let ptr = GlobalLock(mem);
            if ptr.is_null() {
                GlobalFree(mem);
                return Err("Out of memory.".into());
            }
            ptr.cast::<DROPFILES>().write_unaligned(DROPFILES {
                pFiles: head as u32,
                fWide: 1,
                ..Default::default()
            });
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                ptr.cast::<u8>().add(head).cast(),
                name.len(),
            );
            GlobalUnlock(mem);
            if OpenClipboard(self.handle) != 0 {
                let ok = EmptyClipboard() != 0 && !SetClipboardData(15, mem).is_null();
                CloseClipboard();
                if ok {
                    return Ok(());
                }
            }
            GlobalFree(mem);
            Err("Clipboard busy. Try again.".into())
        }
    }
    pub fn choose(&self, selected: Target) -> Option<(Target, String)> {
        unsafe {
            let menu = CreatePopupMenu();
            let sub = CreatePopupMenu();
            let mut items = vec![(
                Target::Desktop,
                format!("All displays  ·  {}", Area::desktop().label()),
            )];
            items.extend(monitors());
            for (i, (target, label)) in items.iter().enumerate() {
                AppendMenuW(
                    menu,
                    MF_STRING | if *target == selected { MF_CHECKED } else { 0 },
                    i + 1,
                    wide(label).as_ptr(),
                );
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 60000, w!("Select area…"));
            let count = items.len();
            for (item, title) in windows() {
                let short: String = title.chars().take(78).collect();
                items.push((item, title));
                AppendMenuW(
                    sub,
                    MF_STRING,
                    items.len(),
                    wide(&short.replace('&', "&&")).as_ptr(),
                );
            }
            if items.len() == count {
                AppendMenuW(sub, MF_GRAYED, 0, w!("No open windows"));
            }
            AppendMenuW(menu, MF_POPUP, sub as usize, w!("Window"));
            let mut pos = POINT::default();
            GetCursorPos(&mut pos);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pos.x,
                pos.y,
                0,
                self.handle,
                null(),
            ) as usize;
            DestroyMenu(menu);
            if choice == 60000 {
                return match crate::freeze::pick(self) {
                    Ok(area) => {
                        area.map(|r| (Target::Region(r), format!("Area  ·  {}", r.label())))
                    }
                    Err(e) => {
                        self.alert(&e);
                        None
                    }
                };
            }
            items.get(choice.checked_sub(1)?).cloned()
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.tray);
            self.enable_stop(false);
            drop(self.key.take());
            UnregisterHotKey(self.handle, 2);
            DestroyWindow(self.handle);
            gp::GdiplusShutdown(self.gdip);
        }
    }
}
