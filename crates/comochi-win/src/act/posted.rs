//! Input sent as window messages: it leaves the person's pointer and keyboard
//! alone, but some toolkits ignore it.
//!
//! The table of those toolkits is adapted from cua-driver (MIT). See
//! THIRD_PARTY_NOTICES.md.

use super::keys::{is_extended, Combo};
use crate::win;
use comochi_core::platform::{Acted, Button, Direction, Refusal};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_VSC};
use windows::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, GetWindowLongW, PostMessageW, CWP_SKIPDISABLED, CWP_SKIPINVISIBLE,
    CWP_SKIPTRANSPARENT, GWL_STYLE, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
    WM_RBUTTONUP,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Pointer,
    Keys,
}

/// Why a window of this class would ignore posted input, if it would.
fn drops_posted(class: &str, kind: Kind) -> Option<&'static str> {
    let starts = |p: &str| class.starts_with(p);
    if starts("Chrome_WidgetWin_") || starts("Chrome_RenderWidgetHost") || starts("CefBrowser") {
        return Some("chromium content ignores posted input");
    }
    if matches!(
        class,
        "Windows.UI.Core.CoreWindow"
            | "ApplicationFrameWindow"
            | "WinUIDesktopWin32WindowClass"
            | "Microsoft.UI.Content.DesktopChildSiteBridge"
    ) {
        return Some("XAML content ignores posted input");
    }
    if starts("HwndWrapper") && kind == Kind::Pointer {
        return Some("WPF ignores posted pointer input");
    }
    if starts("TkTopLevel") {
        return Some("Tk ignores posted input");
    }
    if starts("gdkWindow") && kind == Kind::Pointer {
        return Some("GTK ignores posted pointer input");
    }
    if starts("SAL") && kind == Kind::Keys {
        return Some("this office toolkit ignores posted keys");
    }
    None
}

/// Why `target` (inside `window`) would ignore this kind of posted input.
pub fn ignored_by(window: HWND, target: HWND, kind: Kind) -> Option<&'static str> {
    drops_posted(&win::class_name(target), kind)
        .or_else(|| drops_posted(&win::class_name(window), kind))
}

pub fn post(window: HWND, message: u32, w: usize, l: LPARAM) -> Result<(), Refusal> {
    unsafe { PostMessageW(Some(window), message, WPARAM(w), l) }.map_err(|e| {
        // Access denied here means the target runs with higher privileges.
        Refusal::new("blocked", e.message())
    })
}

fn client_point(window: HWND, x: i32, y: i32) -> POINT {
    let mut p = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(window, &mut p);
    }
    p
}

fn deepest_child(window: HWND, x: i32, y: i32) -> HWND {
    let mut current = window;
    for _ in 0..16 {
        let child = unsafe {
            ChildWindowFromPointEx(
                current,
                client_point(current, x, y),
                CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
            )
        };
        if child.is_invalid() || child == current {
            break;
        }
        current = child;
    }
    current
}

fn point_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)) as i32 as isize)
}

/// A click at a screen position inside `window`.
pub fn click(window: HWND, x: i32, y: i32, button: Button, count: u32) -> Acted {
    let target = deepest_child(window, x, y);
    if let Some(reason) = ignored_by(window, target, Kind::Pointer) {
        return Err(Refusal::new("needs_foreground", reason));
    }
    let p = client_point(target, x, y);
    let l = point_lparam(p.x, p.y);
    post(target, WM_MOUSEMOVE, 0, l)?;
    for n in 0..count.max(1) {
        match button {
            Button::Left => {
                let down = if n == 1 {
                    WM_LBUTTONDBLCLK
                } else {
                    WM_LBUTTONDOWN
                };
                post(target, down, 0x0001, l)?;
                post(target, WM_LBUTTONUP, 0, l)?;
            }
            Button::Right => {
                post(target, WM_RBUTTONDOWN, 0x0002, l)?;
                post(target, WM_RBUTTONUP, 0, l)?;
            }
        }
    }
    Ok("postmsg")
}

pub fn is_edit_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c.contains("edit") || c == "scintilla"
}

/// A classic edit control with the password style, found without an element.
pub fn refuse_password_window(window: HWND) -> Result<(), Refusal> {
    const ES_PASSWORD: u32 = 0x20;
    let class = win::class_name(window).to_ascii_lowercase();
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    if class.contains("edit") && style & ES_PASSWORD != 0 {
        return Err(super::password());
    }
    Ok(())
}

/// Text into an edit control, at its caret.
pub fn type_text(control: HWND, text: &str) -> Acted {
    refuse_password_window(control)?;
    for unit in text.replace("\r\n", "\n").encode_utf16() {
        let unit = if unit == u16::from(b'\n') {
            u16::from(b'\r')
        } else {
            unit
        };
        post(control, WM_CHAR, unit as usize, LPARAM(1))?;
    }
    Ok("postchar")
}

/// A key without modifiers.
pub fn key(window: HWND, combo: &Combo) -> Acted {
    if !combo.modifiers.is_empty() {
        return Err(Refusal::new(
            "needs_foreground",
            "shortcuts with modifiers need the window in front; use a button or menu instead",
        ));
    }
    let target = win::focused_control(window).unwrap_or(window);
    if let Some(reason) = ignored_by(window, target, Kind::Keys) {
        return Err(Refusal::new("needs_foreground", reason));
    }
    if let Some(c) = combo.character {
        refuse_password_window(target)?;
        for unit in c.encode_utf16(&mut [0; 2]) {
            post(target, WM_CHAR, *unit as usize, LPARAM(1))?;
        }
        return Ok("postchar");
    }
    let scan = unsafe { MapVirtualKeyW(u32::from(combo.key), MAPVK_VK_TO_VSC) };
    let extended = u32::from(is_extended(combo.key)) << 24;
    let down = (1 | (scan << 16) | extended) as isize;
    let up = (1 | (scan << 16) | extended | 0xC000_0000) as i32 as isize;
    post(target, WM_KEYDOWN, usize::from(combo.key), LPARAM(down))?;
    post(target, WM_KEYUP, usize::from(combo.key), LPARAM(up))?;
    Ok("postkey")
}

/// Wheel notches sent to whatever is under a screen point. Classic controls
/// take them; others are refused.
pub fn wheel(window: HWND, x: i32, y: i32, direction: Direction, notches: u32) -> Acted {
    let target = deepest_child(window, x, y);
    if let Some(reason) = ignored_by(window, target, Kind::Pointer) {
        return Err(Refusal::new("needs_foreground", reason));
    }
    let (message, delta) = match direction {
        Direction::Up => (WM_MOUSEWHEEL, 120),
        Direction::Down => (WM_MOUSEWHEEL, -120),
        Direction::Left => (WM_MOUSEHWHEEL, -120),
        Direction::Right => (WM_MOUSEHWHEEL, 120),
    };
    // The wheel reports screen coordinates, unlike clicks.
    let l = point_lparam(x, y);
    let w = (delta as i16 as u16 as usize) << 16;
    for _ in 0..notches.clamp(1, 100) {
        post(target, message, w, l)?;
    }
    Ok("postwheel")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolkits_that_drop_posted_input_are_known() {
        assert!(drops_posted("Chrome_WidgetWin_1", Kind::Keys).is_some());
        assert!(drops_posted("HwndWrapper[x]", Kind::Pointer).is_some());
        assert!(drops_posted("HwndWrapper[x]", Kind::Keys).is_none());
        assert!(drops_posted("Edit", Kind::Keys).is_none());
    }
}
