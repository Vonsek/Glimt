#![windows_subsystem = "windows"]
mod desktop;
mod freeze;
mod hotkey;
mod markup;
mod view;

use desktop::{Window, CLOSE, EVENT, QUIT, REDRAW, RESTORE_TRAY, WAKE};
use glimt::{
    audio::Sound,
    encode::{self, Codec, Encoder},
    media::{self, Outcome, Preset},
    plan::SizeLimit,
    quality::Quality,
    record::{record, FrameRate, Plan},
    screen::{current_display, new_path, snapshot, wide, Area, Target},
    storage::Settings,
};
use std::{
    path::{Path, PathBuf},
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
        UI::{Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};

const BAR_TIMER: usize = 1;
const SHOW_TIMER: usize = 2;
const SPIN_TIMER: usize = 3;
const WM_MOUSELEAVE: u32 = 0x02a3;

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
    Codec(Codec),
    Limit(SizeLimit),
    Start,
    Stop,
    Discard,
    Original,
    Share,
    Gif,
    Copy,
    Reveal,
    Play,
    New,
}

enum Event {
    Started,
    Encoders(Vec<Encoder>),
    Snip(Outcome<(PathBuf, bool)>),
    Captured(Outcome<(PathBuf, bool)>),
    Recorded(Outcome<(PathBuf, Encoder)>),
    Discarded,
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
    summary: String,
    limit: SizeLimit,
    share: std::collections::HashMap<SizeLimit, PathBuf>,
    gif: Option<PathBuf>,
    selected: Action,
}
impl Review {
    fn path(&self) -> &PathBuf {
        match self.selected {
            Action::Share => self.share.get(&self.limit),
            Action::Gif => self.gif.as_ref(),
            _ => None,
        }
        .unwrap_or(&self.original)
    }
}

pub(crate) fn file_size(path: &Path) -> String {
    match path.metadata() {
        Ok(m) if m.len() >= 1_000_000_000 => format!("{:.2} GB", m.len() as f64 / 1e9),
        Ok(m) if m.len() >= 10_000_000 => format!("{:.0} MB", m.len() as f64 / 1e6),
        Ok(m) => format!("{:.1} MB", m.len() as f64 / 1e6),
        Err(_) => "File missing".into(),
    }
}

