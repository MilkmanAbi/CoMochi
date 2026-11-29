//! Pixels of one window, even when it is covered by others, together with its
//! open dialogs and menus: an error box over a save dialog is part of what the
//! agent has to see.

use crate::win;
use comochi_core::platform::{Settle, Shot};
use comochi_core::Rect;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic};

/// Asks DWM for the composed content, including GPU-drawn surfaces.
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
/// Largest picture side; anything bigger is not a real window.
const MAX_SIDE: i32 = 16384;
/// Where the window and its dialogs leave a gap.
const BACKDROP: [u8; 3] = [32, 32, 32];

/// One window's own pixels, cut to its visible frame: RGB rows and the frame.
fn print(window: HWND) -> Result<(Vec<u8>, Rect), String> {
    if unsafe { IsIconic(window) }.as_bool() {
        return Err("window is minimized, so it has no pixels (state still works)".into());
    }
    let mut full = RECT::default();
    unsafe { GetWindowRect(window, &mut full) }.map_err(|e| e.message())?;
    let (w, h) = (full.right - full.left, full.bottom - full.top);
    if w <= 0 || h <= 0 || w > MAX_SIDE || h > MAX_SIDE {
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
    let placed = Rect {
        x: full.left + crop.x,
        y: full.top + crop.y,
        w: crop.w,
        h: crop.h,
    };
    Ok((rgb, placed))
}

/// The window with its open dialogs and menus drawn over it where they are on
/// screen. The picture grows to take in dialogs that reach past the window.
pub fn window(window: HWND) -> Result<Shot, String> {
    let (rgb, frame) = print(window)?;
    if rgb.iter().all(|&b| b == 0) {
        return Err("capture came back blank (this window type is not supported yet)".into());
    }
    // Popups come top first; paint from the bottom up.
    let mut layers = vec![(rgb, frame)];
    for popup in win::popups_of(window).into_iter().rev() {
        if let Ok(layer) = print(popup) {
            if layer.1.w > 0 && layer.1.h > 0 {
                layers.push(layer);
            }
        }
    }
    if layers.len() == 1 {
        let (rgb, frame) = layers.pop().expect("the window");
        return Ok(Shot {
            width: frame.w as u32,
            height: frame.h as u32,
            rgb,
            origin: (frame.x, frame.y),
        });
    }
    Ok(compose(&layers))
}

/// Layers painted in order onto one picture that covers them all.
fn compose(layers: &[(Vec<u8>, Rect)]) -> Shot {
    let left = layers.iter().map(|(_, r)| r.x).min().unwrap_or(0);
    let top = layers.iter().map(|(_, r)| r.y).min().unwrap_or(0);
    let right = layers.iter().map(|(_, r)| r.x + r.w).max().unwrap_or(0);
    let bottom = layers.iter().map(|(_, r)| r.y + r.h).max().unwrap_or(0);
    let width = (right - left).clamp(1, MAX_SIDE);
    let height = (bottom - top).clamp(1, MAX_SIDE);
    let mut canvas: Vec<u8> = BACKDROP
        .iter()
        .copied()
        .cycle()
        .take((width * height * 3) as usize)
        .collect();
    for (rgb, r) in layers {
        let (dx, dy) = (r.x - left, r.y - top);
        for row in 0..r.h {
            let y = dy + row;
            if y < 0 || y >= height {
                continue;
            }
            // Columns of this row that fall inside the canvas.
            let from = (-dx).max(0);
            let to = r.w.min(width - dx);
            if from >= to {
                continue;
            }
            let source = ((row * r.w + from) * 3) as usize;
            let target = ((y * width + dx + from) * 3) as usize;
            let count = ((to - from) * 3) as usize;
            canvas[target..target + count].copy_from_slice(&rgb[source..source + count]);
        }
    }
    Shot {
        width: width as u32,
        height: height as u32,
        rgb: canvas,
        origin: (left, top),
    }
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

/// Samples are this many pixels apart: one new character still shows.
const EVERY: usize = 2;

/// Brightness every `EVERY` pixels, row by row, and the number of columns.
struct Sample {
    values: Vec<u8>,
    columns: usize,
    size: (u32, u32),
}

fn sample(window: HWND, area: Option<RECT>) -> Option<Sample> {
    let shot = self::window(window).ok()?;
    let (w, h) = (shot.width as i32, shot.height as i32);
    // The part of the picture to watch: `area` (screen pixels) where it lies
    // inside the picture, else all of it.
    let (left, top, right, bottom) = area
        .map(|a| {
            (
                (a.left - shot.origin.0).clamp(0, w),
                (a.top - shot.origin.1).clamp(0, h),
                (a.right - shot.origin.0).clamp(0, w),
                (a.bottom - shot.origin.1).clamp(0, h),
            )
        })
        .filter(|(l, t, r, b)| r - l >= 16 && b - t >= 16)
        .unwrap_or((0, 0, w, h));
    let columns = ((right - left) as usize).div_ceil(EVERY);
    let mut values = Vec::with_capacity(columns * ((bottom - top) as usize).div_ceil(EVERY));
    for y in (top..bottom).step_by(EVERY) {
        for x in (left..right).step_by(EVERY) {
            let i = ((y * w + x) * 3) as usize;
            let rgb = &shot.rgb[i..i + 3];
            values.push(((u16::from(rgb[0]) + u16::from(rgb[1]) + u16::from(rgb[2])) / 3) as u8);
        }
    }
    Some(Sample {
        values,
        columns,
        size: (shot.width, shot.height),
    })
}

/// Something other than a blinking caret changed: a caret is one thin
/// upright line, while even one new character is a few columns wide.
fn changed(a: &Sample, b: &Sample) -> bool {
    if a.size != b.size || a.values.len() != b.values.len() {
        return true;
    }
    let (mut count, mut left, mut right) = (0usize, usize::MAX, 0usize);
    for (i, (x, y)) in a.values.iter().zip(&b.values).enumerate() {
        if x.abs_diff(*y) > 24 {
            count += 1;
            let column = i % a.columns.max(1);
            left = left.min(column);
            right = right.max(column);
        }
    }
    count >= 2 && right - left >= 2
}

/// Waits until the window looks the same for `gap`, after at least `minimum`.
/// False if it was still changing at `maximum`. Only the area around the
/// focused element is watched when there is one, so spinners and animations
/// elsewhere in the window do not keep it waiting.
pub fn wait_unchanged(window: HWND, timing: Settle, before: f64) -> bool {
    let start = Instant::now();
    let (pid, _) = win::pid_and_thread(window);
    let area = crate::act::text::focused_area(pid);
    // Some apps do not redraw while they work through input (an editor built
    // on a web page draws once it is done), so the app's processor use counts
    // too: still busy is not settled, however still the picture.
    let family = crate::process::family_of(pid);
    let mut cpu = crate::process::cpu_time(&family);
    let mut tick = Instant::now();
    let mut last = sample(window, area);
    let mut same_since = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(60));
        let now = sample(window, area);
        let moved = match (&last, &now) {
            (Some(a), Some(b)) => changed(a, b),
            (None, None) => false,
            _ => true,
        };
        let used = crate::process::cpu_time(&family);
        // Work beyond what the app was doing anyway before the input.
        let busy = used.saturating_sub(cpu).as_secs_f64()
            > (before + BUSY_SHARE) * tick.elapsed().as_secs_f64();
        cpu = used;
        tick = Instant::now();
        if moved || busy {
            same_since = Instant::now();
        }
        last = now;
        let elapsed = start.elapsed();
        if elapsed >= timing.minimum && same_since.elapsed() >= timing.gap {
            return true;
        }
        if elapsed >= timing.maximum {
            return false;
        }
    }
}

