//! A bitmap with an alpha channel, and putting it on a layered window.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub struct Canvas {
    pub dc: HDC,
    pub size: (i32, i32),
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
}

impl Canvas {
    pub fn new(size: (i32, i32)) -> windows::core::Result<Canvas> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0,
                biHeight: -size.1,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            Ok(Canvas {
                dc,
                size,
                before: SelectObject(dc, HGDIOBJ(bitmap.0)),
                bitmap,
                bits: bits.cast(),
            })
        }
    }

    /// Shows it at a place on screen, `alpha` of 255 being solid.
    pub fn show(&self, window: HWND, at: (i32, i32), alpha: u8) -> windows::core::Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE {
            cx: self.size.0,
            cy: self.size.1,
        };
        unsafe {
            UpdateLayeredWindow(
                window,
                None,
                Some(&POINT { x: at.0, y: at.1 }),
                Some(&size),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    /// Its pixels as ordinary (not premultiplied) RGBA.
    pub fn picture(&self) -> image::RgbaImage {
        let count = (self.size.0 * self.size.1 * 4) as usize;
        // SAFETY: the bitmap is this large and lives as long as the canvas.
        let raw = unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, count)
        };
        image::RgbaImage::from_fn(self.size.0 as u32, self.size.1 as u32, |x, y| {
            let at = ((y * self.size.0 as u32 + x) * 4) as usize;
            let a = u32::from(raw[at + 3]);
            let plain = |v: u8| (u32::from(v) * 255).checked_div(a).unwrap_or(0).min(255) as u8;
            image::Rgba([
                plain(raw[at + 2]),
                plain(raw[at + 1]),
                plain(raw[at]),
                a as u8,
            ])
        })
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}
