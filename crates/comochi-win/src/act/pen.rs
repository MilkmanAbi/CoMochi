//! Pen strokes, through a synthetic pen (Windows 10 1809 and later). Works
//! without a pen or touch screen; apps see a real pen, with pressure, so ink
//! apps, signature boxes and drawing programs take it as handwriting.
//!
//! The same rules as fingers apply: every point inside the window, which must
//! be in front, and the pen lifts if another window comes to the front.

use super::real::ensure_front;
use super::touch::{in_front, inside};
use crate::magnify;
use crate::win;
use comochi_core::model::Rect;
use comochi_core::platform::{Acted, Point, Refusal};
use std::sync::OnceLock;
use std::time::Duration;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, HSYNTHETICPOINTERDEVICE, POINTER_FEEDBACK_DEFAULT,
    POINTER_TYPE_INFO,
};
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
    POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_PEN_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{PEN_MASK_PRESSURE, PT_PEN};

/// Time between pen reports while it moves. Real only with the fine timer:
/// Windows otherwise sleeps in steps of about 15.6 ms.
const FRAME: Duration = Duration::from_millis(4);
/// Longest move between two reports, in pixels: smooth lines, not segments.
/// With `FRAME`, about `PEN_PIXELS_PER_SECOND` in comochi-core.
const STEP: f64 = 6.0;
/// Full pressure is 1024; a firm, even line.
const PRESSURE: u32 = 600;

/// The synthetic pen, made once and kept for the life of the process.
fn device() -> Result<HSYNTHETICPOINTERDEVICE, Refusal> {
    static DEVICE: OnceLock<Option<usize>> = OnceLock::new();
    DEVICE
        .get_or_init(|| {
            unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT) }
                .ok()
                .map(|d| d.0 as usize)
        })
        .map(|d| HSYNTHETICPOINTERDEVICE(d as *mut _))
        .ok_or_else(|| Refusal::new("unsupported", "Windows refused pen input here"))
}

fn report(at: Point, flags: POINTER_FLAGS, pressure: u32, area: Rect) -> Result<(), Refusal> {
    // The pen reaches only what the magnified screen shows.
    magnify::fit(area);
    let mut pen = POINTER_PEN_INFO::default();
    pen.pointerInfo.pointerType = PT_PEN;
    pen.pointerInfo.ptPixelLocation = POINT { x: at.0, y: at.1 };
    pen.pointerInfo.pointerFlags = flags;
    pen.penMask = PEN_MASK_PRESSURE;
    pen.pressure = pressure;
    let mut info = POINTER_TYPE_INFO {
        r#type: PT_PEN,
        ..Default::default()
    };
    info.Anonymous.penInfo = pen;
    unsafe { InjectSyntheticPointerInput(device()?, &[info]) }
        .map_err(|e| Refusal::new("blocked", format!("pen input refused: {}", e.message())))
}

/// Every point along the stroke, no more than `STEP` apart.
fn path(points: &[Point]) -> Vec<Point> {
    let mut out = vec![points[0]];
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = (((b.0 - a.0).pow(2) + (b.1 - a.1).pow(2)) as f64).sqrt();
        let steps = (length / STEP).ceil().max(1.0) as i32;
        for i in 1..=steps {
            let k = f64::from(i) / f64::from(steps);
            out.push((
                a.0 + ((b.0 - a.0) as f64 * k).round() as i32,
                a.1 + ((b.1 - a.1) as f64 * k).round() as i32,
            ));
        }
    }
    out
}

fn stroke(
    window: windows::Win32::Foundation::HWND,
    points: &[Point],
    area: Rect,
) -> Result<(), Refusal> {
    let path = path(points);
    let hover = POINTER_FLAG_INRANGE | POINTER_FLAG_UPDATE;
    let touching = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    // Come into range above the start, as a hand would.
    report(path[0], hover, 0, area)?;
    std::thread::sleep(FRAME);
    report(path[0], touching | POINTER_FLAG_DOWN, PRESSURE, area)?;
    let mut result = Ok(());
    for &at in &path[1..] {
        std::thread::sleep(FRAME);
        if !in_front(window) {
            result = Err(Refusal::new(
                "interrupted",
                "another window came to the front",
            ));
            break;
        }
        if let Err(e) = report(at, touching | POINTER_FLAG_UPDATE, PRESSURE, area) {
            result = Err(e);
            break;
        }
    }
    let end = *path.last().expect("a point");
    std::thread::sleep(FRAME);
    // Always lift the pen and take it out of range.
    report(end, POINTER_FLAG_INRANGE | POINTER_FLAG_UP, 0, area)?;
    std::thread::sleep(FRAME);
    report(end, POINTER_FLAG_UPDATE, 0, area)?;
    result
}

pub fn draw(window: windows::Win32::Foundation::HWND, strokes: &[Vec<Point>]) -> Acted {
    device()?;
    ensure_front(window)?;
    for &(x, y) in strokes.iter().flatten() {
        if !inside(window, (x, y)) {
            return Err(Refusal::new("outside", "the pen would leave the window"));
        }
        if !win::belongs_to(win::about_to_press(x, y), window) {
            return Err(Refusal::new("covered", "another window is over that point"));
        }
    }
    let area = magnify::around(strokes.iter().flatten().copied());
    let _fine = super::FineTimer::new();
    for (i, points) in strokes.iter().enumerate() {
        if points.is_empty() {
            continue;
        }
        if i > 0 {
            std::thread::sleep(Duration::from_millis(30));
        }
        stroke(window, points, area)?;
    }
    Ok("pen")
}

#[cfg(test)]
mod tests {
    use super::path;

    #[test]
    fn strokes_are_filled_in_between_points() {
        let p = path(&[(0, 0), (10, 0), (10, 10)]);
        assert_eq!(p.first(), Some(&(0, 0)));
        assert_eq!(p.last(), Some(&(10, 10)));
        assert!(p
            .windows(2)
            .all(|w| (w[1].0 - w[0].0).abs() <= 6 && (w[1].1 - w[0].1).abs() <= 6));
        assert_eq!(path(&[(5, 5)]), vec![(5, 5)]);
    }
}
