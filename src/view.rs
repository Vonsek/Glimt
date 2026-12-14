//! Paints the control panel with GDI+: one antialiased pass into an off-screen bitmap per frame.
use super::{Action, App, Phase};
use glimt::{
    encode::Codec,
    plan::SizeLimit,
    quality::Quality,
    record::FrameRate,
    screen::{wide, Target},
};
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::{
    Graphics::{Gdi::*, GdiPlus as gp},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

pub const WIDTH: i32 = 400;

// Palette (0xRRGGBB).
const BG: u32 = 0x101216;
const CARD: u32 = 0x181b21;
const RAISED: u32 = 0x22262e;
const HOVER: u32 = 0x2a2f39;
const LINE: u32 = 0x2b3039;
const TEXT: u32 = 0xf3f5f8;
const MUTED: u32 = 0x9aa3b2;
const FAINT: u32 = 0x626b7a;
const ACCENT: u32 = 0x5ee9c4;
const ACCENT_HOVER: u32 = 0x86f2d6;
const ON_ACCENT: u32 = 0x07221b;
const ACCENT_TINT: u32 = 0x173a33;
const RED: u32 = 0xff4f5e;
const RED_HOVER: u32 = 0xff7480;

type Box2d = (i32, i32, i32, i32);
type RowPainter<'a> = Box<dyn Fn(&mut Painter, Box2d) + 'a>;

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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Text,
    Icons,
}

/// Owns the GDI+ objects for one frame.
struct Painter {
    g: *mut gp::GpGraphics,
    s: f32,
    fonts: HashMap<(Face, u32, i32), *mut gp::GpFont>,
    families: HashMap<Face, *mut gp::GpFontFamily>,
    hover: Option<Action>,
    focus: Option<Action>,
    pressed: Option<Action>,
    hits: Vec<Hit>,
}

const fn argb(c: u32) -> u32 {
    0xff00_0000 | c
}

fn family(names: &[&str]) -> *mut gp::GpFontFamily {
    for name in names {
        let mut f = null_mut();
        unsafe {
            if gp::GdipCreateFontFamilyFromName(wide(name).as_ptr(), null_mut(), &mut f) == 0 {
                return f;
            }
        }
    }
    null_mut()
}

