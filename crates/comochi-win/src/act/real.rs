//! Real mouse and keyboard input, as a person would produce it.
//!
//! Real input goes to whatever is in front, so every route checks first that the
//! target really is there. Without that, a click or key could land in an app the
//! agent was never allowed to touch.

use super::keys::{self, Combo};
use crate::{focus, win};
use comochi_core::platform::{Acted, Button, Direction, Modifiers, Refusal};
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Characters sent between checks that the window is still in front.
const CHUNK: usize = 16;
/// One notch of a mouse wheel.
const NOTCH: i32 = 120;
/// One page of scrolling, when a wheel stands in for a scroll bar.
pub const NOTCHES_PER_PAGE: u32 = 5;
/// Pointer moves in a drag: one every few pixels, within these bounds.
const DRAG_STEPS: (i32, i32) = (12, 120);
const DRAG_STEP_PIXELS: f64 = 8.0;
/// The button is held this long before the pointer moves.
const DRAG_PRESS_MILLIS: u64 = 120;
/// The first small move, past the system's drag threshold.
const DRAG_NUDGE: i32 = 4;

fn in_front(window: HWND) -> bool {
    win::belongs_to(unsafe { GetForegroundWindow() }, window)
}

/// Brings the window forward if needed; refuses if it will not come.
pub fn ensure_front(window: HWND) -> Result<(), Refusal> {
    if win::screen_locked() {
        return Err(Refusal::new(
            "locked",
            "the screen is locked; ask the user to unlock it, or use background or separate mode",
        ));
    }
    // Windows sometimes turns the first request down (another app was just
    // activated); a second and third a moment later usually go through.
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(80));
        }
        if in_front(window) || focus::bring_forward(window) {
            std::thread::sleep(Duration::from_millis(15));
            if in_front(window) {
                return Ok(());
            }
        }
    }
    Err(Refusal::new(
        "foreground_denied",
        "the window could not be brought to the front",
    ))
}

fn send(inputs: &[INPUT]) -> Result<(), Refusal> {
    let pointer = inputs.iter().any(|i| i.r#type == INPUT_MOUSE);
    if pointer {
        crate::input::we_moved();
    }
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if pointer {
        crate::input::we_moved();
    }
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        // The lock screen and elevated apps refuse input from here.
        Err(Refusal::new("blocked", "Windows did not accept the input"))
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                dwExtraInfo: crate::input::OURS,
                ..Default::default()
            },
        },
    }
}

/// Moves the pointer to a screen position. Sent as input (not `SetCursorPos`)
/// so it is marked as software's, not the person's.
fn move_to(x: i32, y: i32) -> Result<(), Refusal> {
    // Mouse positions stay on the desktop under the magnifier; bring the spot
    // into view so the person sees it.
    crate::magnify::fit_point((x, y));
    let metric = |m| unsafe { GetSystemMetrics(m) };
    let (left, top) = (metric(SM_XVIRTUALSCREEN), metric(SM_YVIRTUALSCREEN));
    let (width, height) = (metric(SM_CXVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN));
    // Aim at the middle of the pixel in the 0..65535 range Windows uses.
    let scale = |v: i32, size: i32| {
        ((i64::from(v) * 65_536 + 32_768) / i64::from(size.max(1))).clamp(0, 65_535) as i32
    };
    send(&[mouse(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        scale(x - left, width),
        scale(y - top, height),
        0,
    )])
}

/// Moves to a point of `window` and confirms the window is what lies there.
fn aim(window: HWND, x: i32, y: i32) -> Result<(), Refusal> {
    ensure_front(window)?;
    let r = win::frame_rect(window);
    if x < r.x || y < r.y || x >= r.x + r.w || y >= r.y + r.h {
        return Err(Refusal::new(
            "outside",
            "that is not in view; scroll to it first",
        ));
    }
    if !win::belongs_to(win::about_to_press(x, y), window) {
        return Err(Refusal::new("covered", "another window is over that point"));
    }
    move_to(x, y)?;
    std::thread::sleep(Duration::from_millis(15));
    Ok(())
}

pub fn click(window: HWND, x: i32, y: i32, button: Button, count: u32, with: Modifiers) -> Acted {
    aim(window, x, y)?;
    let (down, up) = match button {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };
    let held: Vec<u16> = [(with.shift, keys::SHIFT), (with.ctrl, keys::CONTROL)]
        .into_iter()
        .filter_map(|(on, key)| on.then_some(key))
        .collect();
    if !held.is_empty() {
        send(&held.iter().map(|&k| stroke(k, false)).collect::<Vec<_>>())?;
        std::thread::sleep(Duration::from_millis(15));
    }
    let mut result = Ok(if held.is_empty() {
        "mouse"
    } else {
        "mouse+keys"
    });
    for _ in 0..count.max(1) {
        if let Err(e) = send(&[mouse(down, 0, 0, 0), mouse(up, 0, 0, 0)]) {
            result = Err(e);
            break;
        }
    }
    if !held.is_empty() {
        std::thread::sleep(Duration::from_millis(15));
        // Always let go of the keys, even when the click failed.
        send(
            &held
                .iter()
                .rev()
                .map(|&k| stroke(k, true))
                .collect::<Vec<_>>(),
        )?;
    }
    result
}

