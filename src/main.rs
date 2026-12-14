#![windows_subsystem = "windows"]
mod desktop;
mod freeze;
mod hotkey;
mod markup;
mod view;

use desktop::{Window, CLOSE, EVENT, QUIT, REDRAW, RESTORE_TRAY, WAKE};
use glimt::{
    audio::Sound,
    media::{self, Outcome, Preset},
    plan::SizeLimit,
    quality::Quality,
    record::{record, FrameRate},
    screen::{current_display, new_path, snapshot, wide, Area, Target},
};
use std::{
    path::PathBuf,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
        Arc,
    },
    thread,
    time::Instant,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Hide,
    Close,
    Exit,
    Photo,
    Video,
    Source,
    Folder,
    Mic,
    System,
    Rate(FrameRate),
    Quality(Quality),
    Limit(SizeLimit),
    Start,
    Stop,
    Original,
    Discord,
    Av1,
    Gif,
    Copy,
    Reveal,
    New,
}

enum Event {
    Started,
    Snip(Outcome<(PathBuf, bool)>),
    Captured(Outcome<(PathBuf, bool)>),
    Recorded(Outcome<PathBuf>),
    Exported(Preset, Outcome<PathBuf>),
}

enum Phase {
    Ready,
    Recording(Arc<AtomicBool>, Option<Instant>),
    Busy(&'static str),
    Review,
}

struct Review {
    original: PathBuf,
    limit: SizeLimit,
    discord: std::collections::HashMap<SizeLimit, PathBuf>,
    av1: std::collections::HashMap<SizeLimit, PathBuf>,
    gif: Option<PathBuf>,
    selected: Action,
}
impl Review {
    fn path(&self) -> &PathBuf {
        match self.selected {
            Action::Discord => self.discord.get(&self.limit),
            Action::Av1 => self.av1.get(&self.limit),
            Action::Gif => self.gif.as_ref(),
            _ => None,
        }
        .unwrap_or(&self.original)
    }
}

struct App {
    win: Window,
    phase: Phase,
    video: bool,
    source: (Target, String),
    sound: Sound,
    rate: FrameRate,
    quality: Quality,
    review: Option<Review>,
    image: Option<PathBuf>,
    folder: Option<PathBuf>,
    status: String,
    tx: Sender<Event>,
    hover: Option<Action>,
    focus: Option<Action>,
    hits: Vec<view::Hit>,
}

fn notify(hwnd: usize, tx: &Sender<Event>, event: Event) {
    if tx.send(event).is_ok() {
        unsafe {
            PostMessageW(hwnd as HWND, EVENT, 0, 0);
        }
    }
}

fn all_displays() -> (Target, String) {
    (
        Target::Desktop,
        format!("All displays  ·  {}", Area::desktop().label()),
    )
}
impl App {
    fn size(&self) -> (i32, i32) {
        match self.phase {
            Phase::Recording(..) => (336, 54),
            Phase::Review => (420, 400),
            Phase::Busy(_) => (420, 176),
            Phase::Ready if self.video => (420, 560),
            Phase::Ready => (420, 358),
        }
    }
    fn show(&mut self, center: bool) {
        self.hover = None;
        self.focus = None;
        self.win.show(
            self.size(),
            matches!(self.phase, Phase::Recording(..)),
            center,
            if center {
                match self.source.0 {
                    Target::Monitor(id) => Some(id),
                    _ if !self.video => current_display().and_then(|(target, _)| {
                        if let Target::Monitor(id) = target {
                            Some(id)
                        } else {
                            None
                        }
                    }),
                    _ => None,
                }
            } else {
                None
            },
        );
        self.paint();
    }
    fn open_panel(&mut self) {
        if matches!(self.phase, Phase::Ready) && self.video {
            if let Some(display) = current_display() {
                self.source = display;
            }
        }
        self.show(true);
    }
    fn snip(&mut self) -> Outcome<()> {
        let current = current_display();
        match freeze::capture(&self.win, &mut self.folder)? {
            freeze::Finish::Cancelled | freeze::Finish::Region(_) => {}
            freeze::Finish::Record(region) => {
                self.phase = Phase::Ready;
                self.review = None;
                self.image = None;
                self.video = true;
                self.source = if let Some(r) = region {
                    (Target::Region(r), format!("Area  ·  {}", r.label()))
                } else {
                    current.ok_or("Current display unavailable.")?
                };
                self.show(true);
            }
            freeze::Finish::Capture(shot) => {
                let hwnd = self.win.handle as usize;
                let copied = shot.copy(hwnd);
                let file = new_path(false, self.folder.as_deref())?;
                self.phase = Phase::Busy("Saving image…");
                let tx = self.tx.clone();
                thread::spawn(move || {
                    notify(
                        hwnd,
                        &tx,
                        Event::Snip(shot.save(&file).map(|_| (file, copied))),
                    )
                });
            }
        }
        Ok(())
    }
    fn start(&mut self) -> Outcome<()> {
        if !self.video && self.source.0 == Target::Desktop {
            return self.snip();
        }
        let file = new_path(self.video, self.folder.as_deref())?;
        let source = self.source.0;
        source.bounds()?;
        self.image = None;
        self.status.clear();
        let tx = self.tx.clone();
        let hwnd = self.win.handle as usize;
        self.win.hide();
        if self.video {
            let sound = self.sound;
            let rate = self.rate;
            let quality = self.quality;
            let stop = Arc::new(AtomicBool::new(false));
            self.win.enable_stop(true);
            self.phase = Phase::Recording(stop.clone(), None);
            self.show(true);
            unsafe {
                SetTimer(self.win.handle, 1, 500, None);
            }
            thread::spawn(move || {
                let result = record(source, sound, rate, quality, &file, &stop, || {
                    notify(hwnd, &tx, Event::Started)
                });
                notify(hwnd, &tx, Event::Recorded(result.map(|_| file)));
            });
        } else {
            self.phase = Phase::Busy("Saving image…");
            thread::spawn(move || {
                let result = snapshot(source, &file, Some(hwnd));
                notify(
                    hwnd,
                    &tx,
                    Event::Captured(result.map(|copied| (file, copied))),
                );
            });
        }
        Ok(())
    }
    fn stop(&mut self) {
        if let Phase::Recording(stop, _) = &self.phase {
            stop.store(true, Ordering::Release);
            self.win.enable_stop(false);
            unsafe {
                KillTimer(self.win.handle, 1);
            }
            self.win.hide();
            self.phase = Phase::Busy("Saving original…");
            unsafe {
                SetTimer(self.win.handle, 2, 650, None);
            }
        }
    }
    fn select(&mut self, action: Action) {
        let Some(review) = &mut self.review else {
            return;
        };
        let limit = review.limit;
        let preset = match action {
            Action::Discord if !review.discord.contains_key(&limit) => Preset::Discord,
            Action::Av1 if !review.av1.contains_key(&limit) => Preset::Av1,
            Action::Gif if review.gif.is_none() => Preset::Gif,
            _ => {
                review.selected = action;
                self.status.clear();
                return;
            }
        };
        let input = review.original.clone();
        let tx = self.tx.clone();
        let hwnd = self.win.handle as usize;
        self.phase = Phase::Busy(if preset == Preset::Gif {
            "Creating GIF…"
        } else if preset == Preset::Av1 {
            "Encoding AV1…"
        } else {
            "Encoding H.264…"
        });
        self.show(true);
        thread::spawn(move || {
            notify(
                hwnd,
                &tx,
                Event::Exported(preset, media::export_with_limit(&input, preset, limit)),
            )
        });
    }
    fn receive(&mut self, event: Event) {
        if let Event::Started = event {
            if let Phase::Recording(_, time) = &mut self.phase {
                *time = Some(Instant::now());
            }
            return;
        }
        unsafe {
            KillTimer(self.win.handle, 1);
            KillTimer(self.win.handle, 2);
        }
        self.win.enable_stop(false);
        self.status.clear();
        let result = match event {
            Event::Started => return,
            Event::Snip(result) => {
                self.phase = if self.review.is_some() {
                    Phase::Review
                } else {
                    Phase::Ready
                };
                match result {
                    Ok((file, copied)) => {
                        if !copied {
                            self.win
                                .alert(&format!("Saved to {}. Clipboard busy.", file.display()));
                        }
                        if !self.video {
                            self.image = Some(file);
                            self.status = if copied { "Saved and copied" } else { "Saved" }.into();
                        }
                    }
                    Err(e) => self.win.alert(&e),
                }
                return;
            }
            Event::Captured(result) => result.map(|(file, copied)| {
                self.image = Some(file);
                self.status = if copied {
                    "Saved and copied"
                } else {
                    "Saved · clipboard busy"
                }
                .into();
            }),
            Event::Recorded(result) => result.map(|path| {
                self.review = Some(Review {
                    original: path,
                    limit: SizeLimit::default(),
                    discord: Default::default(),
                    av1: Default::default(),
                    gif: None,
                    selected: Action::Original,
                });
            }),
            Event::Exported(preset, result) => result.map(|path| {
                if let Some(r) = &mut self.review {
                    match preset {
                        Preset::Discord => {
                            if path == r.original {
                                self.status = "Already fits".into();
                            }
                            r.discord.insert(r.limit, path);
                            r.selected = Action::Discord;
                        }
                        Preset::Av1 => {
                            r.av1.insert(r.limit, path);
                            r.selected = Action::Av1;
                        }
                        Preset::Gif => {
                            r.gif = Some(path);
                            r.selected = Action::Gif;
                        }
                    }
                }
            }),
        };
        self.phase = if self.review.is_some() {
            Phase::Review
        } else {
            Phase::Ready
        };
        self.show(self.video);
        if let Err(e) = result {
            self.win.alert(&e);
        }
    }

