//! Finger gestures, through Windows touch injection. Works without a touch
//! screen. Windows shows a small circle where each finger lands, so the person
//! can see what is happening.
//!
//! Like real clicks, every finger starts inside the target window, which must
//! be in front and not covered there; the gesture stops, lifting every finger,
//! if another window comes to the front.

use super::real::ensure_front;
use crate::magnify;
use crate::win;
use comochi_core::platform::{Acted, Point, Refusal};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_NOT_READY, HWND, POINT, RECT};
use windows::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, InjectTouchInput, POINTER_FLAGS, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
    POINTER_TOUCH_INFO, TOUCH_FEEDBACK_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, PT_TOUCH, TOUCH_MASK_CONTACTAREA, TOUCH_MASK_ORIENTATION,
    TOUCH_MASK_PRESSURE,
};

/// Time between frames of a moving gesture.
const FRAME: Duration = Duration::from_millis(12);
/// Frames of a moving gesture.
const FRAMES: usize = 24;
/// A finger left still must be reported this often or Windows lets it go.
const STILL: Duration = Duration::from_millis(60);
/// Space between fingers that move together.
const FINGER_GAP: i32 = 44;

fn ready() -> Result<(), Refusal> {
    static INIT: OnceLock<bool> = OnceLock::new();
    let ok = *INIT
        .get_or_init(|| unsafe { InitializeTouchInjection(10, TOUCH_FEEDBACK_DEFAULT) }.is_ok());
    if ok {
        Ok(())
    } else {
        Err(Refusal::new(
            "unsupported",
            "Windows refused touch input here",
        ))
    }
}

fn contact(id: u32, (x, y): Point, flags: POINTER_FLAGS) -> POINTER_TOUCH_INFO {
    let mut info = POINTER_TOUCH_INFO::default();
    info.pointerInfo.pointerType = PT_TOUCH;
    info.pointerInfo.pointerId = id;
    info.pointerInfo.ptPixelLocation = POINT { x, y };
    info.pointerInfo.pointerFlags = flags;
    info.touchMask = TOUCH_MASK_CONTACTAREA | TOUCH_MASK_ORIENTATION | TOUCH_MASK_PRESSURE;
    info.rcContact = RECT {
        left: x - 4,
        top: y - 4,
        right: x + 4,
        bottom: y + 4,
    };
    info.orientation = 90;
    info.pressure = 32000;
    info
}

fn inject(frame: &[POINTER_TOUCH_INFO]) -> Result<(), Refusal> {
    let start = Instant::now();
    loop {
        match unsafe { InjectTouchInput(frame) } {
            Ok(()) => return Ok(()),
            // Too soon after the previous frame.
            Err(e) if e.code() == ERROR_NOT_READY.to_hresult() && start.elapsed() < FRAME * 4 => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => {
                return Err(Refusal::new(
                    "blocked",
                    format!("touch input refused: {}", e.message()),
                ))
            }
        }
    }
}

pub(super) fn in_front(window: HWND) -> bool {
    win::belongs_to(unsafe { GetForegroundWindow() }, window)
}

