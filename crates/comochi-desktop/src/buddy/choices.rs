//! The buttons in the mochi's bubble, as Windows knows them. The bubble is only
//! a picture; exactly over its buttons lie real ones that cannot be seen. So
//! the keyboard, screen readers, voice control and switches find them, and a
//! press on one is a press on the other.

use std::cell::RefCell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const CLASS: PCWSTR = w!("CoMochiChoices");
const FIRST: usize = 100;
const PICKED: u32 = WM_APP + 1;

/// Left, top, width and height on the screen.
pub type Spot = (i32, i32, i32, i32);

#[derive(Clone)]
struct Shown {
    window: HWND,
    field: Option<HWND>,
    buttons: Vec<HWND>,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn shown() -> Option<Shown> {
    SHOWN.with_borrow(Clone::clone)
}

/// What is to lie over the bubble.
pub struct Wanted<'a> {
    /// What a screen reader says on coming to it.
    pub title: &'a str,
    pub picks: &'a [(&'a str, Spot)],
    /// The first ones are switches, and whether each is on.
    pub switches: &'a [bool],
    /// A box to write in, what it is for and what is in it.
    pub field: Option<(&'a str, &'a str, Spot)>,
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND => {
            let (id, what) = (w.0 & 0xFFFF, (w.0 >> 16) as u32);
            // Later: this takes the button away, which is not done yet.
            if id >= FIRST && what == BN_CLICKED {
                let _ = unsafe { PostMessageW(Some(window), PICKED, WPARAM(id - FIRST), l) };
            }
            LRESULT(0)
        }
        PICKED => {
            super::window::picked(w.0);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            super::window::sent_away();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

/// Puts the buttons there, in place of any before.
pub fn show(wanted: &Wanted) -> Result<(), String> {
    hide();
    let spots = wanted.picks.iter().map(|p| p.1);
    let Some((left, top, right, bottom)) = spots
        .chain(wanted.field.map(|f| f.2))
        .map(|(x, y, w, h)| (x, y, x + w, y + h))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    else {
        return Ok(());
    };
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            CLASS,
            &HSTRING::from(wanted.title),
            WS_POPUP,
            left,
            top,
            right - left,
            bottom - top,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message())?;
        // Not quite nothing: at 0 it would not be pressed either.
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 1, LWA_ALPHA);
        let child = |class: PCWSTR, words: &str, style: u32, id: usize, spot: Spot| {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(words),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(style),
                spot.0 - left,
                spot.1 - top,
                spot.2,
                spot.3,
                Some(window),
                Some(HMENU(id as *mut _)),
                None,
                None,
            )
            .ok()
        };
        let field = wanted.field.and_then(|(name, words, spot)| {
            // Unseen words just before a box are its name.
            child(w!("STATIC"), name, 0, 1, (spot.0, spot.1, 1, 1));
            let field = child(w!("EDIT"), words, ES_AUTOHSCROLL as u32, 2, spot)?;
            SendMessageW(field, EM_SETLIMITTEXT, Some(WPARAM(1000)), None);
            SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            Some(field)
        });
        let buttons = wanted
            .picks
            .iter()
            .enumerate()
            .filter_map(|(n, (label, spot))| {
                let on = wanted.switches.get(n).copied();
                let style = if on.is_some() { BS_CHECKBOX } else { 0 };
                let button = child(w!("BUTTON"), label, style as u32, FIRST + n, *spot)?;
                if on == Some(true) {
                    SendMessageW(button, BM_SETCHECK, Some(WPARAM(1)), None);
                }
                Some(button)
            })
            .collect();
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        SHOWN.set(Some(Shown {
            window,
            field,
            buttons,
        }));
    }
    Ok(())
}

pub fn hide() {
    if let Some(shown) = SHOWN.take() {
        unsafe {
            let _ = DestroyWindow(shown.window);
        }
    }
}

/// Gives the keyboard to the box, or else to this button.
pub fn focus(button: usize) {
    if let Some(shown) = shown() {
        unsafe {
            if !SetForegroundWindow(shown.window).as_bool() {
                // Windows lets only the program in use hand the keyboard on. The
                // person has just asked for this, so it asks beside that one.
                let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
                let ours = GetCurrentThreadId();
                let _ = AttachThreadInput(front, ours, true);
                let _ = SetForegroundWindow(shown.window);
                let _ = AttachThreadInput(front, ours, false);
            }
            let to = shown.field.or(shown.buttons.get(button).copied());
            let _ = SetFocus(to);
        }
    }
}

/// Whether the keyboard is in here.
pub fn active() -> bool {
    shown().is_some_and(|s| s.window == unsafe { GetForegroundWindow() })
}

/// Which button has the keyboard.
pub fn focused() -> Option<usize> {
    let shown = shown().filter(|_| active())?;
    let focus = unsafe { GetFocus() };
    shown.buttons.iter().position(|b| *b == focus)
}

/// What is written in the box, and from where to where it is marked, in
/// UTF-16. The mark's end is where the next letter goes.
pub fn written() -> Option<(String, u32, u32)> {
    let field = shown()?.field?;
    let mut text = [0u16; 1024];
    let (mut from, mut to) = (0u32, 0u32);
    unsafe {
        let length = GetWindowTextW(field, &mut text).max(0) as usize;
        SendMessageW(
            field,
            EM_GETSEL,
            Some(WPARAM(&mut from as *mut u32 as usize)),
            Some(LPARAM(&mut to as *mut u32 as isize)),
        );
        Some((String::from_utf16_lossy(&text[..length]), from, to))
    }
}

/// Stays above the mochi, which puts itself on top now and then.
pub fn on_top() {
    if let Some(shown) = shown() {
        let same = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(shown.window, Some(HWND_TOPMOST), 0, 0, 0, 0, same) };
    }
}

/// Tab and the arrows go from one to the next, Enter presses, Escape sends the
/// mochi away. Whether the key was for them.
pub fn key(message: &MSG) -> bool {
    // The beep of an Enter in a box of one line.
    if message.message == WM_CHAR && message.wParam.0 == usize::from(VK_RETURN.0) {
        return active();
    }
    if message.message != WM_KEYDOWN || !active() {
        return false;
    }
    let Some(shown) = shown() else { return false };
    let focus = unsafe { GetFocus() };
    let stops: Vec<HWND> = shown.field.iter().chain(&shown.buttons).copied().collect();
    let Some(at) = stops.iter().position(|s| *s == focus) else {
        return false;
    };
    let writing = shown.field == Some(focus);
    let back = unsafe {
        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(i32::from(VK_SHIFT.0)) < 0
    };
    let pressed = message.wParam.0 as u16;
    let count = stops.len();
    let to = match pressed {
        k if k == VK_RETURN.0 => {
            // A key held down is one press: the next question is not answered
            // by it.
            if message.lParam.0 & (1 << 30) == 0 {
                super::window::picked(at.saturating_sub(shown.field.iter().len()));
            }
            return true;
        }
        k if k == VK_ESCAPE.0 => {
            super::window::sent_away();
            return true;
        }
        k if k == VK_TAB.0 && back => at + count - 1,
        k if k == VK_TAB.0 => at + 1,
        _ if writing => return false,
        k if k == VK_LEFT.0 || k == VK_UP.0 => at + count - 1,
        k if k == VK_RIGHT.0 || k == VK_DOWN.0 => at + 1,
        _ => return false,
    };
    unsafe {
        let _ = SetFocus(Some(stops[to % count]));
    }
    true
}
