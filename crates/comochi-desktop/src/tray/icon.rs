//! The tray icon: the CoMochi mochi, with a small dot when it is keeping the
//! computer awake (pink) or an agent is stopped (amber).
//!
//! The pictures come from `assets/tray-*.png`, made by `assets/make-assets.py`
//! with a bolder outline so the mochi still reads at 16 pixels.

use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};

/// The mochi at each size Windows asks for, smallest first.
const PICTURES: [(u32, &[u8]); 7] = [
    (16, include_bytes!("../../../../assets/tray-16.png")),
    (20, include_bytes!("../../../../assets/tray-20.png")),
    (24, include_bytes!("../../../../assets/tray-24.png")),
    (32, include_bytes!("../../../../assets/tray-32.png")),
    (40, include_bytes!("../../../../assets/tray-40.png")),
    (48, include_bytes!("../../../../assets/tray-48.png")),
    (64, include_bytes!("../../../../assets/tray-64.png")),
];

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// Nothing going on.
    Plain,
    /// Holding the computer awake.
    Busy,
    /// Waiting for the person.
    Stopped,
}

/// The dot for a look: its colour, or none.
fn dot(look: Look) -> Option<[u8; 3]> {
    match look {
        Look::Plain => None,
        Look::Busy => Some([240, 120, 150]),
        Look::Stopped => Some([245, 166, 35]),
    }
}

/// The mochi as RGBA pixels at `size` (the nearest picture at or above it,
/// scaled), with the look's dot in the bottom right corner.
fn pixels(size: u32, look: Look) -> Vec<[u8; 4]> {
    let (_, bytes) = PICTURES
        .iter()
        .find(|(s, _)| *s >= size)
        .unwrap_or(&PICTURES[PICTURES.len() - 1]);
    let picture = image::load_from_memory(bytes)
        .map(|p| p.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(size, size));
    let picture = if picture.width() == size {
        picture
    } else {
        image::imageops::resize(&picture, size, size, image::imageops::FilterType::Triangle)
    };
    let mut out: Vec<[u8; 4]> = picture.pixels().map(|p| p.0).collect();
    if let Some([r, g, b]) = dot(look) {
        let s = size as f32;
        let (cx, cy, radius) = (s * 0.76, s * 0.76, s * 0.22);
        for (i, pixel) in out.iter_mut().enumerate() {
            let (x, y) = (
                (i as u32 % size) as f32 + 0.5,
                (i as u32 / size) as f32 + 0.5,
            );
            let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
            if d <= radius {
                // A white ring keeps the dot apart from the mochi.
                *pixel = if d > radius - s * 0.07 {
                    [255, 255, 255, 255]
                } else {
                    [r, g, b, 255]
                };
            }
        }
    }
    out
}

pub fn create(look: Look) -> Option<HICON> {
    // SAFETY: plain query.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let rgba = pixels(size as u32, look);
    unsafe {
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let image = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            return None;
        }
        let target = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size * size) as usize);
        for (pixel, [r, g, b, a]) in target.iter_mut().zip(rgba) {
            *pixel =
                (u32::from(a) << 24) | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
        }
        let mask = CreateBitmap(size, size, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: image,
        });
        let _ = DeleteObject(HGDIOBJ(image.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    #[test]
    fn every_look_makes_an_icon_of_the_mochi() {
        for look in [Look::Plain, Look::Busy, Look::Stopped] {
            for size in [16, 20, 32, 48] {
                let p = pixels(size, look);
                assert_eq!(p.len(), (size * size) as usize);
                // Drawn in the middle, see-through in the corner.
                assert!(p[(size * size / 2 + size / 2) as usize][3] > 200, "{size}");
                assert_eq!(p[0][3], 0, "{size}");
            }
            let icon = create(look).expect("an icon");
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
        // The dot shows only when something is going on.
        let corner = |look| pixels(32, look)[(24 * 32 + 24) as usize];
        assert_ne!(corner(Look::Busy), corner(Look::Plain));
        assert_ne!(corner(Look::Stopped), corner(Look::Busy));
    }
}