pub(super) fn inside(window: HWND, (x, y): Point) -> bool {
    let r = win::frame_rect(window);
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

/// Plays fingers along their paths: all paths have the same length. Each
/// finger is held for `hold` at its last point before lifting.
fn play(window: HWND, paths: &[Vec<Point>], hold: Duration) -> Result<(), Refusal> {
    ready()?;
    ensure_front(window)?;
    for path in paths {
        let (Some(&start), Some(&end)) = (path.first(), path.last()) else {
            return Err(Refusal::new("bad_gesture", "empty path"));
        };
        if !inside(window, start) || !inside(window, end) {
            return Err(Refusal::new(
                "outside",
                "the gesture would leave the window",
            ));
        }
        if !win::belongs_to(win::about_to_press(start.0, start.1), window) {
            return Err(Refusal::new("covered", "another window is over that point"));
        }
    }
    let area = magnify::around(paths.iter().flatten().copied());
    let frame = |i: usize, flags: POINTER_FLAGS| -> Vec<POINTER_TOUCH_INFO> {
        // Fingers reach only what the magnified screen shows.
        magnify::fit(area);
        paths
            .iter()
            .enumerate()
            .map(|(id, path)| contact(id as u32, path[i.min(path.len() - 1)], flags))
            .collect()
    };
    let moving = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    let last = paths.iter().map(Vec::len).max().unwrap_or(1) - 1;
    inject(&frame(
        0,
        POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
    ))?;
    let mut result = Ok(());
    for i in 1..=last {
        std::thread::sleep(FRAME);
        if !in_front(window) {
            result = Err(Refusal::new(
                "interrupted",
                "another window came to the front",
            ));
            break;
        }
        if let Err(e) = inject(&frame(i, moving)) {
            result = Err(e);
            break;
        }
    }
    let until = Instant::now() + hold;
    while result.is_ok() && Instant::now() < until {
        std::thread::sleep(STILL);
        if !in_front(window) {
            result = Err(Refusal::new(
                "interrupted",
                "another window came to the front",
            ));
            break;
        }
        result = inject(&frame(last, moving));
    }
    std::thread::sleep(FRAME);
    // Always lift every finger.
    inject(&frame(last, POINTER_FLAG_UP))?;
    result
}

fn line(from: Point, to: Point) -> Vec<Point> {
    (0..=FRAMES)
        .map(|i| {
            let k = i as f64 / FRAMES as f64;
            // Ease in and out, as a finger moves.
            let k = k * k * (3.0 - 2.0 * k);
            (
                from.0 + ((to.0 - from.0) as f64 * k).round() as i32,
                from.1 + ((to.1 - from.1) as f64 * k).round() as i32,
            )
        })
        .collect()
}

pub fn tap(window: HWND, at: Point, count: u32) -> Acted {
    for n in 0..count.max(1) {
        if n > 0 {
            std::thread::sleep(Duration::from_millis(90));
        }
        play(window, &[vec![at]], Duration::from_millis(40))?;
    }
    Ok("touch")
}

pub fn hold(window: HWND, at: Point, millis: u32) -> Acted {
    play(
        window,
        &[vec![at]],
        Duration::from_millis(u64::from(millis)),
    )?;
    Ok("touch")
}

/// Fingers side by side, moving together by `by`.
pub fn swipe(window: HWND, at: Point, by: Point, fingers: u32) -> Acted {
    let fingers = fingers.clamp(1, 4) as i32;
    // Side by side across the direction of movement.
    let across = if by.0.abs() >= by.1.abs() {
        (0, 1)
    } else {
        (1, 0)
    };
    let paths: Vec<Vec<Point>> = (0..fingers)
        .map(|f| {
            let offset = (f * 2 - (fingers - 1)) * FINGER_GAP / 2;
            let start = (at.0 + across.0 * offset, at.1 + across.1 * offset);
            line(start, (start.0 + by.0, start.1 + by.1))
        })
        .collect();
    play(window, &paths, Duration::ZERO)?;
    Ok("touch")
}

/// How far fingers may spread around a point while staying in the window.
fn room(window: HWND, at: Point) -> i32 {
    let r = win::frame_rect(window);
    let room = [at.0 - r.x, r.x + r.w - at.0, at.1 - r.y, r.y + r.h - at.1]
        .into_iter()
        .min()
        .unwrap_or(0);
    (room - 6).max(0)
}

pub fn pinch(window: HWND, at: Point, scale: f64) -> Acted {
    let most = room(window, at) as f64;
    // The wider gap of the two, as far apart as the window allows.
    let wide = most.min(240.0);
    let narrow = (wide / scale.max(1.0 / scale)).max(24.0);
    if wide <= narrow {
        return Err(Refusal::new("no_room", "not enough room around that point"));
    }
    let (start, end) = if scale >= 1.0 {
        (narrow, wide)
    } else {
        (wide, narrow)
    };
    let finger = |sign: f64| {
        line(
            (at.0 + (sign * start) as i32, at.1),
            (at.0 + (sign * end) as i32, at.1),
        )
    };
    play(window, &[finger(-1.0), finger(1.0)], Duration::ZERO)?;
    Ok("touch")
}

pub fn rotate(window: HWND, at: Point, degrees: f64) -> Acted {
    let radius = (room(window, at) as f64).min(110.0);
    if radius < 30.0 {
        return Err(Refusal::new("no_room", "not enough room around that point"));
    }
    let finger = |base: f64| -> Vec<Point> {
        (0..=FRAMES)
            .map(|i| {
                let angle = (base + degrees * i as f64 / FRAMES as f64).to_radians();
                (
                    at.0 + (radius * angle.cos()).round() as i32,
                    at.1 + (radius * angle.sin()).round() as i32,
                )
            })
            .collect()
    };
    play(window, &[finger(0.0), finger(180.0)], Duration::ZERO)?;
    Ok("touch")
}
