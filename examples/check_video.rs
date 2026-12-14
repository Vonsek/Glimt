//! Local acceptance check. Optional --desktop-audio or --mic. Removes its captures.
use glimt::{
    audio::Sound,
    media::{command, probe, run},
    quality::Quality,
    record::{record, FrameRate},
    screen::{monitors, snapshot, Area, Target},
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
    Win32::{
        Foundation::RECT,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let (tx, rx) = mpsc::channel();
    let host = thread::spawn(move || unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST,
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
        let moving = std::env::args().nth(1).as_deref() != Some("static");
        let mut tick = 0u32;
        'draw: loop {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_CLOSE {
                    break 'draw;
                }
                DispatchMessageW(&msg);
            }
            if moving {
                let dc = GetWindowDC(hwnd);
                for i in 0..12 {
                    let left = 30 + i * 16;
                    let brush = if tick & (1 << i) == 0 {
                        BLACK_BRUSH
                    } else {
                        WHITE_BRUSH
                    };
                    FillRect(
                        dc,
                        &RECT {
                            left,
                            top: 30,
                            right: left + 16,
                            bottom: 62,
                        },
                        GetStockObject(brush),
                    );
                }
                ReleaseDC(hwnd, dc);
                tick = tick.wrapping_add(1);
            }
            assert_eq!(DwmFlush(), 0);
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
            "large-region",
            Target::Region(Area {
                x: 40,
                y: 40,
                w: 3654,
                h: 2016,
            }),
        ),
        (
            "region",
            Target::Region(Area {
                x: 40,
                y: 40,
                w: 512,
                h: 288,
            }),
        ),
        (
            "screen",
            monitors()
                .into_iter()
                .find(|(t, _)| {
                    let a = t.bounds().unwrap();
                    a.x == 0 && a.y == 0
                })
                .unwrap()
                .0,
        ),
        ("all", Target::Desktop),
    ];
    if let Some(selected) = std::env::args().nth(1) {
        cases.retain(|(name, _)| *name == selected || (selected == "static" && *name == "window"));
    } else {
        cases.retain(|(name, _)| *name != "large-region");
    }
    let sound = Sound {
        desktop: std::env::args().any(|a| a == "--desktop-audio"),
        mic: std::env::args().any(|a| a == "--mic"),
    };
    let rate = std::env::args()
        .find_map(|arg| {
            arg.strip_prefix("--fps=").map(|fps| {
                FrameRate::ALL
                    .into_iter()
                    .find(|r| r.fps().to_string() == fps)
                    .expect("invalid fps")
            })
        })
        .unwrap_or_default();
    let quality = if std::env::args().any(|a| a == "--small") {
        Quality::Small
    } else if std::env::args().any(|a| a == "--best") {
        Quality::Best
    } else {
        Quality::default()
    };
    let encoders = glimt::encode::detect();
    println!("Encoders: {encoders:?}");
    let codec = std::env::args()
        .find_map(|arg| {
            arg.strip_prefix("--codec=").map(|c| {
                glimt::encode::Codec::ALL
                    .into_iter()
                    .find(|k| k.label().eq_ignore_ascii_case(c))
                    .expect("invalid codec")
            })
        })
        .unwrap_or_else(|| glimt::encode::preferred(&encoders));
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
            let plan = glimt::record::Plan {
                target,
                sound,
                rate,
                quality,
                codec,
                encoders: encoders.clone(),
            };
            record(&plan, &path, &stop, || {})
        });
        println!("{name}: {result:?} {:?}", timer.elapsed());
        result.unwrap();
        let clip = probe(&path).unwrap();
        let info = run(command("ffprobe.exe")
            .unwrap()
            .args([
                "-show_entries",
                "stream=width,height,codec_name,pix_fmt,avg_frame_rate",
                "-of",
                "csv=p=0",
            ])
            .arg(&path))
        .unwrap();
        let area = target.bounds().unwrap();
        let (w, h) = (area.w / 2 * 2, area.h / 2 * 2);
        let x = (60 - area.x) * w / area.w;
        let y = (60 - area.y) * h / area.h;
        let patch_w = 192 * w / area.w;
        let patch_h = 32 * h / area.h;
        let pixels = command("ffmpeg.exe")
            .unwrap()
            .arg("-i")
            .arg(&path)
            .args([
                "-vf",
                &format!("crop={patch_w}:{patch_h}:{x}:{y},scale=12:1:flags=area,format=gray"),
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()
            .unwrap();
        println!("{quality:?} {} bytes", fs::metadata(&path).unwrap().len());
        fs::remove_file(&path).unwrap();
        assert!(
            pixels.status.success(),
            "{}",
            String::from_utf8_lossy(&pixels.stderr)
        );
        let mut ticks: Vec<_> = pixels
            .stdout
            .as_chunks::<12>()
            .0
            .iter()
            .map(|row| row.iter().fold(0u16, |v, b| (v << 1) | u16::from(*b > 128)))
            .collect();
        let total = ticks.len();
        ticks.dedup();
        println!(
            "{} changes / {total} frames, {:.1} distinct fps",
            ticks.len(),
            ticks.len() as f64 / clip.duration
        );
        println!("{info} {clip:?}");
        assert!(info.contains(&format!(",{}/1", rate.fps())));
        assert_eq!(clip.sound, sound.mic || sound.desktop);
        assert!(info.contains(&format!("{w},{h}")));
        assert!(clip.duration > 1.8 && clip.duration < 3.6);
        if name == "large-region" && rate == FrameRate::Fps60 {
            assert!(
                ticks.len() as f64 / clip.duration > 50.,
                "too many duplicate frames"
            );
        }
    }
    unsafe {
        PostMessageW(handle as _, WM_CLOSE, 0, 0);
    }
    host.join().unwrap();
}