impl Painter {
    fn new(dc: HDC, s: f32) -> Option<Self> {
        let mut g = null_mut();
        unsafe {
            if gp::GdipCreateFromHDC(dc, &mut g) != 0 {
                return None;
            }
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
            gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHalf);
            gp::GdipSetTextRenderingHint(g, gp::TextRenderingHintAntiAliasGridFit);
        }
        let mut families = HashMap::new();
        families.insert(
            Face::Text,
            family(&["Segoe UI Variable Text", "Segoe UI", "Tahoma", "Arial"]),
        );
        families.insert(
            Face::Icons,
            family(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]),
        );
        Some(Self {
            g,
            s,
            fonts: HashMap::new(),
            families,
            hover: None,
            focus: None,
            pressed: None,
            hits: Vec::new(),
        })
    }
    fn px(&self, v: i32) -> f32 {
        v as f32 * self.s
    }
    fn font(&mut self, face: Face, size: f32, bold: bool) -> *mut gp::GpFont {
        let style = if bold { gp::FontStyleBold } else { 0 };
        let key = (face, (size * 100.) as u32, style);
        if let Some(f) = self.fonts.get(&key) {
            return *f;
        }
        let family = self.families[&face];
        let mut font = null_mut();
        if !family.is_null() {
            unsafe {
                gp::GdipCreateFont(family, size * self.s, style, gp::UnitPixel, &mut font);
            }
        }
        self.fonts.insert(key, font);
        font
    }
    fn rounded(&self, (x, y, w, h): Box2d, r: f32) -> *mut gp::GpPath {
        let mut path = null_mut();
        let (x, y, w, h) = (self.px(x), self.px(y), self.px(w), self.px(h));
        let d = (r * 2. * self.s).min(w).min(h);
        unsafe {
            gp::GdipCreatePath(gp::FillModeAlternate, &mut path);
            if d <= 0. {
                gp::GdipAddPathArc(path, x, y, 0., 0., 180., 90.);
            }
            gp::GdipAddPathArc(path, x, y, d, d, 180., 90.);
            gp::GdipAddPathArc(path, x + w - d, y, d, d, 270., 90.);
            gp::GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0., 90.);
            gp::GdipAddPathArc(path, x, y + h - d, d, d, 90., 90.);
            gp::GdipClosePathFigure(path);
        }
        path
    }
    fn fill(&self, b: Box2d, r: f32, color: u32) {
        unsafe {
            let mut brush = null_mut();
            gp::GdipCreateSolidFill(argb(color), &mut brush);
            if r <= 0. {
                gp::GdipFillRectangle(
                    self.g,
                    brush.cast(),
                    self.px(b.0),
                    self.px(b.1),
                    self.px(b.2),
                    self.px(b.3),
                );
            } else {
                let path = self.rounded(b, r);
                gp::GdipFillPath(self.g, brush.cast(), path);
                gp::GdipDeletePath(path);
            }
            gp::GdipDeleteBrush(brush.cast());
        }
    }
    fn outline(&self, b: Box2d, r: f32, color: u32, width: f32) {
        unsafe {
            let mut pen = null_mut();
            gp::GdipCreatePen1(argb(color), width * self.s, gp::UnitPixel, &mut pen);
            let path = self.rounded(b, r);
            gp::GdipDrawPath(self.g, pen, path);
            gp::GdipDeletePath(path);
            gp::GdipDeletePen(pen);
        }
    }
    fn circle(&self, cx: f32, cy: f32, r: f32, color: u32) {
        unsafe {
            let mut brush = null_mut();
            gp::GdipCreateSolidFill(argb(color), &mut brush);
            gp::GdipFillEllipse(
                self.g,
                brush.cast(),
                (cx - r) * self.s,
                (cy - r) * self.s,
                r * 2. * self.s,
                r * 2. * self.s,
            );
            gp::GdipDeleteBrush(brush.cast());
        }
    }
    fn arc(&self, (x, y, w, h): Box2d, start: f32, sweep: f32, color: u32, width: f32) {
        unsafe {
            let mut pen = null_mut();
            gp::GdipCreatePen1(argb(color), width * self.s, gp::UnitPixel, &mut pen);
            gp::GdipSetPenStartCap(pen, gp::LineCapRound);
            gp::GdipSetPenEndCap(pen, gp::LineCapRound);
            gp::GdipDrawArc(
                self.g,
                pen,
                self.px(x),
                self.px(y),
                self.px(w),
                self.px(h),
                start,
                sweep,
            );
            gp::GdipDeletePen(pen);
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        face: Face,
        b: Box2d,
        t: &str,
        size: f32,
        color: u32,
        bold: bool,
        align: i32,
    ) {
        let font = self.font(face, size, bold);
        if font.is_null() {
            return;
        }
        unsafe {
            let mut format = null_mut();
            gp::GdipCreateStringFormat(gp::StringFormatFlagsNoWrap, 0, &mut format);
            gp::GdipSetStringFormatLineAlign(format, gp::StringAlignmentCenter);
            gp::GdipSetStringFormatAlign(format, align);
            gp::GdipSetStringFormatTrimming(format, gp::StringTrimmingEllipsisCharacter);
            let mut brush = null_mut();
            gp::GdipCreateSolidFill(argb(color), &mut brush);
            let rect = gp::RectF {
                X: self.px(b.0),
                Y: self.px(b.1),
                Width: self.px(b.2),
                Height: self.px(b.3),
            };
            gp::GdipDrawString(
                self.g,
                wide(t).as_ptr(),
                -1,
                font,
                &rect,
                format,
                brush.cast(),
            );
            gp::GdipDeleteBrush(brush.cast());
            gp::GdipDeleteStringFormat(format);
        }
    }
    fn text(&mut self, b: Box2d, t: &str, size: f32, color: u32, bold: bool) {
        self.draw(Face::Text, b, t, size, color, bold, gp::StringAlignmentNear);
    }
    fn centered(&mut self, b: Box2d, t: &str, size: f32, color: u32, bold: bool) {
        self.draw(
            Face::Text,
            b,
            t,
            size,
            color,
            bold,
            gp::StringAlignmentCenter,
        );
    }
    fn right(&mut self, b: Box2d, t: &str, size: f32, color: u32, bold: bool) {
        self.draw(Face::Text, b, t, size, color, bold, gp::StringAlignmentFar);
    }
    fn icon(&mut self, b: Box2d, glyph: &str, size: f32, color: u32) {
        self.draw(
            Face::Icons,
            b,
            glyph,
            size,
            color,
            false,
            gp::StringAlignmentCenter,
        );
    }
    fn logo(&self, x: i32, y: i32, size: i32, dc: HDC) {
        unsafe {
            let d = self.px(size).round() as i32;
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
                    dc,
                    self.px(x).round() as i32,
                    self.px(y).round() as i32,
                    image,
                    d,
                    d,
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
                DestroyIcon(image);
            }
        }
    }
    /// Registers a clickable area and returns whether the pointer is over it.
    fn hit(&mut self, action: Action, b: Box2d) -> bool {
        self.hits.push(Hit { action, bounds: b });
        if self.focus == Some(action) {
            self.outline((b.0 - 3, b.1 - 3, b.2 + 6, b.3 + 6), 12., ACCENT, 2.);
        }
        self.hover == Some(action)
    }
    fn button(&mut self, action: Action, b: Box2d, r: f32, color: u32, hover: u32) {
        let over = self.hit(action, b);
        let pressed = over && self.pressed == Some(action);
        let b = if pressed {
            (b.0 + 1, b.1 + 1, b.2 - 2, b.3 - 2)
        } else {
            b
        };
        self.fill(b, r, if over { hover } else { color });
    }
    fn segmented<T: Copy + PartialEq>(
        &mut self,
        b: Box2d,
        items: &[(T, Action, String, bool)],
        selected: T,
    ) {
        let (x, y, w, h) = b;
        self.fill(b, 9., BG);
        let n = items.len().max(1) as i32;
        let each = (w - 6) / n;
        for (i, (value, action, label, enabled)) in items.iter().enumerate() {
            let cell = (x + 3 + each * i as i32, y + 3, each, h - 6);
            let active = *value == selected;
            if *enabled {
                let over = self.hit(*action, cell);
                if active {
                    self.fill(cell, 7., RAISED);
                    self.outline(cell, 7., LINE, 1.);
                } else if over {
                    self.fill(cell, 7., CARD);
                }
            }
            let color = if !enabled {
                FAINT
            } else if active {
                TEXT
            } else {
                MUTED
            };
            self.centered(cell, label, 12.5, color, active);
        }
    }
    fn switch(&self, x: i32, y: i32, on: bool) {
        self.fill((x, y, 34, 20), 10., if on { ACCENT } else { LINE });
        let knob = if on { x + 24 } else { x + 10 };
        self.circle(
            knob as f32,
            y as f32 + 10.,
            7.,
            if on { ON_ACCENT } else { MUTED },
        );
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts.values() {
                if !font.is_null() {
                    gp::GdipDeleteFont(*font);
                }
            }
            for f in self.families.values() {
                if !f.is_null() {
                    gp::GdipDeleteFontFamily(*f);
                }
            }
            gp::GdipDeleteGraphics(self.g);
        }
    }
}

