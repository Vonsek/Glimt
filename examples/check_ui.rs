//! Manual Windows acceptance check. Starts the release, exercises both tabs and
//! copies a synthetic test image to the clipboard, then records a short silent clip.
//! Run only on a test desktop. Does not save or read previous clipboard contents.
use glimt::{
    media::{encoder, probe},
    screen::{snapshot, Area, Target},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::DataExchange::*,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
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
    let r = Target::Monitor(unsafe {
        MonitorFromPoint(
            POINT {
                x: bar.left,
                y: bar.top,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    } as usize)
    .bounds()
    .unwrap();
    let x = bar.left - r.x + (bar.right - bar.left) * 310 / 336;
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
    let find = || unsafe { FindWindowW(w!("Glimt.Control.1"), w!("Glimt")) };
    assert!(find().is_null(), "Exit Glimt before checking the UI");
    let program = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/release/glimt.exe"));
    let sandbox = std::env::current_dir()
        .unwrap()
        .join(format!("target/test-ui-{}", std::process::id()));
    let folder = sandbox.join("captures");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(sandbox.join("Glimt")).unwrap();
    fs::write(sandbox.join("Glimt/folder.txt"), folder.to_str().unwrap()).unwrap();
    let files = || {
        fs::read_dir(&folder)
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect::<Vec<_>>()
    };
    let before = files();
    let start = Instant::now();
    let mut proc = Command::new(program)
        .env("LOCALAPPDATA", &sandbox)
        .spawn()
        .unwrap();
    until(|| !find().is_null() && unsafe { IsWindowVisible(find()) } != 0);
    println!("Visible after {:?}", start.elapsed());
    let hwnd = find();
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    assert_eq!(pid, proc.id());
    if std::env::args().nth(2).as_deref() == Some("--resident-check") {
        wait(350);
        for close_button in [true, false] {
            if close_button {
                press(hwnd, 387, 31);
            } else {
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            until(|| unsafe { IsWindowVisible(hwnd) == 0 });
            wait(200);
            assert!(
                proc.try_wait().unwrap().is_none() && find() == hwnd,
                "Closing the panel removed Glimt's shortcut handler"
            );
            let keys = if close_button {
                vec![VK_LWIN, VK_SHIFT, VK_S]
            } else {
                vec![VK_SNAPSHOT]
            };
            let inputs: Vec<_> = keys
                .iter()
                .map(|k| (*k, 0))
                .chain(keys.iter().rev().map(|k| (*k, KEYEVENTF_KEYUP)))
                .map(|(key, flags)| INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: key,
                            dwFlags: flags
                                | if key == VK_SHIFT || key == VK_S {
                                    0
                                } else {
                                    KEYEVENTF_EXTENDEDKEY
                                },
                            ..Default::default()
                        },
                    },
                })
                .collect();
            unsafe {
                let count = u32::try_from(inputs.len()).unwrap();
                assert_eq!(
                    SendInput(count, inputs.as_ptr(), size_of::<INPUT>() as i32),
                    count
                );
                let overlay = || FindWindowW(w!("Glimt.Control.1"), w!("Glimt Capture"));
                until(|| IsWindowVisible(overlay()) != 0);
                let mut owner = 0;
                GetWindowThreadProcessId(overlay(), &mut owner);
                assert_eq!(owner, pid);
                PostMessageW(overlay(), WM_KEYDOWN, VK_ESCAPE as usize, 0);
                until(|| overlay().is_null());
                PostMessageW(hwnd, WM_COMMAND, 1, 0);
                until(|| IsWindowVisible(hwnd) != 0);
            }
            println!("Panel close ({close_button}) retained capture for {keys:?}");
        }
        unsafe {
            PostMessageW(hwnd, WM_COMMAND, 2, 0);
        }
        until(|| proc.try_wait().unwrap().is_some());
        assert_eq!(files(), before);
        fs::remove_dir_all(sandbox).unwrap();
        return;
    }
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
    if std::env::args().nth(2).as_deref() == Some("--fps-only") {
        wait(350);
        press(hwnd, 300, 88);
        for (index, x) in [224, 132, 316, 224].into_iter().enumerate() {
            if index > 0 {
                press(hwnd, x + 42, 295);
            }
            unsafe {
                let dc = GetDC(hwnd);
                let dpi = GetDpiForWindow(hwnd) as i32;
                for left in [132, 224, 316] {
                    let color = GetPixel(dc, (left + 12) * dpi / 96, 285 * dpi / 96);
                    assert_ne!(color, CLR_INVALID);
                    assert_eq!((color >> 8) & 255 > 200, left == x);
                }
                ReleaseDC(hwnd, dc);
            }
        }
        for (index, x) in [224, 132, 316, 224].into_iter().enumerate() {
            if index > 0 {
                press(hwnd, x + 42, 350);
            }
            unsafe {
                let dc = GetDC(hwnd);
                let dpi = GetDpiForWindow(hwnd) as i32;
                for left in [132, 224, 316] {
                    let color = GetPixel(dc, (left + 12) * dpi / 96, 340 * dpi / 96);
                    assert_ne!(color, CLR_INVALID);
                    assert_eq!((color >> 8) & 255 > 200, left == x);
                }
                ReleaseDC(hwnd, dc);
            }
        }
        snap("fps");
        unsafe {
            PostMessageW(hwnd, WM_COMMAND, 2, 0);
        }
        assert!(proc.wait().unwrap().success());
        fs::remove_dir_all(sandbox).unwrap();
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("--record-check") {
        wait(350);
        press(hwnd, 300, 88);
        snap("source");
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let display = Target::Monitor(monitor as usize).bounds().unwrap();
        press(hwnd, 210, 490);
        wait(2300);
        let bar = rect(hwnd);
        let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
        let width = (bar.right - bar.left) * 96 / dpi;
        let bar_monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let registered =
            unsafe { RegisterHotKey(null_mut(), 88, MOD_CONTROL | MOD_SHIFT, VK_F10 as u32) == 0 };
        unsafe {
            if registered {
                let keys = [
                    (VK_CONTROL, 0),
                    (VK_SHIFT, 0),
                    (VK_F10, 0),
                    (VK_F10, KEYEVENTF_KEYUP),
                    (VK_SHIFT, KEYEVENTF_KEYUP),
                    (VK_CONTROL, KEYEVENTF_KEYUP),
                ]
                .map(|(key, flags)| INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: key,
                            dwFlags: flags,
                            ..Default::default()
                        },
                    },
                });
                assert_eq!(SendInput(6, keys.as_ptr(), size_of::<INPUT>() as i32), 6);
            } else {
                UnregisterHotKey(null_mut(), 88);
                PostMessageW(hwnd, WM_HOTKEY, 1, 0);
            }
        }
        until(|| rect(hwnd).bottom - rect(hwnd).top > 200 && unsafe { IsWindowVisible(hwnd) != 0 });
        wait(800);
        for x in [133, 210, 287, 364, 56] {
            press(hwnd, x, 145);
        }
        snap("result");
        let file = files()
            .into_iter()
            .find(|p| p.extension().is_some_and(|e| e == "mp4"))
            .unwrap();
        let size = glimt::media::run(
            glimt::media::command("ffprobe.exe")
                .unwrap()
                .args([
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "stream=width,height",
                    "-of",
                    "csv=p=0",
                ])
                .arg(file),
        )
        .unwrap();
        unsafe {
            PostMessageW(hwnd, WM_COMMAND, 2, 0);
        }
        assert!(proc.wait().unwrap().success());
        fs::remove_dir_all(sandbox).unwrap();
        println!("Source {size}, expected {display:?}, bar {width}, stop registered {registered}");
        assert_eq!(size, format!("{},{}", display.w, display.h));
        assert_eq!(monitor, bar_monitor);
        assert!(registered && width == 336);
        unsafe {
            assert_ne!(
                RegisterHotKey(null_mut(), 88, MOD_CONTROL | MOD_SHIFT, VK_F10 as u32),
                0
            );
            UnregisterHotKey(null_mut(), 88);
        }
        return;
    }
    snap("photo");
    unsafe {
        PostMessageW(hwnd, WM_KEYDOWN, 27, 0);
    }
    until(|| unsafe { IsWindowVisible(hwnd) } == 0);
    let frozen = || unsafe { FindWindowW(w!("Glimt.Control.1"), w!("Glimt Capture")) };
    let d = Area::desktop();
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.;
    let main_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let bar_width = (846. * scale) as i32;
    let current = glimt::screen::current_display()
        .unwrap()
        .0
        .bounds()
        .unwrap();
    let left = current.x + (current.w - bar_width) / 2 - d.x;
    let top = current.y + (14. * scale) as i32 - d.y;
    let point = |x: i32, y: i32| ((y << 16) | x) as isize;
    let edge = if d.x < 0 { -d.x } else { main_width / 2 };
    let x = edge - 320;
    let y = 450;
    let stub = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("STATIC"),
            null(),
            WS_POPUP | WS_VISIBLE | 6,
            x + d.x - 10,
            d.y,
            main_width + 350,
            y + 390,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!stub.is_null());
    unsafe {
        UpdateWindow(stub);
    }
    wait(150);
    let seq = unsafe { GetClipboardSequenceNumber() };
    let hot = Instant::now();
    unsafe {
        if std::env::args().nth(2).as_deref() == Some("--send-key") {
            let keys = [
                KEYEVENTF_EXTENDEDKEY,
                KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
            ]
            .map(|flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_SNAPSHOT,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
            assert_eq!(SendInput(2, keys.as_ptr(), size_of::<INPUT>() as i32), 2);
        } else {
            PostMessageW(hwnd, WM_HOTKEY, 1, 0);
        }
    }
    until(|| !frozen().is_null() && unsafe { IsWindowVisible(frozen()) } != 0);
    let overlay = frozen();
    println!("Frozen in {:?}", hot.elapsed());
    wait(300);
    let client = rect(overlay);
    assert_eq!(
        (
            client.left,
            client.top,
            client.right - client.left,
            client.bottom - client.top
        ),
        (d.x, d.y, d.w, d.h)
    );
    unsafe {
        DestroyWindow(stub);
    }
    snapshot(
        Target::Region(Area {
            x: left + d.x - 4,
            y: top + d.y - 4,
            w: bar_width + 8,
            h: (98. * scale) as i32 + 8,
        }),
        Path::new("target/ui-toolbar.png"),
        None,
    )
    .unwrap();
    let tool = |offset: f32| {
        let p = point(left + (offset * scale) as i32, top + (26. * scale) as i32);
        unsafe {
            PostMessageW(frozen(), WM_LBUTTONDOWN, 1, p);
            PostMessageW(frozen(), WM_LBUTTONUP, 0, p);
        }
        wait(75);
    };
    let drag = |sx: i32, sy: i32, ex: i32, ey: i32| {
        unsafe {
            PostMessageW(overlay, WM_LBUTTONDOWN, 1, point(x + sx, y + sy));
            PostMessageW(overlay, WM_MOUSEMOVE, 1, point(x + ex, y + ey));
            PostMessageW(overlay, WM_LBUTTONUP, 0, point(x + ex, y + ey));
        }
        wait(130);
    };
    drag(640, 360, 0, 0);
    assert_eq!(unsafe { GetClipboardSequenceNumber() }, seq);
    assert_eq!(files(), before);
    drag(40, 40, 140, 100);
    tool(270.);
    drag(200, 40, 290, 130);
    tool(330.);
    drag(320, 35, 430, 135);
    tool(390.);
    drag(490, 40, 610, 140);
    tool(450.);
    drag(45, 235, 45, 235);
    for ch in "Glimt 4K".encode_utf16() {
        unsafe {
            PostMessageW(overlay, WM_CHAR, ch as usize, 0);
        }
    }
    wait(220);
    assert_eq!(unsafe { GetClipboardSequenceNumber() }, seq);
    assert_eq!(files(), before);
    let save = Instant::now();
    unsafe {
        PostMessageW(overlay, WM_KEYDOWN, 13, 0);
    }
    until(|| unsafe { GetClipboardSequenceNumber() } != seq);
    println!("Enter to clipboard {:?}", save.elapsed());
    let mut clipboard = vec![0u8; 640 * 360 * 3];
    unsafe {
        until(|| OpenClipboard(null_mut()) != 0);
        println!(
            "DIB {} Bitmap {} owner matches {}",
            IsClipboardFormatAvailable(8),
            IsClipboardFormatAvailable(2),
            GetClipboardOwner() == hwnd
        );
        let bitmap = GetClipboardData(2);
        assert!(
            !bitmap.is_null(),
            "Clipboard read failed: {}",
            GetLastError()
        );
        let mut info = BITMAP::default();
        assert_ne!(
            GetObjectW(
                bitmap,
                size_of::<BITMAP>() as i32,
                (&mut info as *mut BITMAP).cast()
            ),
            0
        );
        assert_eq!((info.bmWidth, info.bmHeight), (640, 360));
        let dc = GetDC(null_mut());
        let mut dib = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 640,
                biHeight: -360,
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            360,
            clipboard.as_mut_ptr().cast(),
            &mut dib,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        CloseClipboard();
        assert_eq!(rows, 360);
        for px in clipboard.as_chunks_mut::<3>().0 {
            px.swap(0, 2);
        }
    }
    until(|| !files().is_empty());
    wait(350);
    let png = files().pop().unwrap();
    fs::copy(&png, "target/ui-crop.png").unwrap();
    fs::remove_file(png).unwrap();
    let decoded = encoder()
        .unwrap()
        .args([
            "-i",
            "target/ui-crop.png",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert_eq!(decoded.stdout.len(), 640 * 360 * 3);
    assert!(decoded.stdout == clipboard, "Clipboard and PNG differ");
    println!("All 230400 clipboard pixels match the PNG.");
    let rgb = decoded.stdout.as_chunks::<3>().0;
    assert!(
        rgb.iter()
            .filter(|[r, g, b]| *r > 247 && *g > 247 && *b > 247)
            .count()
            > 180000
    );
    for (x, y, w, h) in [
        (0, 0, 150, 160),
        (175, 0, 125, 160),
        (310, 0, 130, 160),
        (475, 0, 162, 165),
        (0, 200, 440, 150),
    ] {
        let reds = (y..y + h)
            .flat_map(|j| &rgb[j * 640 + x..j * 640 + x + w])
            .filter(|[r, g, b]| *r > 220 && *g < 120 && *b < 145)
            .count();
        println!("red annotation pixels in {x},{y}: {reds}");
        assert!(reds > 60);
    }
    unsafe {
        PostMessageW(hwnd, WM_HOTKEY, 1, 0);
    }
    until(|| !frozen().is_null() && unsafe { IsWindowVisible(frozen()) } != 0);
    wait(250);
    tool(85.);
    until(|| unsafe { IsWindowVisible(hwnd) } != 0);
    assert!(frozen().is_null());
    press(hwnd, 105, 240);
    press(hwnd, 312, 240);
    snap("record");
    press(hwnd, 105, 240);
    press(hwnd, 312, 240);
    press(hwnd, 211, 491);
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
                && (r.bottom - r.top) * 96 / GetDpiForWindow(hwnd) as i32 == 400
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
    press(hwnd, 160, 211);
    until(|| file.with_extension("19MB.mp4").exists() || clip.h264);
    wait(450);
    snap("discord");
    press(hwnd, 345, 211);
    until(|| file.with_extension("gif").exists());
    snap("gif");
    unsafe {
        PostMessageW(hwnd, WM_COMMAND, 2, 0);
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
    fs::remove_dir_all(sandbox).unwrap();
}
