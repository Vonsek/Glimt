use super::{
    desktop::{Window, CLASS, CLOSE, REDRAW, WAKE},
    markup::{self, Button, Toolbar},
};
use glimt::{
    editor::{Editor, Tool, COLORS},
    media::Outcome,
    screen::{monitors, Area, Shot, Surface},
    storage,
};
use std::{
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

pub enum Finish {
    Cancelled,
    Capture(Shot),
    Record(Option<Area>),
    Region(Area),
}
struct Overlay {
    hwnd: HWND,
    desktop: Area,
    base: Surface,
    canvas: Surface,
    previous: Option<Area>,
    bar: Toolbar,
    editor: Editor,
}
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            ReleaseCapture();
            DestroyWindow(self.hwnd);
        }
    }
}

impl Overlay {
    fn new(win: &Window) -> Outcome<Self> {
        let desktop = Area::desktop();
        win.hide();
        let base = Surface::freeze(desktop)?;
        let canvas = Surface::blank(desktop.w, desktop.h)?;
        let (monitor, area) = monitors()
            .into_iter()
            .filter_map(|(m, _)| m.bounds().ok().map(|r| (m, r)))
            .find(|(_, r)| r.x == 0 && r.y == 0)
            .ok_or("Main display unavailable.")?;
        let mut dpi = 96;
        let mut y_dpi = 96;
        unsafe {
            if let glimt::screen::Target::Monitor(id) = monitor {
                GetDpiForMonitor(id as _, MDT_EFFECTIVE_DPI, &mut dpi, &mut y_dpi);
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Glimt Capture"),
                WS_POPUP,
                desktop.x,
                desktop.y,
                desktop.w,
                desktop.h,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return Err("Cannot display the frozen frame.".into());
            }
            let editor = Editor::new(desktop.w, desktop.h);
            let bar = Toolbar::new(desktop, area, dpi as f32 / 96.);
            Ok(Self {
                hwnd,
                desktop,
                base,
                canvas,
                previous: None,
                bar,
                editor,
            })
        }
    }

