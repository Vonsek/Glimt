//! Local acceptance check. Optional --desktop-audio or --mic. Removes its captures.
use glimt::{
    audio::Sound,
    media::{command, probe, run},
    record::record,
    screen::{monitors, snapshot, wide, Area, Target},
};
use std::{
    fs,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::UI::{HiDpi::*, WindowsAndMessaging::*},
};

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let (tx, rx) = mpsc::channel();
    let host = thread::spawn(move || unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("Glimt"),
            WS_POPUP | WS_VISIBLE | WS_BORDER | 1,
            30,
            30,
            640,
            360,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        tx.send(hwnd as usize).unwrap();
        let mut msg = MSG::default();
        if std::env::args().nth(1).as_deref() != Some("static") {
            SetTimer(hwnd, 1, 100, None);
        }
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_TIMER {
                SetWindowTextW(hwnd, wide(&format!("Glimt test {}", msg.time)).as_ptr());
            }
            if msg.message == WM_CLOSE {
                break;
            }
            DispatchMessageW(&msg);
        }
        DestroyWindow(hwnd);
    });
    let handle = rx.recv().unwrap();
    let window = Target::Window {
        handle,
        pid: std::process::id(),
    };
    let path = PathBuf::from(format!("target/check-{}.mp4", std::process::id()));
    let mut cases = vec![
        ("window", window),
        (
            "region",
            Target::Region(Area {
                x: 40,
                y: 40,
                w: 512,
                h: 288,
            }),
        ),
        ("screen", monitors()[0].0),
        ("all", Target::Desktop),
    ];
    if let Some(selected) = std::env::args().nth(1) {
        cases.retain(|(name, _)| *name == selected || (selected == "static" && *name == "window"));
    }
    let sound = Sound {
        desktop: std::env::args().any(|a| a == "--desktop-audio"),
        mic: std::env::args().any(|a| a == "--mic"),
    };
    for (name, target) in cases {
        if target == window {
            let png = path.with_extension("png");
            snapshot(window, &png, None).unwrap();
            println!("Window PNG {} bytes", fs::metadata(&png).unwrap().len());
            fs::remove_file(png).unwrap();
        }
        let stop = AtomicBool::new(false);
        let timer = Instant::now();
        let result = thread::scope(|s| {
            s.spawn(|| {
                thread::sleep(Duration::from_secs(3));
                stop.store(true, Ordering::Release);
            });
            record(target, sound, &path, &stop, || {})
        });
        println!("{name}: {result:?} {:?}", timer.elapsed());
        result.unwrap();
        let clip = probe(&path).unwrap();
        let info = run(command("ffprobe.exe")
            .unwrap()
            .args([
                "-show_entries",
                "stream=width,height,codec_name,pix_fmt",
                "-of",
                "csv=p=0",
            ])
            .arg(&path))
        .unwrap();
        fs::remove_file(&path).unwrap();
        println!("{info} {clip:?}");
        assert_eq!(clip.sound, sound.mic || sound.desktop);
        let r = target.bounds().unwrap();
        assert!(info.contains(&format!("{},{}", r.w, r.h)));
        assert!(clip.duration > 1.8 && clip.duration < 3.6);
    }
    unsafe {
        PostMessageW(handle as _, WM_CLOSE, 0, 0);
    }
    host.join().unwrap();
}
