//! Real mouse and keyboard input, as a person would produce it.
//!
//! Real input goes to whatever is in front, so every route checks first that the
//! target really is there. Without that, a click or key could land in an app the
//! agent was never allowed to touch.

use super::keys::{self, Combo};
use crate::{focus, win};
use comochi_core::platform::{Acted, Button, Direction, Refusal};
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
const NOTCHES_PER_PAGE: u32 = 5;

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
    if in_front(window) || focus::bring_forward(window) {
        std::thread::sleep(Duration::from_millis(15));
        if in_front(window) {
            return Ok(());
        }
    }
    Err(Refusal::new(
        "foreground_denied",
        "the window could not be brought to the front",
    ))
}

fn send(inputs: &[INPUT]) -> Result<(), Refusal> {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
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
                ..Default::default()
            },
        },
    }
}

/// Moves the pointer to a screen position. Sent as input (not `SetCursorPos`)
/// so it is marked as software's, not the person's.
fn move_to(x: i32, y: i32) -> Result<(), Refusal> {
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
    if !win::belongs_to(win::top_level_at(x, y), window) {
        return Err(Refusal::new("covered", "another window is over that point"));
    }
    move_to(x, y)?;
    std::thread::sleep(Duration::from_millis(15));
    Ok(())
}

pub fn click(window: HWND, x: i32, y: i32, button: Button, count: u32) -> Acted {
    aim(window, x, y)?;
    let (down, up) = match button {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };
    for _ in 0..count.max(1) {
        send(&[mouse(down, 0, 0, 0), mouse(up, 0, 0, 0)])?;
    }
    Ok("mouse")
}

pub fn wheel(window: HWND, x: i32, y: i32, direction: Direction, pages: u32) -> Acted {
    aim(window, x, y)?;
    let (flags, delta) = match direction {
        Direction::Up => (MOUSEEVENTF_WHEEL, NOTCH),
        Direction::Down => (MOUSEEVENTF_WHEEL, -NOTCH),
        Direction::Left => (MOUSEEVENTF_HWHEEL, -NOTCH),
        Direction::Right => (MOUSEEVENTF_HWHEEL, NOTCH),
    };
    for _ in 0..pages.clamp(1, 20) * NOTCHES_PER_PAGE {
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