    fn perform(&mut self, action: Action) -> Outcome<bool> {
        if matches!(self.phase, Phase::Busy(_)) {
            return Ok(true);
        }
        if matches!(self.phase, Phase::Recording(..)) {
            self.stop();
            return Ok(true);
        }
        match action {
            Action::Exit => return Ok(false),
            Action::Close if !self.win.has_tray() => return Ok(false),
            Action::Hide | Action::Close => self.win.hide(),
            Action::Photo | Action::Video | Action::New => {
                self.review = None;
                self.image = None;
                self.status.clear();
                self.phase = Phase::Ready;
                if action == Action::Photo {
                    self.video = false;
                    self.source = all_displays();
                } else if action == Action::New || !self.video {
                    self.source = current_display().ok_or("Current display unavailable.")?;
                    self.video = true;
                }
                self.show(false);
            }
            Action::Source => {
                if let Some(target) = self.win.choose(self.source.0) {
                    self.source = target;
                }
                self.show(false);
            }
            Action::Rate(rate) => self.rate = rate,
            Action::Quality(q) => self.quality = q,
            Action::Limit(limit) => {
                if let Some(r) = &mut self.review {
                    if r.limit != limit {
                        r.limit = limit;
                        r.selected = Action::Original;
                        self.status.clear();
                    }
                }
            }
            Action::System => self.sound.desktop = !self.sound.desktop,
            Action::Folder => {
                if let Some(folder) = glimt::storage::choose(self.win.handle as usize)? {
                    self.folder = Some(folder);
                }
            }
            Action::Mic => self.sound.mic = !self.sound.mic,
            Action::Start => self.start()?,
            Action::Stop => self.stop(),
            Action::Discord | Action::Av1 | Action::Gif | Action::Original => self.select(action),
            Action::Reveal | Action::Copy => {
                let file = self
                    .review
                    .as_ref()
                    .map(Review::path)
                    .or(self.image.as_ref())
                    .ok_or("No saved file.")?;
                if action == Action::Copy {
                    self.win.copy_file(file)?;
                    self.status = "Copied".into();
                } else {
                    self.win.reveal(file)?;
                }
            }
        }
        Ok(true)
    }
    fn hotkey(&mut self) {
        match self.phase {
            Phase::Recording(..) => self.stop(),
            Phase::Busy(_) => {}
            Phase::Ready | Phase::Review => {
                if let Err(e) = self.snip() {
                    self.win.alert(&e);
                    self.show(true);
                }
            }
        }
    }
    fn action_at(&self, point: isize) -> Option<Action> {
        let scale = self.win.scale();
        let x = (point as i16 as f32 / scale) as i32;
        let y = ((point >> 16) as i16 as f32 / scale) as i32;
        self.hits
            .iter()
            .find(|h| h.contains(x, y))
            .map(|h| h.action)
    }
    fn keyboard(&mut self, key: u16) -> Option<Action> {
        match key {
            VK_ESCAPE => Some(Action::Hide),
            VK_RETURN | VK_SPACE => self.focus.or(Some(match self.phase {
                Phase::Ready => Action::Start,
                Phase::Review => Action::Copy,
                _ => Action::Stop,
            })),
            VK_TAB if !self.hits.is_empty() => {
                let prev = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
                let n = self.hits.len();
                let index = self.hits.iter().position(|h| Some(h.action) == self.focus);
                let next = if prev {
                    (index.unwrap_or(0) + n - 1) % n
                } else {
                    index.map_or(0, |i| (i + 1) % n)
                };
                self.focus = Some(self.hits[next].action);
                None
            }
            _ => None,
        }
    }
}

fn main() {
    let win = match Window::create() {
        Ok(Some(w)) => w,
        Ok(None) => return,
        Err(e) => {
            unsafe {
                MessageBoxW(null_mut(), wide(&e).as_ptr(), w!("Glimt"), MB_ICONERROR);
            }
            return;
        }
    };
    let folder = glimt::storage::load().unwrap_or_else(|e| {
        win.alert(&e);
        None
    });
    let (tx, rx) = mpsc::channel();
    let mut app = App {
        win,
        tx,
        phase: Phase::Ready,
        video: false,
        source: all_displays(),
        sound: Sound::default(),
        rate: FrameRate::default(),
        quality: Quality::default(),
        review: None,
        image: None,
        folder,
        status: String::new(),
        hits: Vec::new(),
        hover: None,
        focus: None,
    };
    if !app.win.has_tray() || !std::env::args_os().any(|arg| arg == "--tray") {
        app.show(true);
    }
    unsafe {
        let hwnd = app.win.handle;
        let mut msg = MSG::default();
        let mut down = None;
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let mut action = None;
            match msg.message {
                CLOSE => action = Some(Action::Close),
                QUIT => action = Some(Action::Exit),
                RESTORE_TRAY => app.win.restore_tray(),
                WM_HOTKEY if msg.wParam == 3 => app.stop(),
                WM_HOTKEY => app.hotkey(),
                WAKE if msg.wParam == 1 => {
                    if IsWindowVisible(hwnd) != 0 {
                        app.show(false);
                    }
                }
                WAKE if msg.wParam == 2 && msg.lParam as u32 == WM_RBUTTONUP => {
                    if matches!(app.phase, Phase::Ready | Phase::Review) {
                        app.win.tray_menu();
                    } else {
                        app.show(true);
                    }
                }
                WAKE if msg.wParam == 0 || msg.lParam as u32 == WM_LBUTTONUP => {
                    if matches!(app.phase, Phase::Recording(..)) {
                        app.stop();
                    } else {
                        app.open_panel();
                    }
                }
                WAKE => continue,
                EVENT => {
                    while let Ok(ev) = rx.try_recv() {
                        app.receive(ev);
                    }
                }
                WM_TIMER if msg.wParam == 2 => {
                    KillTimer(hwnd, 2);
                    if matches!(app.phase, Phase::Busy(_)) {
                        app.show(true);
                    }
                }
                WM_TIMER | REDRAW => {}
                WM_MOUSEMOVE => {
                    let hover = app.action_at(msg.lParam);
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hover.is_some() { IDC_HAND } else { IDC_ARROW },
                    ));
                    if app.hover == hover {
                        continue;
                    }
                    app.hover = hover;
                }
                WM_LBUTTONDOWN => {
                    down = app.action_at(msg.lParam);
                    if down.is_none() {
                        ReleaseCapture();
                        SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                    }
                }
                WM_LBUTTONUP => {
                    app.focus = None;
                    if down == app.action_at(msg.lParam) {
                        action = down;
                    }
                    down = None;
                }
                WM_KEYDOWN => action = app.keyboard(msg.wParam as u16),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    continue;
                }
            }
            if let Some(a) = action {
                match app.perform(a) {
                    Ok(false) => break,
                    Ok(true) => {}
                    Err(e) => app.win.alert(&e),
                }
            }
            if IsWindowVisible(hwnd) != 0 {
                app.paint();
            }
        }
    }
}
