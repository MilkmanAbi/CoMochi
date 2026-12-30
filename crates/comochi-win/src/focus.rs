//! Keeping the person's window in front while acting on another one.
//!
//! Controls take keyboard focus when clicked or set, even through accessibility
//! calls and posted messages, and that can pull their window to the front
//! (measured with `examples/focus_probe.rs`). Marking the window "no activate"
//! for the length of the action prevents it; if a window of the target app comes
//! forward anyway, such as a new dialog, the previous window is put back.
//!
//! A change the person made themselves is never undone.

use crate::{input, win};
use std::collections::HashSet;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow,
    PeekMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, GWL_EXSTYLE, MSG,
    PM_NOREMOVE, SW_RESTORE, WS_EX_NOACTIVATE,
};

const NO_ACTIVATE: isize = WS_EX_NOACTIVATE.0 as isize;
/// A virtual key Windows leaves unassigned.
const UNUSED_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
/// A foreground change this soon after the person's click or switch key is theirs.
const THEIRS: Duration = Duration::from_millis(1500);

/// Whether the window, or one of its dialogs, is in front shortly after asking.
fn arrived(window: HWND) -> bool {
    std::thread::sleep(Duration::from_millis(30));
    win::belongs_to(unsafe { GetForegroundWindow() }, window)
}

/// Presses a key that no program uses. Windows lets the process that sent the
/// latest input choose the foreground window.
fn claim_input() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: UNUSED_KEY,
                dwFlags: flags,
                dwExtraInfo: crate::input::OURS,
                ..Default::default()
            },
        },
    };
    let tap = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(&tap, std::mem::size_of::<INPUT>() as i32);
    }
}

fn ask(window: HWND) -> bool {
    unsafe { SetForegroundWindow(window) }.as_bool() && arrived(window)
}

/// Asks while sharing input state with the foreground thread.
fn ask_alongside(window: HWND, send_input: bool) -> bool {
    unsafe {
        // Both threads need a message queue, which asking for a message creates.
        let mut message = MSG::default();
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        let (_, other) = win::pid_and_thread(GetForegroundWindow());
        let me = GetCurrentThreadId();
        let attached = other != 0 && AttachThreadInput(me, other, true).as_bool();
        if send_input {
            claim_input();
        }
        let _ = BringWindowToTop(window);
        let _ = SetForegroundWindow(window);
        if attached {
            let _ = AttachThreadInput(me, other, false);
        }
    }
    arrived(window)
}

/// Puts the person's window back in front. Never sends input: this runs in
/// background mode, where a key of ours must not reach what they are typing in.
fn restore(window: HWND) -> bool {
    ask(window) || ask_alongside(window, false)
}

/// Brings a window to the front, restoring it if minimized. For modes that use
/// real input only: a background process is normally refused, so this tries
/// harder in steps, including a key press of its own.
pub fn bring_forward(window: HWND) -> bool {
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
    }
    if ask(window) {
        return true;
    }
    claim_input();
    ask(window) || ask_alongside(window, true)
}
enum Watching {
    /// Acting on a window of this process.
    App(u32),
    /// Starting a program: these windows already existed.
    Launch(HashSet<isize>),
    /// The person is already there, or has since chosen to go there.
    Nothing,
}

pub struct Guard {
    previous: HWND,
    watching: Watching,
    /// Windows this guard changed.
    marked: Vec<HWND>,
    /// Set when the foreground had to be put back.
    pub restored: bool,
}

fn inside(window: HWND, point: POINT) -> bool {
    let mut r = RECT::default();
    unsafe { GetWindowRect(window, &mut r) }.is_ok()
        && point.x >= r.left
        && point.x < r.right
        && point.y >= r.top
        && point.y < r.bottom
}

/// Whether the person brought `current` forward themselves.
fn chosen_by_person(current: HWND, previous: HWND) -> bool {
    if input::recent_switch_key(THEIRS) {
        return true;
    }
    let Some(point) = input::recent_click(THEIRS) else {
        return false;
    };
    // A click inside their old window was meant for it, not for the new one.
    if inside(previous, point) {
        return false;
    }
    let hit = win::top_level_at(point.x, point.y);
    inside(current, point)
        || matches!(
            win::class_name(hit).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
        )
}

impl Guard {
    pub fn new(window: HWND) -> Self {
        input::start();
        let previous = unsafe { GetForegroundWindow() };
        let mut guard = Guard {
            previous,
            watching: Watching::Nothing,
            marked: Vec::new(),
            restored: false,
        };
        // The person is in this very window: leave activation alone.
        if previous.is_invalid() || win::belongs_to(previous, window) {
            return guard;
        }
        guard.watching = Watching::App(win::pid_and_thread(window).0);
        for w in std::iter::once(window).chain(win::popups_of(window)) {
            unsafe {
                let style = GetWindowLongPtrW(w, GWL_EXSTYLE);
                if style & NO_ACTIVATE == 0 {
                    SetWindowLongPtrW(w, GWL_EXSTYLE, style | NO_ACTIVATE);
                    guard.marked.push(w);
                }
            }
        }
        guard
    }

    /// Against whatever a program about to be started brings up.
    pub fn launch() -> Self {
        input::start();
        let previous = unsafe { GetForegroundWindow() };
        let existing = win::all_top_level().iter().map(|w| w.0 as isize).collect();
        Guard {
            previous,
            watching: if previous.is_invalid() {
                Watching::Nothing
            } else {
                Watching::Launch(existing)
            },
            marked: Vec::new(),
            restored: false,
        }
    }

    /// Puts the previous window back if the target app has come forward.
    pub fn check(&mut self) {
        if matches!(self.watching, Watching::Nothing) {
            return;
        }
        let current = unsafe { GetForegroundWindow() };
        if current.is_invalid() || current == self.previous {
            return;
        }
        let intruder = match &self.watching {
            Watching::App(pid) => win::pid_and_thread(current).0 == *pid,
            Watching::Launch(existing) => !existing.contains(&(current.0 as isize)),
            Watching::Nothing => false,
        };
        if chosen_by_person(current, self.previous) {
            if intruder {
                // They went to the app on purpose: stop protecting.
                self.release();
            } else {
                self.previous = current;
            }
        } else if intruder {
            self.restored |= restore(self.previous);
        }
    }

    fn release(&mut self) {
        self.watching = Watching::Nothing;
        for w in self.marked.drain(..) {
            unsafe {
                if IsWindow(Some(w)).as_bool() {
                    // Clear only our bit; the app may have changed others.
                    let style = GetWindowLongPtrW(w, GWL_EXSTYLE);
                    SetWindowLongPtrW(w, GWL_EXSTYLE, style & !NO_ACTIVATE);
                }
            }
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.check();
        self.release();
    }
}

impl comochi_core::platform::Guard for Guard {
    fn check(&mut self) {
        Guard::check(self);
    }
}
