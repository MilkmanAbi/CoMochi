//! Shows message cards in this process and saves what one of them looks like.
//! Usage: card_probe <out.bmp>

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use comochi_core::notify::{Kind, Notice};
    use std::time::Duration;
    comochi_win::init().expect("init");
    let out = std::env::args().nth(1).expect("an output path");
    let notice = |id, kind, text: &str, options: &[&str], percent| Notice {
        id,
        kind,
        text: text.into(),
        percent,
        options: options.iter().map(|o| o.to_string()).collect(),
        sound: false,
        speak: false,
    };
    comochi_win::notice::show(&notice(
        1,
        Kind::Progress,
        "Finding the photos from your birthday",
        &[],
        Some(40),
    ))
    .unwrap();
    comochi_win::notice::show(&notice(
        2,
        Kind::Ask,
        "I found 12 photos. Shall I put them in a new folder called Birthday?",
        &["Yes, please", "No, leave them"],
        None,
    ))
    .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let card = comochi_win::win::all_top_level()
        .into_iter()
        .find(|w| comochi_win::win::class_name(*w) == "CoMochiCard")
        .expect("a card");
    let shot = if std::env::args().nth(2).as_deref() == Some("screen") {
        screen_of(card)
    } else {
        comochi_win::capture::window(card).expect("a picture")
    };
    // A plain 24-bit bitmap file, bottom-up.
    let (w, h) = (shot.width as usize, shot.height as usize);
    let row = (w * 3).div_ceil(4) * 4;
    let mut file = Vec::new();
    let size = 54 + row * h;
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&(size as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&(w as i32).to_le_bytes());
    file.extend_from_slice(&(h as i32).to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&24u16.to_le_bytes());
    file.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 3;
            file.extend_from_slice(&[shot.rgb[i + 2], shot.rgb[i + 1], shot.rgb[i]]);
        }
        file.extend(std::iter::repeat_n(0, row - w * 3));
    }
    std::fs::write(&out, file).unwrap();
    println!("saved {w}x{h} to {out}");
    std::thread::sleep(Duration::from_secs(4));
}

/// What the screen itself shows where the card is.
#[cfg(windows)]
fn screen_of(window: windows::Win32::Foundation::HWND) -> comochi_core::platform::Shot {
    use windows::Win32::Graphics::Gdi::*;
    let r = comochi_win::win::frame_rect(window);
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, r.w, r.h);
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let _ = BitBlt(dc, 0, 0, r.w, r.h, Some(screen), r.x, r.y, SRCCOPY);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: r.w,
                biHeight: -r.h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (r.w * r.h * 4) as usize];
        GetDIBits(
            dc,
            bitmap,
            0,
            r.h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        let rgb = bgra.chunks(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        comochi_core::platform::Shot {
            width: r.w as u32,
            height: r.h as u32,
            rgb,
            origin: (r.x, r.y),
        }
    }
}
