//! What goes with the pointer: lines that make it easy to find, and clicking
//! by holding it still. On its own thread, so nothing else can make it lag.

use crate::{input, overlay};
use comochi_core::access::point::Dwell;
use comochi_core::present::{Overlay, Shape};
use comochi_core::Rect;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_H,
    VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetSystemMetrics, PeekMessageW, RegisterClassW, SetCursorPos, SetLayeredWindowAttributes,
    SetWindowPos, HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const FRAME: Duration = Duration::from_millis(15);
/// Clear space around the pointer, and the thickness of the lines.
const GAP: i32 = 24;
const THICK: i32 = 5;

static CROSS: AtomicBool = AtomicBool::new(false);
static DWELL: AtomicU32 = AtomicU32::new(0);
/// The grid or another layer has the pointer.
static HELD: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Sets what goes with the pointer; `dwell` is milliseconds, or none.
pub fn set(crosshair: bool, dwell: Option<u32>) {
    CROSS.store(crosshair, SeqCst);
    DWELL.store(dwell.unwrap_or(0), SeqCst);
    if (crosshair || dwell.is_some()) && !RUNNING.swap(true, SeqCst) {
        std::thread::spawn(run);
    }
}

/// Whether another tool is using the pointer, so that resting means nothing.
pub fn hold(held: bool) {
    HELD.store(held, SeqCst);
}

/// Puts the pointer somewhere for the person.
pub fn move_to((x, y): (i32, i32)) {
    input::we_moved();
    let _ = unsafe { SetCursorPos(x, y) };
    input::we_moved();
}

/// Opens Windows' own voice typing where the cursor is, with its shortcut.
pub fn voice_typing() -> Result<(), String> {
    let key = |key: VIRTUAL_KEY, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                dwExtraInfo: input::OURS,
                ..Default::default()
            },
        },
    };
    let (down, up) = (KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP);
    let keys = [
        key(VK_LWIN, down),
        key(VK_H, down),
        key(VK_H, up),
        key(VK_LWIN, up),
    ];
    let sent = unsafe { SendInput(&keys, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == keys.len() {
        Ok(())
    } else {
        Err("Windows did not open voice typing.".into())
    }
}

pub fn pointer() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// A click where the pointer is, on the person's behalf: not marked as
/// CoMochi's, because it is theirs.
pub fn click(right: bool, count: u32) {
    let (down, up) = if right {
        (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
    } else {
        (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
    };
    let event = |flags: MOUSE_EVENT_FLAGS| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs: Vec<INPUT> = (0..count).flat_map(|_| [event(down), event(up)]).collect();
    input::we_moved();
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
    input::we_moved();
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn line() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: w!("CoMochiLine"),
            // The marks' amber.
            hbrBackground: CreateSolidBrush(COLORREF(0x0000_B0FF)),
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            w!("CoMochiLine"),
            w!("CoMochi"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 215, LWA_ALPHA);
        Some(window)
    }
}

/// The four lines around a point, inside the desktop.
fn lines_around((x, y): (i32, i32), desk: Rect) -> [Rect; 4] {
    let (right, bottom) = (desk.x + desk.w, desk.y + desk.h);
    let r = |x: i32, y: i32, w: i32, h: i32| Rect {
        x,
        y,
        w: w.max(0),
        h: h.max(0),
    };
    [
        r(desk.x, y - THICK / 2, x - GAP - desk.x, THICK),
        r(x + GAP, y - THICK / 2, right - x - GAP, THICK),
        r(x - THICK / 2, desk.y, THICK, y - GAP - desk.y),
        r(x - THICK / 2, y + GAP, THICK, bottom - y - GAP),
    ]
}

fn run() {
    let mut lines: Vec<HWND> = Vec::new();
    let mut drawn = None;
    let mut dwell: Option<(u32, Dwell)> = None;
    let mut marked = false;
    let mut last = Instant::now();
    let mut ours = (input::our_moves(), None::<Instant>);
    // A tap on a touchpad can be too short to see any other way.
    input::start();
    loop {
        let (cross, after) = (CROSS.load(SeqCst), DWELL.load(SeqCst));
        if !cross && after == 0 {
            break;
        }
        let at = pointer();
        if cross && lines.is_empty() {
            lines = (0..4).filter_map(|_| line()).collect();
            drawn = None;
        }
        if !cross {
            for window in lines.drain(..) {
                unsafe {
                    let _ = DestroyWindow(window);
                }
            }
        } else if drawn != Some(at) {
            drawn = Some(at);
            let metric = |m| unsafe { GetSystemMetrics(m) };
            let desk = Rect {
                x: metric(SM_XVIRTUALSCREEN),
                y: metric(SM_YVIRTUALSCREEN),
                w: metric(SM_CXVIRTUALSCREEN),
                h: metric(SM_CYVIRTUALSCREEN),
            };
            for (window, r) in lines.iter().zip(lines_around(at, desk)) {
                unsafe {
                    let _ = SetWindowPos(
                        *window,
                        Some(HWND_TOPMOST),
                        r.x,
                        r.y,
                        r.w,
                        r.h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            }
        }
        let passed = last.elapsed();
        last = Instant::now();
        if after == 0 {
            dwell = None;
        } else {
            if dwell.as_ref().is_none_or(|(ms, _)| *ms != after) {
                dwell = Some((
                    after,
                    Dwell::new(Duration::from_millis(u64::from(after)), at),
                ));
            }
            if let Some((_, rest)) = &mut dwell {
                let moves = input::our_moves();
                if moves != ours.0 {
                    ours = (moves, Some(Instant::now()));
                }
                // The pointer arrives a moment after it was sent.
                let by_us = ours
                    .1
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(120));
                if by_us || HELD.load(SeqCst) {
                    rest.settle(at);
                }
                let pressed = [1, 2, 4]
                    .iter()
                    .any(|b| unsafe { GetAsyncKeyState(*b) } < 0);
                if pressed || input::recent_click(Duration::from_millis(60)).is_some() {
                    rest.cancel();
                }
                let now = rest.tick(at, passed);
                let progress = rest.progress();
                // Not at once: passing over things should not flicker.
                if progress > 0.2 {
                    marked = true;
                    let shape = Shape::Rest { at, progress };
                    let _ = overlay::show_pointer(&[Overlay {
                        shape,
                        window: None,
                        frame: Rect::default(),
                    }]);
                } else if marked {
                    marked = false;
                    let _ = overlay::show_pointer(&[]);
                }
                if now {
                    click(false, 1);
                }
            }
        }
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(FRAME);
    }
    for window in lines {
        unsafe {
            let _ = DestroyWindow(window);
        }
    }
    if marked {
        let _ = overlay::show_pointer(&[]);
    }
    RUNNING.store(false, SeqCst);
    // Turned on again just as this ended.
    if CROSS.load(SeqCst) || DWELL.load(SeqCst) != 0 {
        let after = DWELL.load(SeqCst);
        set(CROSS.load(SeqCst), (after != 0).then_some(after));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_leave_the_pointer_clear_and_stay_on_the_desktop() {
        let desk = Rect {
            x: -100,
            y: 0,
            w: 1000,
            h: 500,
        };
        for at in [(300, 200), (-100, 0), (899, 499)] {
            for r in lines_around(at, desk) {
                let inside =
                    |x: i32, y: i32| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
                assert!(!inside(at.0, at.1));
                assert!(r.w == 0 || r.h == 0 || r.x + r.w <= 900 + THICK);
            }
        }
    }
}
