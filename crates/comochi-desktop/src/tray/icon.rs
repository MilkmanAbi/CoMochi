//! The tray icon, drawn in code: a mochi, pink when it is keeping the computer
//! awake or an agent is stopped.

use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

const SIZE: i32 = 32;
/// Samples per pixel in each direction, for smooth edges.
const SAMPLES: i32 = 4;

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// Nothing going on.
    Plain,
    /// Holding the computer awake.
    Busy,
    /// Waiting for the person.
    Stopped,
}

/// The colour at a point of a 1x1 canvas, or `None` outside the shape.
fn colour(x: f32, y: f32, look: Look) -> Option<[u8; 3]> {
    let inside = |cx: f32, cy: f32, rx: f32, ry: f32| {
        ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
    };
    // A soft dome with a flat bottom.
    if !(inside(0.5, 0.56, 0.47, 0.40) && y < 0.90) {
        return None;
    }
    // Eyes.
    if inside(0.36, 0.55, 0.05, 0.07) || inside(0.64, 0.55, 0.05, 0.07) {
        return Some([60, 42, 48]);
    }
    Some(match look {
        Look::Plain => [250, 244, 236],
        Look::Busy => [255, 184, 196],
        Look::Stopped => [255, 196, 92],
    })
}

pub fn create(look: Look) -> Option<HICON> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let image = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            return None;
        }
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (SIZE * SIZE) as usize);
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let (px, py) = (i as i32 % SIZE, i as i32 / SIZE);
            let mut sum = [0u32; 3];
            let mut covered = 0;
            for s in 0..SAMPLES * SAMPLES {
                let at =
                    |p: i32, n: i32| (p as f32 + (n as f32 + 0.5) / SAMPLES as f32) / SIZE as f32;
                if let Some(c) = colour(at(px, s % SAMPLES), at(py, s / SAMPLES), look) {
                    covered += 1;
                    for (total, part) in sum.iter_mut().zip(c) {
                        *total += u32::from(part);
                    }
                }
            }
            // Icons take colour premultiplied by opacity.
            let all = (SAMPLES * SAMPLES) as u32;
            let alpha = covered * 255 / all;
            let [r, g, b] = sum.map(|v| v / all);
            *pixel = (alpha << 24) | (r << 16) | (g << 8) | b;
        }
        let mask = CreateBitmap(SIZE, SIZE, 1, 1, None);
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
    fn every_look_makes_an_icon_with_a_shape() {
        for look in [Look::Plain, Look::Busy, Look::Stopped] {
            assert!(colour(0.5, 0.5, look).is_some());
            assert!(colour(0.02, 0.02, look).is_none());
            let icon = create(look).expect("an icon");
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
    }
}