fn split_label(label: &str) -> (&str, &str) {
    label.split_once("  ·  ").unwrap_or((label, ""))
}

fn header(p: &mut Painter, dc: HDC, app: &App) {
    p.logo(20, 18, 24, dc);
    p.text((52, 14, 120, 32), "Glimt", 17., TEXT, true);
    let chip = app.win.shortcut;
    if chip != "System tray" {
        p.fill((216, 19, 116, 22), 6., CARD);
        p.centered((216, 19, 116, 22), chip, 11.5, MUTED, false);
    }
    for (x, action, glyph) in [
        (340, Action::Hide, "\u{e921}"),
        (366, Action::Close, "\u{e8bb}"),
    ] {
        let over = p.hit(action, (x, 16, 26, 28));
        if over {
            p.fill(
                (x, 16, 26, 28),
                6.,
                if action == Action::Close { RED } else { RAISED },
            );
        }
        p.icon((x, 16, 26, 28), glyph, 10., if over { TEXT } else { MUTED });
    }
}

fn tabs(p: &mut Painter, video: bool) {
    p.fill((20, 60, 360, 42), 11., CARD);
    for (i, (action, glyph, title, active)) in [
        (Action::Photo, "\u{e722}", "Screenshot", !video),
        (Action::Video, "\u{e714}", "Record", video),
    ]
    .into_iter()
    .enumerate()
    {
        let b = (24 + 178 * i as i32, 64, 174, 34);
        let over = p.hit(action, b);
        if active {
            p.fill(b, 8., RAISED);
        } else if over {
            p.fill(b, 8., HOVER);
        }
        let color = if active { TEXT } else { MUTED };
        p.icon(
            (b.0 + 42, b.1, 24, b.3),
            glyph,
            14.,
            if active { ACCENT } else { MUTED },
        );
        p.text((b.0 + 70, b.1, 100, b.3), title, 13., color, active);
    }
}

