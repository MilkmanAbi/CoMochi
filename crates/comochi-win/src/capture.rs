//! Pixels of one window, even when it is covered by others.

use crate::win;
use comochi_core::platform::Shot;
use comochi_core::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic};

/// Asks DWM for the composed content, including GPU-drawn surfaces.
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

pub fn window(window: HWND) -> Result<Shot, String> {
    if unsafe { IsIconic(window) }.as_bool() {
        return Err("window is minimized, so it has no pixels (state still works)".into());
    }
    let mut full = RECT::default();
    unsafe { GetWindowRect(window, &mut full) }.map_err(|e| e.message())?;
    let (w, h) = (full.right - full.left, full.bottom - full.top);
    if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
        return Err("window has no visible area".into());
    }

    let pixels = unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let result = match bitmap {
            Ok(bitmap) if !bits.is_null() => {
                let old = SelectObject(dc, HGDIOBJ(bitmap.0));
                let printed = PrintWindow(window, dc, PW_RENDERFULLCONTENT).as_bool();
                let _ = GdiFlush();
                let data = printed.then(|| {
                    std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec()
                });
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                data.ok_or_else(|| "the window refused to draw itself".to_string())
            }
            _ => Err("could not allocate a bitmap".to_string()),
        };
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        result?
    };

    // Trim the invisible resize border around the frame.
    let frame = win::frame_rect(window);
    let crop = inside(frame, full);
    let mut rgb = Vec::with_capacity((crop.w * crop.h * 3) as usize);
    for y in crop.y..crop.y + crop.h {
        let start = ((y * w + crop.x) * 4) as usize;
        for bgra in pixels[start..start + (crop.w * 4) as usize]
            .as_chunks::<4>()
            .0
        {
            rgb.extend_from_slice(&[bgra[2], bgra[1], bgra[0]]);
        }
    }
    if rgb.iter().all(|&b| b == 0) {
        return Err("capture came back blank (this window type is not supported yet)".into());
    }
    Ok(Shot {
        width: crop.w as u32,
        height: crop.h as u32,
        rgb,
        origin: (full.left + crop.x, full.top + crop.y),
    })
}

/// `frame` relative to `full`, clamped to it.
fn inside(frame: Rect, full: RECT) -> Rect {
    let (w, h) = (full.right - full.left, full.bottom - full.top);
    let x = (frame.x - full.left).clamp(0, w - 1);
    let y = (frame.y - full.top).clamp(0, h - 1);
    Rect {
        x,
        y,
        w: if frame.w > 0 {
            frame.w.min(w - x)
        } else {
            w - x
        },
        h: if frame.h > 0 {
            frame.h.min(h - y)
        } else {
            h - y
        },
    }
}
