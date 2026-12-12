//! Paint known SDR levels on each monitor and read the actual frozen pixels.
use glimt::screen::{monitors, Area, Surface};
use std::ptr::{null, null_mut};
use windows::Win32::Graphics::{
    Direct3D::*,
    Direct3D11::*,
    Dxgi::{Common::*, *},
};
use windows_sys::{
    core::w,
    Win32::{
        Devices::Display::*,
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (mut n, mut m) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut m);
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut n,
            paths.as_mut_ptr(),
            &mut m,
            modes.as_mut_ptr(),
            null_mut(),
        );
        let mut whites = Vec::new();
        for path in paths {
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
            white.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: size_of_val(&white) as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            };
            let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
            color.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: size_of_val(&color) as u32,
                ..white.header
            };
            DisplayConfigGetDeviceInfo(&mut color.header);
            DisplayConfigGetDeviceInfo(&mut white.header);
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of_val(&name) as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            };
            assert_eq!(DisplayConfigGetDeviceInfo(&mut name.header), 0);
            whites.push((
                name.viewGdiDeviceName,
                if color.Anonymous.value & 2 != 0 {
                    white.SDRWhiteLevel.max(1000) as f32 / 1000.
                } else {
                    1.
                },
            ));
            println!(
                "advanced flags {} bits {} white {}",
                color.Anonymous.value, color.bitsPerColorChannel, white.SDRWhiteLevel
            );
        }
        let levels = [0u32, 16, 32, 64, 100, 128, 160, 192, 220, 240, 255];
        let mut patches = vec![];
        let mut gpu = vec![];
        for (mon, _) in monitors() {
            let glimt::screen::Target::Monitor(id) = mon else {
                unreachable!()
            };
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of_val(&info) as u32;
            assert_ne!(GetMonitorInfoW(id as _, &mut info.monitorInfo), 0);
            let reference = whites
                .iter()
                .find(|(name, _)| *name == info.szDevice)
                .unwrap()
                .1;
            let r = mon.bounds().unwrap();
            let (x, y) = (r.x + 100, r.y + 240);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                null(),
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                440,
                64,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            UpdateWindow(hwnd);
            let dc = GetDC(hwnd);
            for (i, &v) in levels.iter().enumerate() {
                let l = i as i32 * 40;
                let brush = CreateSolidBrush(v * 0x010101);
                FillRect(
                    dc,
                    &RECT {
                        left: l,
                        top: 0,
                        right: l + 40,
                        bottom: 64,
                    },
                    brush,
                );
                DeleteObject(brush);
            }
            ReleaseDC(hwnd, dc);
            patches.push((hwnd, x, y));
            for hdr in [false, true] {
                let y = y + if hdr { 160 } else { 80 };
                let h = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    null(),
                    WS_POPUP | WS_VISIBLE,
                    x,
                    y,
                    440,
                    64,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                );
                UpdateWindow(h);
                let desc = DXGI_SWAP_CHAIN_DESC {
                    BufferDesc: DXGI_MODE_DESC {
                        Width: 440,
                        Height: 64,
                        Format: if hdr {
                            DXGI_FORMAT_R16G16B16A16_FLOAT
                        } else {
                            DXGI_FORMAT_B8G8R8A8_UNORM
                        },
                        ..Default::default()
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    OutputWindow: windows::Win32::Foundation::HWND(h),
                    Windowed: true.into(),
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    ..Default::default()
                };
                let (mut chain, mut device, mut ctx) = (None, None, None);
                D3D11CreateDeviceAndSwapChain(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    Default::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&desc),
                    Some(&mut chain),
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )
                .unwrap();
                let chain = chain.unwrap();
                let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
                let mut pixels = [0u32; 440 * 64];
                for (i, p) in pixels.iter_mut().enumerate() {
                    *p = 0xff000000 | (levels[i % 440 / 40] * 0x010101);
                }
                if hdr {
                    let mut fp = vec![0u16; 440 * 64 * 4];
                    for (i, p) in fp.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let s = levels[i % 440 / 40] as f32 / 255.;
                        let f = if s <= 0.04045 {
                            s / 12.92
                        } else {
                            ((s + 0.055) / 1.055).powf(2.4)
                        } * reference;
                        let bits = if f == 0. {
                            0
                        } else {
                            ((f.to_bits() - 0x38000000 + 4096) >> 13) as u16
                        };
                        *p = [bits, bits, bits, 0x3c00];
                    }
                    ctx.unwrap()
                        .UpdateSubresource(&back, 0, None, fp.as_ptr().cast(), 440 * 8, 0);
                } else {
                    ctx.unwrap().UpdateSubresource(
                        &back,
                        0,
                        None,
                        pixels.as_ptr().cast(),
                        440 * 4,
                        0,
                    );
                }
                chain.Present(1, DXGI_PRESENT(0)).ok().unwrap();
                gpu.push(chain);
                patches.push((h, x, y));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        let d = Area::desktop();
        let t = std::time::Instant::now();
        let frame = Surface::freeze(d).unwrap();
        println!("freeze {:?} expected {:?}", t.elapsed(), levels);
        let mut max = 0;
        for (index, (hwnd, x, y)) in patches.into_iter().enumerate() {
            let area = Area {
                x: x - d.x,
                y: y - d.y,
                w: 440,
                h: 64,
            };
            let path = std::path::PathBuf::from(format!("target/check-patch-{index}.png"));
            let canvas = Surface::blank(440, 64).unwrap();
            BitBlt(canvas.dc, 0, 0, 440, 64, frame.dc, area.x, area.y, SRCCOPY);
            canvas
                .cut(Area {
                    x: 0,
                    y: 0,
                    w: 440,
                    h: 64,
                })
                .unwrap()
                .save(&path)
                .unwrap();
            let out = glimt::media::encoder()
                .unwrap()
                .arg("-i")
                .arg(&path)
                .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
                .output()
                .unwrap();
            let png: Vec<_> = (0..11)
                .map(|i| out.stdout[(30 * 440 + 20 + 40 * i) * 3] as u32)
                .collect();
            println!("PNG: {png:?}");
            for (v, w) in levels.iter().zip(png) {
                max = max.max(v.abs_diff(w));
            }
            std::fs::remove_file(path).unwrap();
            DestroyWindow(hwnd);
            let actual: Vec<_> = (0..11)
                .map(|i| GetPixel(frame.dc, x - d.x + 20 + 40 * i, y - d.y + 30) & 255)
                .collect();
            println!("x={x} got {actual:?}");
            for (v, w) in levels.iter().zip(actual) {
                max = max.max(v.abs_diff(w));
            }
        }
        assert!(max <= 3, "max error {max}");
    }
}
