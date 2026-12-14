use super::{Action, App, Phase};
use glimt::screen::{wide, Target};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Gdi::*, GdiPlus as gp},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

type Box2d = (i32, i32, i32, i32);
const BG: u32 = 0x141820;
const PANEL: u32 = 0x202631;
const SURFACE: u32 = 0x2d3643;
const HOVER: u32 = 0x394554;
const TEXT: u32 = 0xf5f7fb;
const SOFT: u32 = 0xb1bdce;
const MINT: u32 = 0x69edc1;
const TINT: u32 = 0x1e403d;
const INK: u32 = 0x0d2923;
const RED: u32 = 0xff787f;
const fn rgb(c: u32) -> u32 {
    (c & 255) << 16 | c & 0xff00 | (c >> 16) & 255
}

pub struct Hit {
    pub action: Action,
    bounds: Box2d,
}
impl Hit {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        let (l, t, w, h) = self.bounds;
        x >= l && x < l + w && y >= t && y < t + h
    }
}

pub(crate) struct Canvas {
    dc: HDC,
    s: f32,
    hover: Option<Action>,
    focus: Option<Action>,
    hits: Vec<Hit>,
}
impl Canvas {
    pub fn new(dc: HDC, s: f32) -> Self {
        Self {
            dc,
            s,
            focus: None,
            hover: None,
            hits: Vec::new(),
        }
    }
    pub fn logo(&self, x: i32, y: i32, size: i32) {
        unsafe {
            let d = self.px(size);
            let image = LoadImageW(
                GetModuleHandleW(std::ptr::null()),
                std::ptr::without_provenance(101),
                IMAGE_ICON,
                d,
                d,
                LR_DEFAULTCOLOR,
            );
            if !image.is_null() {
                DrawIconEx(
                    self.dc,
                    self.px(x),
                    self.px(y),
                    image,
                    d,
                    d,
                    0,
                    std::ptr::null_mut(),
                    DI_NORMAL,
                );
                DestroyIcon(image);
            }
        }
    }
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.s).round() as i32
    }
    fn rect(&self, (x, y, w, h): Box2d) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    pub fn fill(&self, b: Box2d, r: i32, color: u32) {
        let a = self.rect(b);
        unsafe {
            if r == 0 {
                let brush = GetStockObject(DC_BRUSH);
                SetDCBrushColor(self.dc, rgb(color));
                FillRect(self.dc, &a, brush);
                return;
            }
            let mut g = std::ptr::null_mut();
            let mut path = std::ptr::null_mut();
            let mut brush = std::ptr::null_mut();
            if gp::GdipCreateFromHDC(self.dc, &mut g) != 0 {
                return;
            }
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
            gp::GdipCreatePath(gp::FillModeAlternate, &mut path);
            let d = self.px(r * 2).min(a.right - a.left).min(a.bottom - a.top);
            for (x, y, angle) in [
                (a.left, a.top, 180.),
                (a.right - d, a.top, 270.),
                (a.right - d, a.bottom - d, 0.),
                (a.left, a.bottom - d, 90.),
            ] {
                gp::GdipAddPathArcI(path, x, y, d, d, angle, 90.);
            }
            gp::GdipClosePathFigure(path);
            gp::GdipCreateSolidFill(0xff000000 | color, &mut brush);
            gp::GdipFillPath(g, brush.cast(), path);
            gp::GdipDeleteBrush(brush.cast());
            gp::GdipDeletePath(path);
            gp::GdipDeleteGraphics(g);
        }
    }
    // Render outlines at the monitor's fractional scale without LCD subpixel fringes.
    unsafe fn draw_label(&self, b: Box2d, t: &str, color: u32, center: bool) -> bool {
        use std::ptr::null_mut;
        let mut font = null_mut();
        let mut graphics = null_mut();
        let mut format = null_mut();
        let mut brush = null_mut();
        let (x, y, w, h) = b;
        let rect = gp::RectF {
            X: x as f32 * self.s,
            Y: y as f32 * self.s,
            Width: w as f32 * self.s,
            Height: h as f32 * self.s,
        };
        let success = gp::GdipCreateFontFromDC(self.dc, &mut font) == 0
            && gp::GdipCreateFromHDC(self.dc, &mut graphics) == 0
            && gp::GdipSetTextRenderingHint(graphics, gp::TextRenderingHintAntiAlias) == 0
            && gp::GdipCreateStringFormat(gp::StringFormatFlagsNoWrap, 0, &mut format) == 0
            && gp::GdipSetStringFormatLineAlign(format, gp::StringAlignmentCenter) == 0
            && (!center || gp::GdipSetStringFormatAlign(format, gp::StringAlignmentCenter) == 0)
            && gp::GdipSetStringFormatTrimming(format, gp::StringTrimmingEllipsisCharacter) == 0
            && gp::GdipCreateSolidFill(0xff000000 | color, &mut brush) == 0
            && gp::GdipDrawString(
                graphics,
                wide(t).as_ptr(),
                -1,
                font,
                &rect,
                format,
                brush.cast(),
            ) == 0;
        if !brush.is_null() {
            gp::GdipDeleteBrush(brush.cast());
        }
        if !format.is_null() {
            gp::GdipDeleteStringFormat(format);
        }
        if !graphics.is_null() {
            gp::GdipDeleteGraphics(graphics);
        }
        if !font.is_null() {
            gp::GdipDeleteFont(font);
        }
        success
    }
    pub fn text(&self, b: Box2d, t: &str, size: i32, color: u32, weight: i32, center: bool) {
        unsafe {
            let face = if weight == 0 {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe UI")
            };
            let font = CreateFontW(
                -self.px(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                face,
            );
            let old = SelectObject(self.dc, font);
            if weight == 0 || !self.draw_label(b, t, color, center) {
                SetTextColor(self.dc, rgb(color));
                let flags = DT_SINGLELINE
                    | DT_VCENTER
                    | DT_NOPREFIX
                    | DT_END_ELLIPSIS
                    | if center { DT_CENTER } else { DT_LEFT };
                DrawTextW(self.dc, wide(t).as_ptr(), -1, &mut self.rect(b), flags);
            }
            SelectObject(self.dc, old);
            DeleteObject(font);
        }
    }
    pub fn icon(&self, b: Box2d, t: &str, size: i32, color: u32) {
        self.text(b, t, size, color, 0, true);
    }
    fn button(&mut self, a: Action, b: Box2d, color: u32) {
        self.hits.push(Hit {
            action: a,
            bounds: b,
        });
        let (x, y, w, h) = b;
        if self.focus == Some(a) {
            self.fill((x - 2, y - 2, w + 4, h + 4), 11, TEXT);
        }
        let c = if self.hover == Some(a) {
            match color {
                MINT => 0x91f6d5,
                TINT => 0x275550,
                RED => 0xffa4aa,
                _ => HOVER,
            }
        } else {
            color
        };
        self.fill(b, 9, c);
    }
    fn header(&mut self, shortcut: &str) {
        self.logo(20, 18, 28);
        self.text((58, 12, 100, 38), "Glimt", 22, TEXT, 700, false);
        self.fill((188, 19, 126, 26), 6, PANEL);
        self.text((188, 19, 126, 26), shortcut, 13, SOFT, 600, true);
        for (x, a, glyph) in [
            (332, Action::Hide, "\u{e921}"),
            (370, Action::Close, "\u{e8bb}"),
        ] {
            self.button(a, (x, 15, 34, 32), BG);
            self.icon((x, 15, 34, 32), glyph, 13, SOFT);
        }
    }
    fn ready(&mut self, app: &App) {
        let video = app.video;
        self.fill((20, 64, 380, 48), 12, PANEL);
        for (x, a, glyph, title, active) in [
            (24, Action::Photo, "\u{e722}", "Screenshot", !video),
            (212, Action::Video, "\u{e714}", "Recording", video),
        ] {
            self.button(a, (x, 68, 184, 40), if active { SURFACE } else { PANEL });
            self.icon(
                (x + 22, 68, 32, 40),
                glyph,
                18,
                if active { MINT } else { SOFT },
            );
            self.text(
                (x + 60, 68, 122, 40),
                title,
                15,
                if active { TEXT } else { SOFT },
                600,
                false,
            );
        }
        self.text(
            (21, 124, 360, 25),
            if video { "Record from" } else { "Source" },
            14,
            SOFT,
            600,
            false,
        );
        self.button(Action::Source, (20, 155, 380, 48), PANEL);
        let glyph = match app.source.0 {
            Target::Region(_) => "\u{e7a8}",
            Target::Window { .. } => "\u{e737}",
            _ => "\u{e7f4}",
        };
        if let Target::Monitor(_) = app.source.0 {
            let desktop = glimt::screen::Area::desktop();
            let scale = (38.0 / desktop.w as f32).min(26.0 / desktop.h as f32);
            for (display, _) in glimt::screen::monitors() {
                if let Ok(r) = display.bounds() {
                    let x = 46.0 + (r.x - desktop.x - desktop.w / 2) as f32 * scale;
                    let y = 179.0 + (r.y - desktop.y - desktop.h / 2) as f32 * scale;
                    let w = (r.w as f32 * scale).round() as i32;
                    let h = (r.h as f32 * scale).round() as i32;
                    self.fill(
                        (
                            x.round() as i32,
                            y.round() as i32,
                            (w - 2).max(2),
                            (h - 1).max(2),
                        ),
                        2,
                        if display == app.source.0 {
                            MINT
                        } else {
                            0x556172
                        },
                    );
                }
            }
        } else {
            self.icon((28, 155, 36, 48), glyph, 18, SOFT);
        }
        self.text((70, 155, 282, 48), &app.source.1, 15, TEXT, 500, false);
        self.icon((354, 155, 40, 48), "\u{e70d}", 13, SOFT);
        if video {
            for (x, a, glyph, title, on) in [
                (20, Action::Mic, "\u{e720}", "Microphone", app.sound.mic),
                (
                    215,
                    Action::System,
                    "\u{e767}",
                    "System audio",
                    app.sound.desktop,
                ),
            ] {
                let c = if on { MINT } else { SOFT };
                self.button(a, (x, 216, 185, 46), if on { TINT } else { PANEL });
                self.icon((x + 7, 216, 34, 46), glyph, 17, c);
                self.text(
                    (x + 37, 216, 102, 46),
                    title,
                    14,
                    if on { TEXT } else { SOFT },
                    500,
                    false,
                );
                self.fill((x + 139, 230, 33, 18), 9, if on { MINT } else { 0x556172 });
                self.fill(
                    (x + if on { 156 } else { 142 }, 233, 12, 12),
                    6,
                    if on { INK } else { TEXT },
                );
            }
            self.text((22, 276, 106, 40), "Frame rate", 15, TEXT, 500, false);
            for (x, rate) in [132, 224, 316]
                .into_iter()
                .zip(glimt::record::FrameRate::ALL)
            {
                let active = app.rate == rate;
                let b = (x, 276, 84, 40);
                self.button(Action::Rate(rate), b, if active { MINT } else { PANEL });
                self.text(
                    b,
                    &format!("{} FPS", rate.fps()),
                    14,
                    if active { INK } else { SOFT },
                    600,
                    true,
                );
            }
            use glimt::quality::Quality;
            self.text((22, 330, 106, 40), "Quality", 15, TEXT, 500, false);
            for (x, q, title) in [
                (132, Quality::Light, "Light"),
                (224, Quality::Balanced, "Balanced"),
                (316, Quality::High, "High"),
            ] {
                let b = (x, 330, 84, 40);
                let active = q == app.quality;
                self.button(Action::Quality(q), b, if active { MINT } else { PANEL });
                self.text(b, title, 14, if active { INK } else { SOFT }, 600, true);
            }
            self.text(
                (20, 374, 380, 26),
                match app.quality {
                    Quality::Light => "Up to 1080p  ·  Lower load and smaller files",
                    Quality::Balanced => "Full resolution  ·  Limited bitrate",
                    Quality::High => "Full resolution  ·  Highest detail, large files",
                },
                13,
                SOFT,
                400,
                true,
            );
        }
        let mut y = if video { 410 } else { 216 };
        self.button(Action::Folder, (20, y, 380, 42), PANEL);
        self.icon((28, y, 36, 42), "\u{e8b7}", 17, SOFT);
        self.text((70, y, 64, 42), "Save to", 14, SOFT, 600, false);
        let folder = app
            .folder
            .as_deref()
            .map(|p| p.to_string_lossy())
            .unwrap_or(if video {
                "Videos\\Glimt".into()
            } else {
                "Pictures\\Glimt".into()
            });
        self.text((135, y, 216, 42), &folder, 14, TEXT, 400, false);
        self.icon((354, y, 40, 42), "\u{e70d}", 13, SOFT);
        y = if video { 468 } else { 266 };
        self.button(Action::Start, (20, y, 380, 48), MINT);
        if video {
            self.fill((137, y + 17, 14, 14), 7, INK);
        } else {
            self.icon((120, y, 32, 48), "\u{e722}", 19, INK);
        }
        self.text(
            (if video { 162 } else { 158 }, y, 230, 48),
            if video {
                "Start recording"
            } else {
                "Take screenshot"
            },
            16,
            INK,
            650,
            false,
        );
        if app.image.is_some() {
            self.text((22, y + 52, 256, 32), &app.status, 13, SOFT, 400, false);
            self.button(Action::Reveal, (294, y + 53, 106, 32), BG);
            self.text((294, y + 53, 106, 32), "Show file  ↗", 13, MINT, 600, true);
        } else {
            let note = if video {
                "Stop in game with Ctrl + Shift + F10"
            } else {
                "PNG  ·  Save and copy to clipboard"
            };
            self.text((15, y + 51, 390, 34), note, 13, SOFT, 400, true);
        }
    }
    fn review(&mut self, app: &App) {
        let Some(r) = &app.review else {
            return;
        };
        self.text((20, 61, 380, 32), "Recording saved", 20, TEXT, 600, false);
        self.text(
            (20, 94, 388, 24),
            if r.selected == Action::Av1 {
                "AV1 playback requires a compatible player."
            } else {
                "Choose a size limit, then H.264 or AV1."
            },
            14,
            SOFT,
            400,
            false,
        );
        for (i, limit) in glimt::plan::SizeLimit::ALL.into_iter().enumerate() {
            let bounds = (20 + 77 * i as i32, 127, 72, 38);
            let active = r.limit == limit;
            self.button(
                Action::Limit(limit),
                bounds,
                if active { MINT } else { PANEL },
            );
            self.text(
                bounds,
                &format!("{} MB", limit.mb()),
                13,
                if active { INK } else { TEXT },
                600,
                true,
            );
        }
        let cap = format!("≤ {} MB", r.limit.mb());
        for (i, (a, title, sub)) in [
            (Action::Original, "Original", "Full size"),
            (Action::Discord, "H.264", cap.as_str()),
            (Action::Av1, "AV1", cap.as_str()),
            (Action::Gif, "GIF", "No audio"),
        ]
        .iter()
        .enumerate()
        {
            let x = 20 + i as i32 * 97;
            let selected = r.selected == *a;
            self.button(*a, (x, 183, 89, 72), if selected { TINT } else { PANEL });
            self.text(
                (x, 191, 89, 26),
                title,
                16,
                if selected { MINT } else { TEXT },
                650,
                true,
            );
            self.text((x, 218, 89, 25), sub, 13, SOFT, 400, true);
        }
        let path = r.path();
        let size = path
            .metadata()
            .map(|m| format!("{:.2} MB", m.len() as f64 / 1e6))
            .unwrap_or_else(|_| "File missing".into());
        self.text(
            (20, 260, 275, 32),
            &path.file_name().unwrap_or_default().to_string_lossy(),
            13,
            SOFT,
            400,
            false,
        );
        self.text((296, 260, 104, 32), &size, 14, TEXT, 600, true);
        self.button(Action::Copy, (20, 299, 230, 46), MINT);
        self.text(
            (20, 299, 230, 46),
            if app.status == "Copied" {
                "Copied ✓"
            } else {
                "Copy file"
            },
            15,
            INK,
            650,
            true,
        );
        self.button(Action::Reveal, (260, 299, 140, 46), PANEL);
        self.text((260, 299, 140, 46), "Show file  ↗", 15, TEXT, 600, true);
        self.button(Action::New, (90, 353, 240, 34), BG);
        self.text((90, 353, 240, 34), "New recording", 14, SOFT, 600, true);
        if app.status == "Already fits" {
            self.text((16, 354, 96, 32), &app.status, 12, MINT, 500, false);
        }
    }
    fn render(&mut self, app: &App) {
        let (w, h) = app.size();
        self.fill((0, 0, w, h), 0, BG);
        if let Phase::Recording(_, time) = &app.phase {
            let label = time
                .map(|t| {
                    let s = t.elapsed().as_secs();
                    format!("{:02}:{:02}", s / 60, s % 60)
                })
                .unwrap_or_else(|| "Starting".into());
            self.fill((16, 21, 12, 12), 6, RED);
            self.text((39, 0, 80, 54), &label, 16, TEXT, 600, false);
            self.button(Action::Stop, (110, 8, 218, 38), RED);
            self.fill((124, 22, 10, 10), 2, 0x391317);
            self.text(
                (139, 8, 182, 38),
                if app.win.stop_key {
                    "Stop  ·  Ctrl + Shift + F10"
                } else {
                    match app.win.shortcut {
                        "System tray" => "Stop",
                        "Print Screen" => "Stop  ·  Print Screen",
                        _ => "Stop  ·  Ctrl + Shift + F9",
                    }
                },
                14,
                0x391317,
                650,
                true,
            );
            return;
        }
        self.header(app.win.shortcut);
        match &app.phase {
            Phase::Ready => self.ready(app),
            Phase::Review => self.review(app),
            Phase::Busy(label) => {
                self.text((10, 74, 400, 36), label, 18, TEXT, 600, true);
                self.text(
                    (10, 112, 400, 25),
                    "Your original stays saved",
                    14,
                    SOFT,
                    400,
                    true,
                );
            }
            Phase::Recording(..) => {}
        }
    }
}

impl App {
    pub fn paint(&mut self) {
        unsafe {
            let s = self.win.scale();
            let (w, h) = self.size();
            let output = GetDC(self.win.handle);
            let dc = CreateCompatibleDC(output);
            let mut canvas = Canvas::new(dc, s);
            canvas.focus = self.focus;
            canvas.hover = self.hover;
            let (w, h) = (canvas.px(w), canvas.px(h));
            let bitmap = CreateCompatibleBitmap(output, w, h);
            let old = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, GetStockObject(NULL_PEN));
            canvas.render(self);
            self.hits = canvas.hits;
            BitBlt(output, 0, 0, w, h, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(self.win.handle, output);
        }
    }
}
