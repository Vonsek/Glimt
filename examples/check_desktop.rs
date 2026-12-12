//! Manual Windows acceptance check. Creates a local PNG without touching the clipboard.
use glimt::screen::{monitors, snapshot, Area, Target};
use std::{fs, path::PathBuf, time::Instant};
use windows_sys::Win32::UI::HiDpi::*;

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let display = Area::desktop();
    let monitors = monitors();
    println!("Desktop {display:?}, {} screens", monitors.len());
    for (m, _) in &monitors {
        let r = m.bounds().unwrap();
        println!("Monitor {r:?}");
        assert!(r.x >= display.x && r.x + r.w <= display.x + display.w);
        assert!(r.y >= display.y && r.y + r.h <= display.y + display.h);
    }
    let file = PathBuf::from(format!("target/check-{}.png", std::process::id()));
    let start = Instant::now();
    snapshot(Target::Desktop, &file, None).unwrap();
    let elapsed = start.elapsed();
    let png = fs::read(&file).unwrap();
    fs::remove_file(file).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let width = i32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = i32::from_be_bytes(png[20..24].try_into().unwrap());
    assert_eq!((width, height), (display.w, display.h));
    println!("PNG {width}x{height}, {elapsed:?}");
}
