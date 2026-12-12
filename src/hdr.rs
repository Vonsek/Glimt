//! Read linear scRGB before the legacy desktop capture path clips HDR highlights.
use crate::screen::Area;
use std::ptr::null_mut;
use windows::{
    core::Interface,
    Win32::Graphics::{
        Direct3D::*,
        Direct3D11::*,
        Dxgi::{Common::*, *},
    },
};
use windows_sys::Win32::{Devices::Display::*, Graphics::Gdi::*};

fn to_byte(half: u16, white: f32) -> u8 {
    if half == 0 || half >= 0x7c00 {
        return 0;
    }
    let bits = (half as u32) << 13;
    let linear = if half < 1024 {
        half as f32 / 16777216.
    } else {
        f32::from_bits(bits + 0x38000000)
    };
    let v = (linear / white).min(1.);
    let srgb = if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    };
    (srgb * 255.).round() as u8
}

unsafe fn displays() -> Vec<([u16; 32], u32)> {
    let (mut n, mut m) = (0, 0);
    if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut m) != 0 {
        return vec![];
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
    if QueryDisplayConfig(
        QDC_ONLY_ACTIVE_PATHS,
        &mut n,
        paths.as_mut_ptr(),
        &mut m,
        modes.as_mut_ptr(),
        null_mut(),
    ) != 0
    {
        return vec![];
    }
    let mut result = Vec::new();
    for p in paths.into_iter().take(n as usize) {
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        white.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            size: size_of_val(&white) as u32,
            adapterId: p.targetInfo.adapterId,
            id: p.targetInfo.id,
        };
        let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of_val(&name) as u32,
            adapterId: p.sourceInfo.adapterId,
            id: p.sourceInfo.id,
        };
        let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        color.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: size_of_val(&color) as u32,
            ..white.header
        };
        if DisplayConfigGetDeviceInfo(&mut color.header) == 0
            && color.Anonymous.value & 2 != 0
            && DisplayConfigGetDeviceInfo(&mut white.header) == 0
            && white.SDRWhiteLevel >= 1000
            && DisplayConfigGetDeviceInfo(&mut name.header) == 0
        {
            result.push((name.viewGdiDeviceName, white.SDRWhiteLevel));
        }
    }
    result
}

unsafe fn device(
    adapter: &IDXGIAdapter1,
) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut dev, mut ctx) = (None, None);
    D3D11CreateDevice(
        adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        Default::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut dev),
        None,
        Some(&mut ctx),
    )?;
    Ok((
        dev.ok_or_else(windows::core::Error::empty)?,
        ctx.ok_or_else(windows::core::Error::empty)?,
    ))
}

struct Capture {
    output: IDXGIOutputDuplication,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    x: i32,
    y: i32,
    white: u32,
}
impl Capture {
    unsafe fn draw(&self, dst: HDC) -> windows::core::Result<()> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        self.output
            .AcquireNextFrame(300, &mut info, &mut resource)?;
        let frame: ID3D11Texture2D = resource.ok_or_else(windows::core::Error::empty)?.cast()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        frame.GetDesc(&mut desc);
        if desc.Format != DXGI_FORMAT_R16G16B16A16_FLOAT {
            return Err(windows::core::Error::empty());
        }
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        self.dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.ok_or_else(windows::core::Error::empty)?;
        self.ctx.CopyResource(&staging, &frame);
        self.output.ReleaseFrame()?;
        let lut: Vec<u8> = (0..=u16::MAX)
            .map(|h| to_byte(h, self.white as f32 / 1000.))
            .collect();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let (w, h) = (desc.Width as usize, desc.Height as usize);
        let mut pixels = vec![0u32; w * h];
        for (i, dest) in pixels.chunks_exact_mut(w).enumerate() {
            let src = std::slice::from_raw_parts(
                mapped
                    .pData
                    .add(i * mapped.RowPitch as usize)
                    .cast::<[u16; 4]>(),
                w,
            );
            for (px, &[r, g, b, _]) in dest.iter_mut().zip(src) {
                *px = u32::from_le_bytes([lut[b as usize], lut[g as usize], lut[r as usize], 255]);
            }
        }
        self.ctx.Unmap(&staging, 0);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        if SetDIBitsToDevice(
            dst,
            self.x,
            self.y,
            desc.Width,
            desc.Height,
            0,
            0,
            0,
            desc.Height,
            pixels.as_ptr().cast(),
            &bmi,
            DIB_RGB_COLORS,
        ) == 0
        {
            return Err(windows::core::Error::from_thread());
        }
        Ok(())
    }
}

pub(crate) unsafe fn paint(dst: HDC, area: Area, legacy: impl Fn() -> bool) -> bool {
    let config = displays();
    if config.is_empty() {
        return legacy();
    }
    let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
        return legacy();
    };
    let mut jobs = vec![];
    for a in 0.. {
        let Ok(adapter) = factory.EnumAdapters1(a) else {
            break;
        };
        let mut pair = None;
        for i in 0.. {
            let Ok(out) = adapter.EnumOutputs(i) else {
                break;
            };
            let Ok(out) = out.cast::<IDXGIOutput6>() else {
                continue;
            };
            let Ok(d) = out.GetDesc1() else {
                continue;
            };
            let Some(&(_, white)) = config.iter().find(|(name, _)| name == &d.DeviceName) else {
                continue;
            };
            let r = d.DesktopCoordinates;
            if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                || d.Rotation != DXGI_MODE_ROTATION_IDENTITY
                || r.right <= area.x
                || r.bottom <= area.y
                || r.left >= area.x + area.w
                || r.top >= area.y + area.h
            {
                continue;
            }
            if pair.is_none() {
                pair = device(&adapter).ok();
            }
            let Some((dev, ctx)) = &pair else {
                break;
            };
            if let Ok(output) = out.DuplicateOutput1(
                dev,
                0,
                &[DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM],
            ) {
                jobs.push(Capture {
                    output,
                    dev: dev.clone(),
                    ctx: ctx.clone(),
                    x: r.left - area.x,
                    y: r.top - area.y,
                    white,
                });
            }
        }
    }
    let all_hdr = !jobs.is_empty() && jobs.len() == crate::screen::monitors().len();
    if all_hdr {
        PatBlt(dst, 0, 0, area.w, area.h, BLACKNESS);
    } else if !legacy() {
        return false;
    }
    for job in jobs {
        if let Err(e) = job.draw(dst) {
            eprintln!("Using legacy desktop capture for this display: {e}");
            if all_hdr {
                return legacy();
            }
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hdr_reference_white_and_midtones() {
        assert_eq!(to_byte(0x3c00, 1.), 255);
        assert_eq!(to_byte(0x4600, 6.), 255);
        assert_eq!(to_byte(0x3c00, 6.), 113);
        assert_eq!(to_byte(0x4200, 6.), 188);
        assert_eq!(to_byte(0xbc00, 6.), 0);
    }
}