fn summary(path: &Path, used: Option<Encoder>) -> String {
    match media::probe(path) {
        Ok(clip) => {
            let s = clip.duration.round() as u64;
            format!(
                "{}:{:02}  ·  {} × {}  ·  {:.0} fps  ·  {}",
                s / 60,
                s % 60,
                clip.width,
                clip.height,
                clip.fps,
                used.map(Encoder::label)
                    .unwrap_or_else(|| clip.codec.to_uppercase().replace("H264", "H.264"))
            )
        }
        Err(_) => used.map(Encoder::label).unwrap_or_default(),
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
    /// The format the user picked, if any. Otherwise the most efficient one available.
    chosen: Option<Codec>,
    encoders: Option<Vec<Encoder>>,
    review: Option<Review>,
    image: Option<PathBuf>,
    folder: Option<PathBuf>,
    status: String,
    tx: Sender<Event>,
    hover: Option<Action>,
    focus: Option<Action>,
    pressed: Option<Action>,
    hits: Vec<view::Hit>,
    tick: u32,
    discard: bool,
    confirm_discard: bool,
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
            Phase::Recording(..) => (324, 52),
            Phase::Review => (view::WIDTH, 414),
            Phase::Busy(_) => (view::WIDTH, 176),
            Phase::Ready if self.video => (view::WIDTH, 618),
            Phase::Ready => (view::WIDTH, 372),
        }
    }
    fn supports(&self, codec: Codec) -> bool {
        match &self.encoders {
            Some(found) => encode::best(found, codec).is_some(),
            None => codec == Codec::H264,
        }
    }
    fn codec(&self) -> Codec {
        let found = self.encoders.as_deref().unwrap_or(&[encode::SOFTWARE]);
        match self.chosen {
            Some(c) if self.supports(c) => c,
            _ => encode::preferred(found),
        }
    }
    fn encoder_note(&self) -> String {
        let Some(found) = &self.encoders else {
            return "Checking your graphics card…".into();
        };
        match encode::best(found, self.codec()) {
            Some(e) if e.hardware() => {
                format!(
                    "{} on your {} GPU  ·  full resolution",
                    e.codec.label(),
                    e.vendor.label()
                )
            }
            _ => "No hardware encoder found  ·  using the CPU".into(),
        }
    }
    fn stop_hint(&self) -> &'static str {
        match self.win.shortcut {
            "Print Screen" => "Print Screen",
            "System tray" => "the tray icon",
            _ => "Ctrl + Shift + F9",
        }
    }
    fn settings(&self) -> Settings {
        Settings {
            rate: self.rate,
            quality: self.quality,
            codec: self.chosen,
            mic: self.sound.mic,
            system: self.sound.desktop,
        }
    }
    fn timer(&self, id: usize, ms: u32, on: bool) {
        unsafe {
            if on {
                SetTimer(self.win.handle, id, ms, None);
            } else {
                KillTimer(self.win.handle, id);
            }
        }
    }
    fn show(&mut self, center: bool) {
        self.hover = None;
        self.focus = None;
        self.pressed = None;
        self.timer(SPIN_TIMER, 33, matches!(self.phase, Phase::Busy(_)));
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
            let plan = Plan {
                target: source,
                sound: self.sound,
                rate: self.rate,
                quality: self.quality,
                codec: self.codec(),
                encoders: self
                    .encoders
                    .clone()
                    .unwrap_or_else(|| vec![encode::SOFTWARE]),
            };
            let stop = Arc::new(AtomicBool::new(false));
            self.discard = false;
            self.confirm_discard = false;
            self.win.enable_stop(true);
            self.phase = Phase::Recording(stop.clone(), None);
            self.show(true);
            self.timer(BAR_TIMER, 500, true);
            thread::spawn(move || {
                let result = record(&plan, &file, &stop, || notify(hwnd, &tx, Event::Started));
                notify(hwnd, &tx, Event::Recorded(result.map(|used| (file, used))));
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
            self.timer(BAR_TIMER, 0, false);
            self.win.hide();
            self.phase = Phase::Busy(if self.discard {
                "Discarding…"
            } else {
                "Saving recording…"
            });
            // Show progress only if saving takes a moment, so short clips go straight to review.
            self.timer(SHOW_TIMER, 650, true);
        }
    }
    fn select(&mut self, action: Action) {
        let Some(review) = &mut self.review else {
            return;
        };
        let limit = review.limit;
        let preset = match action {
            Action::Share if !review.share.contains_key(&limit) => Preset::Share,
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
        let encoders = self.encoders.clone().unwrap_or_default();
        self.phase = Phase::Busy(if preset == Preset::Gif {
            "Creating GIF…"
        } else {
            "Making a shareable MP4…"
        });
        self.show(false);
        thread::spawn(move || {
            notify(
                hwnd,
                &tx,
                Event::Exported(
                    preset,
                    media::export_with_limit(&input, preset, limit, &encoders),
                ),
            )
        });
    }
    fn receive(&mut self, event: Event) {
        match event {
            Event::Started => {
                if let Phase::Recording(_, time) = &mut self.phase {
                    *time = Some(Instant::now());
                }
                return;
            }
            Event::Encoders(found) => {
                self.encoders = Some(found);
                return;
            }
            _ => {}
        }
        self.timer(BAR_TIMER, 0, false);
        self.timer(SHOW_TIMER, 0, false);
        self.win.enable_stop(false);
        self.status.clear();
        let result = match event {
            Event::Started | Event::Encoders(_) => return,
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
            Event::Discarded => {
                self.phase = Phase::Ready;
                self.review = None;
                self.show(true);
                return;
            }
            Event::Recorded(result) => {
                if self.discard {
                    self.discard = false;
                    if let Ok((path, _)) = &result {
                        let path = path.clone();
                        let tx = self.tx.clone();
                        let hwnd = self.win.handle as usize;
                        self.phase = Phase::Busy("Discarding…");
                        thread::spawn(move || {
                            if let Err(e) = std::fs::remove_file(&path) {
                                eprintln!("Discard: {e}");
                            }
                            notify(hwnd, &tx, Event::Discarded);
                        });
                        return;
                    }
                    self.phase = Phase::Ready;
                    self.show(true);
                    return;
                }
                result.map(|(path, used)| {
                    self.review = Some(Review {
                        summary: summary(&path, Some(used)),
                        original: path,
                        limit: SizeLimit::default(),
                        share: Default::default(),
                        gif: None,
                        selected: Action::Original,
                    });
                })
            }
            Event::Exported(preset, result) => result.map(|path| {
                if let Some(r) = &mut self.review {
                    match preset {
                        Preset::Share => {
                            if path == r.original {
                                self.status = "Already fits".into();
                            }
                            r.share.insert(r.limit, path);
                            r.selected = Action::Share;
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
            // Discarding needs a second click so a stray click never loses a recording.
            if action == Action::Discard && !self.confirm_discard {
                self.confirm_discard = true;
                return Ok(true);
            }
            self.discard = action == Action::Discard;
            self.confirm_discard = false;
            self.stop();
            return Ok(true);
        }
        let before = self.settings();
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
            Action::Codec(c) => {
                if self.supports(c) {
                    self.chosen = Some(c);
                }
            }
            Action::Limit(limit) => {
                if let Some(r) = &mut self.review {
                    if r.limit != limit {
                        r.limit = limit;
                        if r.selected == Action::Share {
                            r.selected = Action::Original;
                        }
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
            Action::Stop | Action::Discard => self.stop(),
            Action::Share | Action::Gif | Action::Original => self.select(action),
            Action::Reveal | Action::Copy | Action::Play => {
                let file = self
                    .review
                    .as_ref()
                    .map(Review::path)
                    .or(self.image.as_ref())
                    .ok_or("No saved file.")?
                    .clone();
                match action {
                    Action::Copy => {
                        self.win.copy_file(&file)?;
                        self.status = "Copied".into();
                    }
                    Action::Play => unsafe {
                        let path = wide(&file.to_string_lossy());
                        if (ShellExecuteW(
                            self.win.handle,
                            w!("open"),
                            path.as_ptr(),
                            null_mut(),
                            null_mut(),
                            SW_SHOWNORMAL,
                        ) as usize)
                            <= 32
                        {
                            return Err("No app is set up to play this file.".into());
                        }
                    },
                    _ => self.win.reveal(&file)?,
                }
            }
        }
        let after = self.settings();
        if after != before {
            if let Err(e) = after.save() {
                eprintln!("Settings: {e}");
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
    let saved = Settings::load();
    let mut app = App {
        win,
        tx,
        phase: Phase::Ready,
        video: false,
        source: all_displays(),
        sound: Sound {
            mic: saved.mic,
            desktop: saved.system,
        },
        rate: saved.rate,
        quality: saved.quality,
        chosen: saved.codec,
        encoders: None,
        review: None,
        image: None,
        folder,
        status: String::new(),
        hits: Vec::new(),
        hover: None,
        focus: None,
        pressed: None,
        tick: 0,
        discard: false,
        confirm_discard: false,
    };
    {
        // Testing encoders takes a few seconds the first time. The panel stays usable meanwhile.
        let tx = app.tx.clone();
        let hwnd = app.win.handle as usize;
        thread::spawn(move || notify(hwnd, &tx, Event::Encoders(encode::detect())));
    }
    // `Glimt.exe --review <video>` opens the sharing screen for an existing recording.
    let args: Vec<_> = std::env::args_os().collect();
    if let Some(file) = args
        .iter()
        .position(|a| a == "--review")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .filter(|f| f.is_file())
    {
        app.video = true;
        app.review = Some(Review {
            summary: summary(&file, None),
            original: file,
            limit: SizeLimit::default(),
            share: Default::default(),
            gif: None,
            selected: Action::Original,
        });
        app.phase = Phase::Review;
    }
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
                WM_TIMER if msg.wParam == SHOW_TIMER => {
                    KillTimer(hwnd, SHOW_TIMER);
                    if matches!(app.phase, Phase::Busy(_)) {
                        app.show(true);
                    }
                }
                WM_TIMER => app.tick = app.tick.wrapping_add(1),
                REDRAW => {}
                WM_MOUSELEAVE => {
                    if app.hover.is_none() {
                        continue;
                    }
                    app.hover = None;
                    app.pressed = None;
                }
                WM_MOUSEMOVE => {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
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
                    app.pressed = down;
                    if down.is_none() {
                        ReleaseCapture();
                        SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                    }
                }
                WM_LBUTTONUP => {
                    app.focus = None;
                    app.pressed = None;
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
