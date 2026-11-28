//! Reading text from pixels with the OCR built into Windows: for what has no
//! accessibility tree, such as pictures, scanned letters, canvases and remote
//! desktops. It runs on the computer; nothing is sent anywhere.

use comochi_core::model::Rect;
use comochi_core::platform::Shot;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// Lines of text with their boxes, in the shot's pixels.
pub fn read(shot: &Shot) -> Result<Vec<(String, Rect)>, String> {
    // Its own thread, in the free-threaded apartment, so waiting for the
    // result cannot block the caller's message handling.
    let (width, height, rgb) = (shot.width, shot.height, shot.rgb.clone());
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let result = recognise(width, height, &rgb);
        unsafe { CoUninitialize() };
        result
    })
    .join()
    .map_err(|_| "text reading failed".to_string())?
}

fn recognise(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<(String, Rect)>, String> {
    let failed = |e: windows::core::Error| format!("text reading failed: {}", e.message());
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| {
        "unsupported: no Windows language with text recognition is installed".to_string()
    })?;
    // Too large a picture is refused; shrink it, and scale the boxes back.
    let most = OcrEngine::MaxImageDimension().map_err(failed)?.max(1);
    let shrink = (f64::from(most) / f64::from(width.max(height))).min(1.0);
    let (w, h) = (
        ((f64::from(width) * shrink) as u32).max(1),
        ((f64::from(height) * shrink) as u32).max(1),
    );
    let image = image::RgbImage::from_raw(width, height, rgb.to_vec())
        .ok_or("capture had an unexpected size")?;
    let image = if shrink < 1.0 {
        image::imageops::resize(&image, w, h, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let bgra: Vec<u8> = image
        .pixels()
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    let buffer = CryptographicBuffer::CreateFromByteArray(&bgra).map_err(failed)?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
        BitmapAlphaMode::Ignore,
    )
    .map_err(failed)?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(failed)?
        .join()
        .map_err(failed)?;
    let mut lines = Vec::new();
    for line in result.Lines().map_err(failed)? {
        let text = line.Text().map_err(failed)?.to_string();
        let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for word in line.Words().map_err(failed)? {
            let box_ = word.BoundingRect().map_err(failed)?;
            l = l.min(box_.X);
            t = t.min(box_.Y);
            r = r.max(box_.X + box_.Width);
            b = b.max(box_.Y + box_.Height);
        }
        if text.trim().is_empty() || l > r {
            continue;
        }
        let back = |v: f32| (f64::from(v) / shrink).round() as i32;
        lines.push((
            text,
            Rect {
                x: back(l),
                y: back(t),
                w: back(r - l).max(1),
                h: back(b - t).max(1),
            },
        ));
    }
    Ok(lines)
}