fn source(p: &mut Painter, app: &App, y: i32) {
    let b = (20, y, 360, 60);
    p.button(Action::Source, b, 12., CARD, HOVER);
    let (title, detail) = split_label(&app.source.1);
    if let Target::Monitor(_) | Target::Desktop = app.source.0 {
        // Miniature of the display layout with the selected screen highlighted.
        let desktop = glimt::screen::Area::desktop();
        let scale = (40.0 / desktop.w.max(1) as f32).min(28.0 / desktop.h.max(1) as f32);
        for (display, _) in glimt::screen::monitors() {
            if let Ok(r) = display.bounds() {
                let x = 46.0 + (r.x - desktop.x - desktop.w / 2) as f32 * scale;
                let yy = y as f32 + 30.0 + (r.y - desktop.y - desktop.h / 2) as f32 * scale;
                let w = (r.w as f32 * scale).round() as i32;
                let h = (r.h as f32 * scale).round() as i32;
                let on = display == app.source.0 || app.source.0 == Target::Desktop;
                p.fill(
                    (
                        x.round() as i32,
                        yy.round() as i32,
                        (w - 2).max(3),
                        (h - 2).max(3),
                    ),
                    2.,
                    if on { ACCENT } else { FAINT },
                );
            }
        }
    } else {
        let glyph = match app.source.0 {
            Target::Region(_) => "\u{f407}",
            _ => "\u{e737}",
        };
        p.fill((26, y + 12, 40, 36), 8., RAISED);
        p.icon((26, y + 12, 40, 36), glyph, 16., ACCENT);
    }
    let label = if app.video { "Record" } else { "Capture" };
    p.text(
        (80, y + 9, 250, 20),
        &format!("{label} · {title}"),
        13.,
        TEXT,
        true,
    );
    p.text((80, y + 30, 250, 20), detail, 11.5, MUTED, false);
    p.icon((340, y, 30, 60), "\u{e70d}", 10., MUTED);
}

fn folder_row(p: &mut Painter, app: &App, y: i32) {
    let b = (20, y, 360, 40);
    p.button(Action::Folder, b, 10., CARD, HOVER);
    p.icon((28, y, 30, 40), "\u{e8b7}", 13., MUTED);
    p.text((62, y, 70, 40), "Save to", 12., MUTED, false);
    let folder = app
        .folder
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            if app.video {
                "Videos\\Glimt".into()
            } else {
                "Pictures\\Glimt".into()
            }
        });
    p.right((130, y, 216, 40), &folder, 12., TEXT, false);
    p.icon((346, y, 28, 40), "\u{e76c}", 9., MUTED);
}