    fn compose(&mut self, preview: bool) {
        let c = self.canvas.dc;
        let r = self.editor.area();
        let frame = self.editor.frame;
        unsafe {
            let previous = self.previous;
            let toolbar = self.bar.bounds();
            let full = previous.is_none() || self.editor.selection.is_none();
            let expanded = |r: Area| Area {
                x: r.x - 3,
                y: r.y - 3,
                w: r.w + 6,
                h: r.h + 6,
            };
            if preview {
                // Darken only the old crop and toolbar when editing. No stretched full-desktop blend per stroke.
                let shade = |a: Area| {
                    PatBlt(c, a.x, a.y, a.w, a.h, BLACKNESS);
                    GdiAlphaBlend(
                        c,
                        a.x,
                        a.y,
                        a.w,
                        a.h,
                        self.base.dc,
                        a.x,
                        a.y,
                        a.w,
                        a.h,
                        BLENDFUNCTION {
                            SourceConstantAlpha: if self.editor.selection.is_some() {
                                115
                            } else {
                                181
                            },
                            ..Default::default()
                        },
                    );
                };
                if full {
                    shade(frame);
                } else {
                    if let Some(old) = previous.filter(|old| *old != r) {
                        shade(expanded(old));
                    }
                    shade(toolbar);
                }
            }
            if !preview || self.editor.selection.is_some() || !self.editor.marks.is_empty() {
                BitBlt(c, r.x, r.y, r.w, r.h, self.base.dc, r.x, r.y, SRCCOPY);
            }
            markup::marks(c, &self.editor, self.bar.scale, preview);
            if preview {
                if self.editor.selection.is_some() {
                    let brush = CreateSolidBrush(0xc1ed69);
                    for i in 1..=3 {
                        FrameRect(
                            c,
                            &RECT {
                                left: r.x - i,
                                top: r.y - i,
                                right: r.x + r.w + i,
                                bottom: r.y + r.h + i,
                            },
                            brush,
                        );
                    }
                    DeleteObject(brush);
                }
                self.bar.draw(c, &self.editor);
                let out = GetDC(self.hwnd);
                let refresh = |a: Area| {
                    BitBlt(out, a.x, a.y, a.w, a.h, c, a.x, a.y, SRCCOPY);
                };
                if full {
                    refresh(frame);
                } else {
                    if let Some(old) = previous.filter(|old| *old != r) {
                        refresh(expanded(old));
                    }
                    refresh(expanded(r));
                    refresh(toolbar);
                }
                self.previous = self.editor.selection;
                ReleaseDC(self.hwnd, out);
            }
        }
    }
    fn absolute(&self) -> Area {
        let r = self.editor.area();
        Area {
            x: r.x + self.desktop.x,
            y: r.y + self.desktop.y,
            ..r
        }
    }
    fn save(&mut self) -> Outcome<Finish> {
        self.compose(false);
        self.canvas.cut(self.editor.area()).map(Finish::Capture)
    }
    fn run(&mut self, mut folder: Option<&mut Option<PathBuf>>) -> Outcome<Finish> {
        let picking = folder.is_none();
        self.bar.hidden = picking;
        unsafe {
            let hwnd = self.hwnd;
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            self.compose(true);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                let p = (msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32);
                let button = self.bar.hit(p);
                match msg.message {
                    WM_HOTKEY | CLOSE | WM_RBUTTONDOWN | WM_DISPLAYCHANGE => break,
                    WM_KEYDOWN => {
                        let key = msg.wParam as u16;
                        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                        if key == VK_ESCAPE {
                            break;
                        }
                        if self.editor.dragging() {
                            continue;
                        }
                        match key {
                            VK_RETURN if self.editor.typing && GetKeyState(VK_SHIFT as i32) < 0 => {
                                self.editor.character(10)
                            }
                            VK_RETURN if picking => return Ok(Finish::Region(self.absolute())),
                            VK_RETURN => return self.save(),
                            VK_Z if ctrl => self.editor.undo(),
                            VK_TAB if !picking => self.bar.hidden = !self.bar.hidden,
                            VK_BACK => self.editor.character(8),
                            _ => {
                                TranslateMessage(&msg);
                                continue;
                            }
                        }
                    }
                    WM_CHAR if msg.wParam >= 32 => self.editor.character(msg.wParam as u16),
                    WM_LBUTTONDOWN => {
                        if let Some(b) = button {
                            match b {
                                Button::Cancel => break,
                                Button::Save => return self.save(),
                                Button::Record => {
                                    return Ok(Finish::Record(
                                        self.editor.selection.map(|_| self.absolute()),
                                    ))
                                }
                                Button::Tool(t) => self.editor.choose(t),
                                Button::Undo => self.editor.undo(),
                                Button::Color => {
                                    self.editor.color = (self.editor.color + 1) % COLORS.len()
                                }
                                Button::Width => {
                                    self.editor.width = match self.editor.width {
                                        1 => 3,
                                        3 => 6,
                                        6 => 10,
                                        _ => 1,
                                    }
                                }
                                Button::Folder => {
                                    if let Some(dest) = folder.as_deref_mut() {
                                        SetWindowPos(
                                            hwnd,
                                            HWND_NOTOPMOST,
                                            0,
                                            0,
                                            0,
                                            0,
                                            SWP_NOMOVE | SWP_NOSIZE,
                                        );
                                        let selected = storage::choose(hwnd as usize);
                                        SetWindowPos(
                                            hwnd,
                                            HWND_TOPMOST,
                                            0,
                                            0,
                                            0,
                                            0,
                                            SWP_NOMOVE | SWP_NOSIZE,
                                        );
                                        if let Some(path) = selected? {
                                            *dest = Some(path);
                                        }
                                    }
                                }
                            }
                        } else {
                            self.editor.begin(p);
                            if self.editor.dragging() {
                                SetCapture(hwnd);
                            }
                        }
                    }
                    WM_MOUSEMOVE => {
                        SetCursor(LoadCursorW(
                            null_mut(),
                            if button.is_some() {
                                IDC_HAND
                            } else if self.editor.tool == Tool::Text {
                                IDC_IBEAM
                            } else {
                                IDC_CROSS
                            },
                        ));
                        if !self.editor.dragging() {
                            continue;
                        }
                        self.editor.update(p);
                    }
                    WM_LBUTTONUP if self.editor.dragging() => {
                        self.editor.end(p);
                        ReleaseCapture();
                        if picking && self.editor.selection.is_some() {
                            return Ok(Finish::Region(self.absolute()));
                        }
                    }
                    REDRAW if msg.hwnd == hwnd => {
                        self.previous = None;
                    }
                    WM_SETCURSOR | REDRAW | WAKE => continue,
                    _ => {
                        DispatchMessageW(&msg);
                        continue;
                    }
                }
                self.compose(true);
            }
        }
        Ok(Finish::Cancelled)
    }
}
pub fn capture(win: &Window, folder: &mut Option<PathBuf>) -> Outcome<Finish> {
    Overlay::new(win)?.run(Some(folder))
}
pub fn pick(win: &Window) -> Outcome<Option<Area>> {
    match Overlay::new(win)?.run(None)? {
        Finish::Region(r) if r.w >= 8 && r.h >= 8 => Ok(Some(r)),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dim_only_outside_the_crop() {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                128,
                96,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!hwnd.is_null());
            let editor = Editor::new(128, 96);
            let desktop = editor.frame;
            let mut view = Overlay {
                hwnd,
                desktop,
                editor,
                base: Surface::blank(128, 96).unwrap(),
                canvas: Surface::blank(128, 96).unwrap(),
                bar: Toolbar::new(desktop, desktop, 1.),
                previous: None,
            };
            view.bar.hidden = true;
            PatBlt(view.base.dc, 0, 0, 128, 96, WHITENESS);
            let dc = view.canvas.dc;
            let level = |x| GetPixel(dc, x, 50) & 255;
            view.compose(true);
            let initial = level(10);
            view.editor.begin((25, 25));
            view.editor.update((105, 80));
            view.compose(true);
            println!(
                "initial={initial} outside={} inside={}",
                level(10),
                level(50)
            );
            assert_eq!(initial, 181);
            assert_eq!(level(10), 115);
            assert_eq!(level(50), 255);
            view.editor.end((80, 75));
            view.compose(true);
            assert_eq!(level(95), 115);
            view.compose(false);
            assert_eq!(level(50), 255);
            view.editor.undo();
            view.compose(true);
            assert_eq!(level(10), initial);
        }
    }
}
