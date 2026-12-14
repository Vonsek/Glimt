use super::view::Canvas;
use glimt::{
    editor::{Editor, Mark, Tool, COLORS},
    screen::Area,
};
use std::ptr::null_mut;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::RECT,
        Graphics::{Gdi::*, GdiPlus as gp},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Tool(Tool),
    Color,
    Width,
    Undo,
    Record,
    Save,
    Cancel,
    Folder,
}
pub struct Toolbar {
    pub left: i32,
    pub top: i32,
    pub scale: f32,
    pub hidden: bool,
    buttons: Vec<(i32, i32, &'static str, Button)>,
}
impl Toolbar {
    pub fn new(desktop: Area, monitor: Area, scale: f32) -> Self {
        use glimt::editor::Tool::*;
        use Button::*;
        let mut x = 50;
        let mut buttons = Vec::new();
        for (width, label, action) in [
            (78, "Record", Record),
            (54, "Crop", Tool(Crop)),
            (48, "Pen", Tool(Pen)),
            (64, "Arrow", Tool(Arrow)),
            (54, "Box", Tool(Rectangle)),
            (58, "Oval", Tool(Ellipse)),
            (50, "Text", Tool(Text)),
            (38, "", Color),
            (47, "", Width),
            (55, "Undo", Undo),
            (44, "", Folder),
            (119, "Save & copy", Save),
            (40, "", Cancel),
        ] {
            buttons.push((x, width, label, action));
            x += width + 3;
        }
        let scale = scale.min((monitor.w - 30) as f32 / (x + 8) as f32);
        let left = monitor.x - desktop.x + (monitor.w - ((x + 8) as f32 * scale) as i32) / 2;
        let top = monitor.y - desktop.y + (14. * scale) as i32;
        Self {
            buttons,
            scale,
            left,
            top,
            hidden: false,
        }
    }
    pub fn bounds(&self) -> Area {
        Area {
            x: self.left - 1,
            y: self.top - 1,
            w: (self.width() as f32 * self.scale).ceil() as i32 + 3,
            h: (96. * self.scale).ceil() as i32 + 3,
        }
    }
    fn width(&self) -> i32 {
        self.buttons
            .last()
            .map(|(x, w, ..)| x + w + 11)
            .unwrap_or_default()
    }
    pub fn hit(&self, p: (i32, i32)) -> Option<Button> {
        let x = (p.0 - self.left) as f32 / self.scale;
        let y = (p.1 - self.top) as f32 / self.scale;
        if self.hidden || !(7.0..49.).contains(&y) {
            return None;
        }
        self.buttons
            .iter()
            .find(|(l, w, ..)| x >= *l as f32 && x < (*l + *w) as f32)
            .map(|v| v.3)
    }
    pub fn draw(&self, dc: HDC, e: &Editor) {
        if self.hidden {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            SetViewportOrgEx(dc, self.left, self.top, null_mut());
            SetBkMode(dc, TRANSPARENT as i32);
            let mut c = Canvas::new(dc, self.scale);
            c.fill((0, 0, self.width(), 56), 13, 0x141820);
            c.logo(12, 14, 28);
            for &(x, w, label, b) in &self.buttons {
                let selected = b == Button::Tool(e.tool);
                let bg = match b {
                    Button::Save => 0x69edc1,
                    Button::Record => 0x382630,
                    _ if selected => 0x224b43,
                    _ => 0x202631,
                };
                let fg = match b {
                    Button::Save => 0x0d2923,
                    Button::Record => 0xff939b,
                    _ if selected => 0x69edc1,
                    _ => 0xeff3fa,
                };
                let bounds = (x, 9, w, 38);
                c.fill(bounds, 8, bg);
                match b {
                    Button::Color => c.fill((x + 9, 18, 20, 20), 10, COLORS[e.color]),
                    Button::Width => c.text(bounds, &format!("{} px", e.width), 13, fg, 600, true),
                    Button::Cancel => c.icon(bounds, "\u{e8bb}", 14, fg),
                    Button::Folder => c.icon(bounds, "\u{e8b7}", 17, fg),
                    _ => c.text(bounds, label, 14, fg, 500, true),
                }
            }
            if !e.dragging() {
                let label = if e.typing {
                    "Type text  ·  Shift + Enter for a new line  ·  Enter to save"
                } else if e.selection.is_some() {
                    "Enter to save  ·  Ctrl + Z to undo  ·  Tab to hide tools"
                } else {
                    "Drag to select  ·  Enter for all displays  ·  Esc to cancel"
                };
                let x = (self.width() - 388) / 2;
                c.fill((x, 64, 388, 30), 9, 0x141820);
                c.text((x, 64, 388, 30), label, 13, 0xd2dce7, 500, true);
            }
            RestoreDC(dc, saved);
        }
    }
}

unsafe fn lettering(dc: HDC, m: &Mark, scale: f32, cursor: bool) {
    let height = ((16 + m.size * 3) as f32 * scale) as i32;
    let font = CreateFontW(
        -height,
        0,
        0,
        0,
        650,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        ANTIALIASED_QUALITY as u32,
        0,
        w!("Segoe UI"),
    );
    let old = SelectObject(dc, font);
    let mut text = m.text.clone();
    if cursor {
        text.push(b'|' as u16);
    }
    let (x, y) = m.start;
    let mut rect = RECT {
        left: x,
        top: y,
        right: x + 30000,
        bottom: y + 30000,
    };
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(
        dc,
        (m.color & 255) << 16 | m.color & 0xff00 | (m.color >> 16) & 255,
    );
    DrawTextW(
        dc,
        text.as_ptr(),
        text.len() as i32,
        &mut rect,
        DT_NOPREFIX | DT_NOCLIP,
    );
    SelectObject(dc, old);
    DeleteObject(font);
}

pub fn marks(dc: HDC, editor: &Editor, scale: f32, preview: bool) {
    unsafe {
        let r = editor.area();
        let saved = SaveDC(dc);
        IntersectClipRect(dc, r.x, r.y, r.x + r.w, r.y + r.h);
        for (i, m) in editor.marks.iter().enumerate() {
            if m.tool == Tool::Text {
                lettering(
                    dc,
                    m,
                    scale,
                    preview && editor.typing && i + 1 == editor.marks.len(),
                );
                continue;
            }
            let mut g = null_mut();
            let mut pen = null_mut();
            if gp::GdipCreateFromHDC(dc, &mut g) != 0 {
                continue;
            }
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
            gp::GdipSetClipRectI(g, r.x, r.y, r.w, r.h, gp::CombineModeReplace);
            gp::GdipCreatePen1(
                0xff000000 | m.color,
                m.size as f32 * scale,
                gp::UnitPixel,
                &mut pen,
            );
            gp::GdipSetPenLineCap197819(pen, gp::LineCapRound, gp::LineCapRound, gp::DashCapRound);
            let a = Area::from_points(m.start, m.end);
            let (x, y) = m.start;
            let (u, v) = m.end;
            match m.tool {
                Tool::Rectangle => {
                    gp::GdipDrawRectangleI(g, pen, a.x, a.y, a.w, a.h);
                }
                Tool::Ellipse => {
                    gp::GdipDrawEllipseI(g, pen, a.x, a.y, a.w, a.h);
                }
                Tool::Arrow => {
                    gp::GdipDrawLineI(g, pen, x, y, u, v);
                    let angle = ((v - y) as f32).atan2((u - x) as f32);
                    let len = (11. + m.size as f32 * 2.) * scale;
                    for dir in [angle - 0.52, angle + 0.52] {
                        gp::GdipDrawLineI(
                            g,
                            pen,
                            u,
                            v,
                            u - (dir.cos() * len) as i32,
                            v - (dir.sin() * len) as i32,
                        );
                    }
                }
                Tool::Pen => {
                    if m.points.len() == 1 {
                        gp::GdipDrawLineI(g, pen, x, y, x + 1, y);
                    } else {
                        let points: Vec<_> = m
                            .points
                            .iter()
                            .map(|&(x, y)| gp::Point { X: x, Y: y })
                            .collect();
                        gp::GdipDrawLinesI(g, pen, points.as_ptr(), points.len() as i32);
                    }
                }
                _ => {}
            }
            gp::GdipDeletePen(pen);
            gp::GdipDeleteGraphics(g);
        }
        RestoreDC(dc, saved);
    }
}
