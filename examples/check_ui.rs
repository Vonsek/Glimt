//! Manual Windows acceptance check. Starts the release, exercises both tabs and
//! records a short local, silent clip of the desktop. Run only on a test desktop.
use glimt::{
    media::{encoder, probe},
    screen::{new_path, snapshot, Area, Target},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    ptr::null,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

fn wait(ms: u64) {
    sleep(Duration::from_millis(ms));
}
fn until(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(15), "UI timeout");
        wait(50);
    }
}
fn rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    assert_ne!(unsafe { GetWindowRect(hwnd, &mut r) }, 0);
    r
}
fn press(hwnd: HWND, x: i32, y: i32) {
    let pos = unsafe {
        let s = GetDpiForWindow(hwnd) as i32;
        ((x * s / 96) | ((y * s / 96) << 16)) as isize
    };
    unsafe {
        PostMessageW(hwnd, WM_LBUTTONDOWN, 1, pos);
        PostMessageW(hwnd, WM_LBUTTONUP, 0, pos);
    }
    wait(200);
}
fn check_bar(path: &Path, bar: RECT) {
    let r = Area::desktop();
    let x = bar.left - r.x + (bar.right - bar.left) * 185 / 228;
    let y = bar.top - r.y + (bar.bottom - bar.top) * 22 / 54;
    let out = encoder()
        .unwrap()
        .args(["-ss", "1", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!("crop=8:8:{x}:{y}"),
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert_eq!(out.stdout.len(), 8 * 8 * 3);
    let red = out
        .stdout
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|[r, g, b]| *r > 235 && (95..145).contains(g) && (100..150).contains(b))
        .count();
    println!("{red}/64 pixels matched the stop button");
    assert!(red < 40);
}
fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let find = || unsafe { FindWindowW(w!("Glimt.Control.1"), null()) };
    assert!(find().is_null(), "Exit Glimt before checking the UI");
    let program = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/release/glimt.exe"));
    let folder = new_path(true, None).unwrap().parent().unwrap().to_owned();
    let files = || {
        fs::read_dir(&folder)
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect::<Vec<_>>()
    };
    let before = files();
    let start = Instant::now();
    let mut proc = Command::new(program).spawn().unwrap();
    until(|| !find().is_null() && unsafe { IsWindowVisible(find()) } != 0);
    println!("Visible after {:?}", start.elapsed());
    let hwnd = find();
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    assert_eq!(pid, proc.id());
    let snap = |name: &str| {
        wait(250);
        snapshot(
            Target::Window {
                handle: hwnd as usize,
                pid,
            },
            Path::new(&format!("target/ui-{name}.png")),
            None,
        )
        .unwrap();
    };
    snap("photo");
    unsafe {
        PostMessageW(hwnd, WM_KEYDOWN, 27, 0);
    }
    until(|| unsafe { IsWindowVisible(hwnd) } == 0);
    unsafe {
        PostMessageW(hwnd, WM_HOTKEY, 1, 0);
    }
    until(|| unsafe { IsWindowVisible(hwnd) } != 0);
    press(hwnd, 280, 84);
    press(hwnd, 105, 240);
    press(hwnd, 312, 240);
    snap("record");
    press(hwnd, 105, 240);
    press(hwnd, 312, 240);
    press(hwnd, 211, 357);
    let bar = rect(hwnd);
    assert!(bar.bottom - bar.top < 180);
    let mut affinity = 0;
    unsafe {
        assert_ne!(GetWindowDisplayAffinity(hwnd, &mut affinity), 0);
    }
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE);
    wait(3100);
    unsafe {
        PostMessageW(hwnd, WM_HOTKEY, 1, 0);
    }
    until(|| {
        let r = rect(hwnd);
        unsafe {
            IsWindowVisible(hwnd) != 0
                && (r.bottom - r.top) * 96 / GetDpiForWindow(hwnd) as i32 == 352
        }
    });
    snap("review");
    let new: Vec<_> = files()
        .into_iter()
        .filter(|p| !before.contains(p) && p.extension().is_some_and(|e| e == "mp4"))
        .collect();
    assert_eq!(new.len(), 1);
    let file = &new[0];
    let clip = probe(file).unwrap();
    println!("UI capture {clip:?}");
    assert!(!clip.sound && clip.duration > 1.8);
    check_bar(file, bar);
    press(hwnd, 200, 163);
    until(|| file.with_extension("19MB.mp4").exists() || clip.h264);
    wait(450);
    snap("discord");
    press(hwnd, 345, 163);
    until(|| file.with_extension("gif").exists());
    snap("gif");
    unsafe {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    until(|| proc.try_wait().unwrap().is_some());
    for path in [
        file.to_owned(),
        file.with_extension("19MB.mp4"),
        file.with_extension("gif"),
    ] {
        if path.exists() && !before.contains(&path) {
            fs::remove_file(path).unwrap();
        }
    }
}