fn ready(p: &mut Painter, app: &App) {
    tabs(p, app.video);
    source(p, app, 114);
    let mut y = 186;
    if app.video {
        for (i, (action, glyph, title, on)) in [
            (Action::Mic, "\u{e720}", "Microphone", app.sound.mic),
            (
                Action::System,
                "\u{e767}",
                "System audio",
                app.sound.desktop,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let b = (20 + 184 * i as i32, y, 176, 46);
            p.button(action, b, 10., if on { ACCENT_TINT } else { CARD }, HOVER);
            p.icon(
                (b.0 + 8, y, 28, 46),
                glyph,
                14.,
                if on { ACCENT } else { MUTED },
            );
            p.text(
                (b.0 + 38, y, 96, 46),
                title,
                12.5,
                if on { TEXT } else { MUTED },
                false,
            );
            p.switch(b.0 + 132, y + 13, on);
        }
        y += 58;
        p.fill((20, y, 360, 150), 12., CARD);
        let rows: [(&str, RowPainter); 3] = [
            (
                "Quality",
                Box::new(|p: &mut Painter, b| {
                    let items: Vec<_> = Quality::ALL
                        .iter()
                        .map(|q| (*q, Action::Quality(*q), q.label().to_owned(), true))
                        .collect();
                    p.segmented(b, &items, app.quality);
                }),
            ),
            (
                "Frame rate",
                Box::new(|p: &mut Painter, b| {
                    let items: Vec<_> = FrameRate::ALL
                        .iter()
                        .map(|r| (*r, Action::Rate(*r), format!("{} fps", r.fps()), true))
                        .collect();
                    p.segmented(b, &items, app.rate);
                }),
            ),
            (
                "Format",
                Box::new(|p: &mut Painter, b| {
                    let items: Vec<_> = Codec::ALL
                        .iter()
                        .map(|c| {
                            (
                                *c,
                                Action::Codec(*c),
                                c.label().to_owned(),
                                app.supports(*c),
                            )
                        })
                        .collect();
                    p.segmented(b, &items, app.codec());
                }),
            ),
        ];
        for (i, (label, draw)) in rows.iter().enumerate() {
            let ry = y + 10 + i as i32 * 44;
            p.text((34, ry, 100, 36), label, 12.5, MUTED, false);
            draw(p, (136, ry, 234, 36));
        }
        y += 158;
        p.centered((20, y, 360, 20), &app.encoder_note(), 11., FAINT, false);
        y += 28;
    } else {
        y += 2;
    }
    folder_row(p, app, y);
    y += 52;
    let start = (20, y, 360, 52);
    if app.video {
        p.button(Action::Start, start, 12., RED, RED_HOVER);
        p.circle(132., y as f32 + 26., 7., 0xffffff);
        p.text((150, y, 200, 52), "Start recording", 14.5, 0xffffff, true);
    } else {
        p.button(Action::Start, start, 12., ACCENT, ACCENT_HOVER);
        p.icon((112, y, 30, 52), "\u{e722}", 16., ON_ACCENT);
        p.text((146, y, 200, 52), "Take screenshot", 14.5, ON_ACCENT, true);
    }
    y += 60;
    if let (Some(_), false) = (&app.image, app.video) {
        p.text((24, y, 220, 28), &app.status, 12., ACCENT, false);
        let b = (270, y, 110, 28);
        let over = p.hit(Action::Reveal, b);
        p.right(
            b,
            "Show file  \u{2197}",
            12.,
            if over { TEXT } else { MUTED },
            true,
        );
    } else {
        let note = if app.video {
            format!("Stop with {} or Ctrl + Shift + F10", app.stop_hint())
        } else if app.win.shortcut == "System tray" {
            "Crop, mark up, save and copy".to_owned()
        } else {
            format!("Press {} anywhere to snip and mark up", app.win.shortcut)
        };
        p.centered((20, y, 360, 28), &note, 11.5, FAINT, false);
    }
}

fn review(p: &mut Painter, app: &App) {
    let Some(r) = &app.review else {
        return;
    };
    p.fill((20, 62, 360, 74), 12., CARD);
    p.circle(48., 99., 14., ACCENT_TINT);
    p.icon((34, 85, 28, 28), "\u{e73e}", 13., ACCENT);
    p.text((74, 70, 296, 30), "Recording saved", 15., TEXT, true);
    p.text((74, 98, 296, 26), &r.summary, 11.5, MUTED, false);

    p.text(
        (22, 146, 200, 24),
        "Save a copy for sharing",
        12.,
        MUTED,
        true,
    );
    for (i, limit) in SizeLimit::ALL.into_iter().enumerate() {
        let b = (20 + 73 * i as i32, 174, 68, 32);
        let active = r.limit == limit;
        let over = p.hit(Action::Limit(limit), b);
        p.fill(
            b,
            8.,
            if active {
                ACCENT_TINT
            } else if over {
                HOVER
            } else {
                CARD
            },
        );
        if active {
            p.outline(b, 8., ACCENT, 1.);
        }
        p.centered(
            b,
            &format!("{} MB", limit.mb()),
            12.,
            if active { ACCENT } else { TEXT },
            active,
        );
    }
    let original = super::file_size(&r.original);
    let share = r
        .share
        .get(&r.limit)
        .map(|f| super::file_size(f))
        .unwrap_or_else(|| format!("Fit in {} MB", r.limit.mb()));
    let gif = r
        .gif
        .as_ref()
        .map(|f| super::file_size(f))
        .unwrap_or_else(|| "Silent loop".into());
    for (i, (action, title, sub)) in [
        (Action::Original, "Original", original),
        (Action::Share, "MP4", share),
        (Action::Gif, "GIF", gif),
    ]
    .into_iter()
    .enumerate()
    {
        let b = (20 + 122 * i as i32, 216, 116, 64);
        let selected = r.selected == action;
        let over = p.hit(action, b);
        p.fill(
            b,
            10.,
            if selected {
                ACCENT_TINT
            } else if over {
                HOVER
            } else {
                CARD
            },
        );
        if selected {
            p.outline(b, 10., ACCENT, 1.5);
        }
        p.centered(
            (b.0, b.1 + 10, b.2, 24),
            title,
            14.,
            if selected { ACCENT } else { TEXT },
            true,
        );
        p.centered((b.0, b.1 + 34, b.2, 20), &sub, 11., MUTED, false);
    }
    let path = r.path();
    p.text(
        (22, 288, 356, 24),
        &path.file_name().unwrap_or_default().to_string_lossy(),
        11.,
        FAINT,
        false,
    );
    let copied = app.status == "Copied";
    p.button(Action::Copy, (20, 318, 176, 46), 11., ACCENT, ACCENT_HOVER);
    p.icon(
        (44, 318, 26, 46),
        if copied { "\u{e73e}" } else { "\u{e8c8}" },
        13.,
        ON_ACCENT,
    );
    p.text(
        (74, 318, 120, 46),
        if copied { "Copied" } else { "Copy file" },
        13.5,
        ON_ACCENT,
        true,
    );
    p.button(Action::Play, (204, 318, 84, 46), 11., RAISED, HOVER);
    p.icon((204, 318, 30, 46), "\u{e768}", 12., TEXT);
    p.text((232, 318, 56, 46), "Play", 12.5, TEXT, false);
    p.button(Action::Reveal, (296, 318, 84, 46), 11., RAISED, HOVER);
    p.icon((296, 318, 30, 46), "\u{e8b7}", 12., TEXT);
    p.text((324, 318, 56, 46), "Folder", 12.5, TEXT, false);
    let b = (120, 374, 160, 30);
    let over = p.hit(Action::New, b);
    p.centered(
        b,
        "New recording",
        12.,
        if over { TEXT } else { MUTED },
        true,
    );
    if app.status == "Already fits" {
        p.text((22, 374, 96, 30), "Already fits", 11., ACCENT, false);
    }
}

fn busy(p: &mut Painter, label: &str, tick: u32) {
    p.centered((20, 66, 360, 32), label, 15., TEXT, true);
    p.centered(
        (20, 96, 360, 24),
        "Your original is safe",
        12.,
        MUTED,
        false,
    );
    let start = (tick * 9 % 360) as f32;
    p.arc((188, 128, 24, 24), 0., 360., LINE, 3.);
    p.arc((188, 128, 24, 24), start, 100., ACCENT, 3.);
}

fn bar(p: &mut Painter, app: &App, started: Option<std::time::Instant>, tick: u32) {
    let (w, h) = app.size();
    p.fill((0, 0, w, h), 0., BG);
    let label = started
        .map(|t| {
            let s = t.elapsed().as_secs();
            if s >= 3600 {
                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
            } else {
                format!("{:02}:{:02}", s / 60, s % 60)
            }
        })
        .unwrap_or_else(|| "Starting".into());
    // Pulse the dot once per second while recording.
    let lit = started.is_none() || tick.is_multiple_of(2);
    p.circle(22., 26., 6., if lit { RED } else { 0x5a2228 });
    p.text((36, 0, 64, 52), &label, 15., TEXT, true);
    if app.confirm_discard {
        p.button(Action::Discard, (96, 9, 62, 34), 8., 0x5a2228, 0x74303a);
        p.centered((96, 9, 62, 34), "Delete?", 11.5, 0xffd9dc, true);
    } else {
        let over = p.hit(Action::Discard, (124, 9, 34, 34));
        if over {
            p.fill((124, 9, 34, 34), 8., HOVER);
        }
        p.icon(
            (124, 9, 34, 34),
            "\u{e74d}",
            12.,
            if over { RED_HOVER } else { MUTED },
        );
    }
    p.button(Action::Stop, (164, 8, 148, 36), 9., RED, RED_HOVER);
    p.fill((178, 20, 12, 12), 2., 0xffffff);
    p.text((198, 8, 110, 36), "Stop", 13., 0xffffff, true);
    p.right((198, 8, 106, 36), app.stop_hint(), 10.5, 0xffd9dc, false);
}

impl App {
    pub fn paint(&mut self) {
        unsafe {
            let s = self.win.scale();
            let (w, h) = self.size();
            let output = GetDC(self.win.handle);
            let dc = CreateCompatibleDC(output);
            let (pw, ph) = ((w as f32 * s).round() as i32, (h as f32 * s).round() as i32);
            let bitmap = CreateCompatibleBitmap(output, pw, ph);
            let old = SelectObject(dc, bitmap);
            if let Some(mut p) = Painter::new(dc, s) {
                p.hover = self.hover;
                p.focus = self.focus;
                p.pressed = self.pressed;
                gp::GdipGraphicsClear(p.g, argb(BG));
                match &self.phase {
                    Phase::Recording(_, started) => bar(&mut p, self, *started, self.tick),
                    phase => {
                        p.outline((0, 0, w, h), 0., LINE, 1.);
                        header(&mut p, dc, self);
                        match phase {
                            Phase::Ready => ready(&mut p, self),
                            Phase::Review => review(&mut p, self),
                            Phase::Busy(label) => busy(&mut p, label, self.tick),
                            Phase::Recording(..) => {}
                        }
                    }
                }
                self.hits = std::mem::take(&mut p.hits);
            }
            BitBlt(output, 0, 0, pw, ph, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(self.win.handle, output);
        }
    }
}

/// Small drawing surface for the screenshot toolbar, sharing the panel's look.
pub(crate) struct Canvas {
    dc: HDC,
    p: Option<Painter>,
}
impl Canvas {
    pub fn new(dc: HDC, s: f32) -> Self {
        Self {
            dc,
            p: Painter::new(dc, s),
        }
    }
    pub fn fill(&self, b: Box2d, r: i32, color: u32) {
        if let Some(p) = &self.p {
            p.fill(b, r as f32, color);
        }
    }
    pub fn logo(&self, x: i32, y: i32, size: i32) {
        if let Some(p) = &self.p {
            p.logo(x, y, size, self.dc);
        }
    }
    pub fn text(&mut self, b: Box2d, t: &str, size: i32, color: u32, weight: i32, center: bool) {
        if let Some(p) = &mut self.p {
            let (size, bold) = (size as f32 * 0.9, weight >= 600);
            if center {
                p.centered(b, t, size, color, bold);
            } else {
                p.text(b, t, size, color, bold);
            }
        }
    }
    pub fn icon(&mut self, b: Box2d, t: &str, size: i32, color: u32) {
        if let Some(p) = &mut self.p {
            p.icon(b, t, size as f32 * 0.85, color);
        }
    }
}