/// Above this share of one processor core, beyond what it used before the
/// input, an app is still working.
const BUSY_SHARE: f64 = 0.5;
/// How long the app is watched before input, to know its usual load.
const BASELINE: Duration = Duration::from_millis(80);

/// The share of one processor core the window's app (all its processes) uses
/// now, measured over a moment: its load before input is sent.
pub fn busy_share(window: HWND) -> f64 {
    let (pid, _) = win::pid_and_thread(window);
    let family = crate::process::family_of(pid);
    let start = Instant::now();
    let before = crate::process::cpu_time(&family);
    std::thread::sleep(BASELINE);
    let after = crate::process::cpu_time(&family);
    after.saturating_sub(before).as_secs_f64() / start.elapsed().as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::{changed, compose, wait_unchanged};
    use comochi_core::platform::Settle;
    use comochi_core::Rect;
    use std::time::{Duration, Instant};

    /// A window that keeps redrawing for about two seconds, as an app working
    /// through typed text does: the wait holds until it is done. Opens a test
    /// window without taking focus:
    /// `cargo build -p comochi-testapp && cargo test -p comochi-win -- --ignored`
    #[test]
    #[ignore = "opens a test window on this desktop"]
    fn waits_until_a_slow_window_stops_changing() {
        let folder = std::env::temp_dir().join(format!("comochi slow {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("slow.log");
        let program = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|folder| folder.join("comochi-testapp.exe"))
            .find(|path| path.exists())
            .expect("build comochi-testapp first");
        let mut child = std::process::Command::new(program)
            .args([
                log.to_string_lossy().as_ref(),
                "slow paint test",
                "slowpaint",
            ])
            .spawn()
            .unwrap();
        let start = Instant::now();
        while std::fs::read_to_string(&log).map_or(true, |t| !t.contains("ready")) {
            assert!(start.elapsed() < Duration::from_secs(15), "never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        let window = crate::win::list()
            .into_iter()
            .find(|w| w.title == "slow paint test")
            .expect("its window");
        let began = Instant::now();
        let quiet = wait_unchanged(
            crate::win::handle(window.id),
            Settle {
                minimum: Duration::from_millis(120),
                gap: Duration::from_millis(350),
                maximum: Duration::from_secs(10),
            },
            0.0,
        );
        let waited = began.elapsed();
        let done = std::fs::read_to_string(&log)
            .unwrap()
            .contains("slowpaint:done");
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(folder);
        assert!(quiet, "still changing after {waited:?}");
        assert!(
            done,
            "returned after {waited:?}, before the window finished"
        );
        assert!(waited >= Duration::from_millis(1200), "{waited:?}");
    }

    /// An app that is always busy (a playing video) is not "still working"
    /// once its load from before the input is taken into account.
    #[test]
    #[ignore = "opens a test window on this desktop"]
    fn an_app_that_is_always_busy_settles_against_its_own_load() {
        let folder = std::env::temp_dir().join(format!("comochi busy {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("busy.log");
        let program = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|folder| folder.join("comochi-testapp.exe"))
            .find(|path| path.exists())
            .expect("build comochi-testapp first");
        let mut child = std::process::Command::new(program)
            .args([log.to_string_lossy().as_ref(), "busy app test", "busy"])
            .spawn()
            .unwrap();
        let start = Instant::now();
        while std::fs::read_to_string(&log).map_or(true, |t| !t.contains("ready")) {
            assert!(start.elapsed() < Duration::from_secs(15), "never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        let window = crate::win::list()
            .into_iter()
            .find(|w| w.title == "busy app test")
            .expect("its window");
        let handle = crate::win::handle(window.id);
        let timing = Settle {
            minimum: Duration::from_millis(120),
            gap: Duration::from_millis(350),
            maximum: Duration::from_secs(2),
        };
        let load = super::busy_share(handle);
        let without = wait_unchanged(handle, timing, 0.0);
        let began = Instant::now();
        let with = wait_unchanged(handle, timing, load);
        let waited = began.elapsed();
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(folder);
        assert!(load > 0.6, "the test app was not busy: {load}");
        assert!(!without, "an always-busy app looked settled");
        assert!(with, "still busy against its own load ({load})");
        assert!(waited < Duration::from_millis(1500), "{waited:?}");
    }

    #[test]
    fn a_caret_is_not_a_change_but_one_new_character_is() {
        let columns = 100;
        let blank = || super::Sample {
            values: vec![200u8; columns * 100],
            columns,
            size: (200, 200),
        };
        let before = blank();
        // A caret: one column, ten rows.
        let mut caret = blank();
        for row in 10..20 {
            caret.values[row * columns + 40] = 0;
        }
        assert!(!changed(&before, &caret));
        // One small character: three columns by four rows.
        let mut letter = blank();
        for row in 10..14 {
            for column in 50..53 {
                letter.values[row * columns + column] = 0;
            }
        }
        assert!(changed(&before, &letter));
        let mut resized = blank();
        resized.size = (201, 200);
        assert!(changed(&before, &resized));
    }

    #[test]
    fn dialogs_are_drawn_over_the_window_and_may_reach_past_it() {
        let window = (
            vec![10u8; 4 * 2 * 3],
            Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 2,
            },
        );
        // A dialog over the right half that sticks out one row below.
        let dialog = (
            vec![99u8; 2 * 2 * 3],
            Rect {
                x: 2,
                y: 1,
                w: 2,
                h: 2,
            },
        );
        let shot = compose(&[window, dialog]);
        assert_eq!((shot.width, shot.height, shot.origin), (4, 3, (0, 0)));
        let pixel = |x: usize, y: usize| shot.rgb[(y * 4 + x) * 3];
        assert_eq!(pixel(0, 0), 10);
        assert_eq!(pixel(3, 1), 99);
        assert_eq!(pixel(2, 2), 99);
        // Below the window, beside the dialog: the backdrop.
        assert_eq!(pixel(0, 2), 32);
    }
}