pub fn wheel(window: HWND, x: i32, y: i32, direction: Direction, notches: u32) -> Acted {
    aim(window, x, y)?;
    let (flags, delta) = match direction {
        Direction::Up => (MOUSEEVENTF_WHEEL, NOTCH),
        Direction::Down => (MOUSEEVENTF_WHEEL, -NOTCH),
        Direction::Left => (MOUSEEVENTF_HWHEEL, -NOTCH),
        Direction::Right => (MOUSEEVENTF_HWHEEL, NOTCH),
    };
    for _ in 0..notches.clamp(1, 100) {
        send(&[mouse(flags, 0, 0, delta)])?;
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok("wheel")
}

fn keyboard(key: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(key),
                wScan: scan,
                dwFlags: flags,
                dwExtraInfo: crate::input::OURS,
                ..Default::default()
            },
        },
    }
}

fn stroke(key: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if keys::is_extended(key) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    keyboard(key, 0, flags)
}

/// Presses a key or shortcut in `window`.
pub fn key(window: HWND, combo: &Combo) -> Acted {
    ensure_front(window)?;
    // A character with no key of its own is typed instead.
    if combo.key == 0 {
        if let Some(c) = combo.character {
            return type_text(window, c.encode_utf8(&mut [0; 4]));
        }
    }
    let mut inputs: Vec<INPUT> = combo.modifiers.iter().map(|&m| stroke(m, false)).collect();
    inputs.push(stroke(combo.key, false));
    inputs.push(stroke(combo.key, true));
    inputs.extend(combo.modifiers.iter().rev().map(|&m| stroke(m, true)));
    send(&inputs)?;
    Ok("keys")
}

/// Types text into whatever has focus in `window`.
pub fn type_text(window: HWND, text: &str) -> Acted {
    ensure_front(window)?;
    let units: Vec<u16> = text.replace("\r\n", "\n").encode_utf16().collect();
    for chunk in units.chunks(CHUNK) {
        if !in_front(window) {
            return Err(Refusal::new(
                "interrupted",
                "another window came to the front while typing",
            ));
        }
        let inputs: Vec<INPUT> = chunk
            .iter()
            .flat_map(|&unit| {
                // Line breaks and tabs are keys; apps ignore them as characters.
                let key = match unit {
                    0x0A => Some(keys::ENTER),
                    0x09 => Some(keys::TAB),
                    _ => None,
                };
                [false, true].map(|up| match key {
                    Some(key) => stroke(key, up),
                    None => {
                        let mut flags = KEYEVENTF_UNICODE;
                        if up {
                            flags |= KEYEVENTF_KEYUP;
                        }
                        keyboard(0, unit, flags)
                    }
                })
            })
            .collect();
        send(&inputs)?;
        std::thread::sleep(Duration::from_millis(4));
    }
    Ok("typed")
}

/// Holds the pointer still over a point, for tooltips and hover menus.
pub fn hover(window: HWND, x: i32, y: i32, millis: u32) -> Acted {
    aim(window, x, y)?;
    let end = std::time::Instant::now() + Duration::from_millis(u64::from(millis));
    while std::time::Instant::now() < end {
        if !in_front(window) {
            return Err(Refusal::new(
                "interrupted",
                "another window came to the front",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok("hover")
}

/// Presses at one point, glides to another and lets go. Both must be in the
/// window, and it must stay in front all the way.
pub fn drag(window: HWND, from: (i32, i32), to: (i32, i32), button: Button) -> Acted {
    let r = win::frame_rect(window);
    if to.0 < r.x || to.1 < r.y || to.0 >= r.x + r.w || to.1 >= r.y + r.h {
        return Err(Refusal::new("outside", "drags end inside the same window"));
    }
    // Both ends in view under the magnifier, before the button goes down.
    crate::magnify::fit(crate::magnify::around([from, to]));
    aim(window, from.0, from.1)?;
    let (down, up) = match button {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };
    let _fine = super::FineTimer::new();
    send(&[mouse(down, 0, 0, 0)])?;
    // Many apps start a drag (or a text selection) only after the button has
    // been down a moment and the pointer has moved past a small threshold.
    std::thread::sleep(Duration::from_millis(DRAG_PRESS_MILLIS));
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let mut result = move_to(
        from.0 + DRAG_NUDGE * dx.signum(),
        from.1 + DRAG_NUDGE * dy.signum(),
    )
    .map(|()| "drag");
    std::thread::sleep(Duration::from_millis(30));
    let length = f64::from(dx).hypot(f64::from(dy));
    let steps = ((length / DRAG_STEP_PIXELS).ceil() as i32).clamp(DRAG_STEPS.0, DRAG_STEPS.1);
    for step in 1..=steps {
        if result.is_err() {
            break;
        }
        if !in_front(window) {
            result = Err(Refusal::new(
                "interrupted",
                "another window came to the front during the drag",
            ));
            break;
        }
        if let Err(e) = move_to(from.0 + dx * step / steps, from.1 + dy * step / steps) {
            result = Err(e);
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    // Let the app take the last position before the button comes up.
    std::thread::sleep(Duration::from_millis(100));
    // Always let go, even when interrupted.
    send(&[mouse(up, 0, 0, 0)])?;
    result
}
