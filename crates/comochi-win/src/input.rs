//! The person's own input, told apart from what software sends.
//!
//! Low-level hooks see every keyboard and mouse event and whether it was
//! injected. The hook thread does nothing but this, so input is never delayed.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, OnceLock};
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, LASTINPUTINFO, VK_ESCAPE, VK_LMENU, VK_LWIN, VK_MENU, VK_RMENU, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLKHF_UP, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_RBUTTONDOWN,
};

/// Goes with everything CoMochi itself sends, to tell it from what the person
/// sends through an on-screen keyboard, an eye tracker or a switch box, which
/// Windows also calls injected.
pub const OURS: usize = 0x4D6F_6368;
/// Windows marks the mouse messages it makes from touch and pen this way.
const FROM_TOUCH: usize = 0xFF51_5700;

fn software(injected: bool, extra: usize) -> bool {
    injected && (extra == OURS || extra & 0xFFFF_FF00 == FROM_TOUCH)
}

/// Times CoMochi moved or clicked the pointer, for an agent or for the person.
static OUR_MOVES: AtomicU64 = AtomicU64::new(0);

/// Call before and after moving or clicking the pointer.
pub fn we_moved() {
    OUR_MOVES.fetch_add(1, SeqCst);
}

/// Changes whenever the pointer was moved by CoMochi.
pub fn our_moves() -> u64 {
    OUR_MOVES.load(SeqCst)
}

/// Physical events seen.
static EVENTS: AtomicU64 = AtomicU64::new(0);
/// Tick of the last physical event.
static LAST: AtomicU64 = AtomicU64::new(0);
/// Tick and place of the last physical button press.
static CLICK_TICK: AtomicU64 = AtomicU64::new(0);
static CLICK_POINT: AtomicI64 = AtomicI64::new(0);
/// Tick of the last physical Alt or Windows key.
static SWITCH_TICK: AtomicU64 = AtomicU64::new(0);

/// The stop key is armed while anyone holds it, and until a deadline after.
static ARMED: AtomicU32 = AtomicU32::new(0);
static ARMED_UNTIL: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static SWALLOWED: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    unsafe { GetTickCount64() }
}

fn physical() {
    EVENTS.fetch_add(1, SeqCst);
    LAST.store(now(), SeqCst);
}

fn armed() -> bool {
    ARMED.load(SeqCst) > 0 || now() < ARMED_UNTIL.load(SeqCst)
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for this hook, lparam points at the event for the call's length.
        let event = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) };
        if !software(event.flags & LLMHF_INJECTED != 0, event.dwExtraInfo) {
            physical();
            if matches!(
                message.0 as u32,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
            ) {
                let packed = (i64::from(event.pt.x) << 32) | i64::from(event.pt.y as u32);
                CLICK_POINT.store(packed, SeqCst);
                CLICK_TICK.store(now(), SeqCst);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: as above.
        let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if !software(event.flags.contains(LLKHF_INJECTED), event.dwExtraInfo) {
            physical();
            let key = event.vkCode as u16;
            if [VK_MENU, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN]
                .iter()
                .any(|k| k.0 == key)
            {
                SWITCH_TICK.store(now(), SeqCst);
            }
            if key == VK_ESCAPE.0 {
                let up = event.flags.contains(LLKHF_UP);
                // Swallow the whole press, so the app does not also act on it.
                if !up && armed() {
                    STOP.store(true, SeqCst);
                    SWALLOWED.store(true, SeqCst);
                    return LRESULT(1);
                }
                if up && SWALLOWED.swap(false, SeqCst) {
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

/// Time since any input, injected or not.
fn session_idle() -> Duration {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return Duration::ZERO;
    }
    // Both wrap after 49 days; the subtraction allows for it.
    Duration::from_millis(u64::from(
        unsafe { GetTickCount() }.wrapping_sub(info.dwTime),
    ))
}

/// Starts watching, once per process. False if Windows refused the hooks.
pub fn start() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        LAST.store(
            now().saturating_sub(session_idle().as_millis() as u64),
            SeqCst,
        );
        let (ready, started) = mpsc::channel();
        std::thread::spawn(move || unsafe {
            let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
            let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
            let ok = keys.is_ok() && mouse.is_ok();
            let _ = ready.send(ok);
            if ok {
                let mut message = MSG::default();
                // Hooks are called while this thread waits for messages.
                while GetMessageW(&mut message, None, 0, 0).as_bool() {}
            }
        });
        started
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false)
    })
}

/// Time since the person last used the mouse or keyboard.
pub fn idle() -> Duration {
    if start() {
        Duration::from_millis(now().saturating_sub(LAST.load(SeqCst)))
    } else {
        session_idle()
    }
}

/// Counts physical events; a changed value means the person did something.
pub fn events() -> u64 {
    EVENTS.load(SeqCst)
}

/// Where the person last pressed a mouse button, if that was within `within`.
pub fn recent_click(within: Duration) -> Option<POINT> {
    let at = CLICK_TICK.load(SeqCst);
    (at != 0 && now().saturating_sub(at) <= within.as_millis() as u64).then(|| {
        let packed = CLICK_POINT.load(SeqCst);
        POINT {
            x: (packed >> 32) as i32,
            y: packed as u32 as i32,
        }
    })
}

/// Where the person last pressed a mouse button, if that was within `within`.
/// Same as [`recent_click`]; named for waiting on a click.
pub fn clicked_since(within: Duration) -> Option<POINT> {
    recent_click(within)
}

/// Whether the person pressed Alt or the Windows key within `within`.
pub fn recent_switch_key(within: Duration) -> bool {
    let at = SWITCH_TICK.load(SeqCst);
    at != 0 && now().saturating_sub(at) <= within.as_millis() as u64
}

/// Makes Escape a stop request until [`disarm`].
pub fn arm() {
    ARMED.fetch_add(1, SeqCst);
}

/// Releases one [`arm`], keeping the key armed for `linger` more.
pub fn disarm(linger: Duration) {
    ARMED_UNTIL.fetch_max(now() + linger.as_millis() as u64, SeqCst);
    if ARMED.load(SeqCst) > 0 {
        ARMED.fetch_sub(1, SeqCst);
    }
}

/// The stop key was pressed and nobody has dealt with it yet.
pub fn stop_pressed() -> bool {
    STOP.load(SeqCst)
}

/// Forgets a stop that has been dealt with, and any lingering arming, so the
/// person's next Escape reaches their own app.
pub fn clear_stop() {
    ARMED_UNTIL.store(0, SeqCst);
    STOP.store(false, SeqCst);
}

/// Tests that press real keys, or change what hooks do, take turns.
#[cfg(test)]
pub fn turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };

    /// Presses a key that Windows leaves unassigned, so no program minds.
    fn tap(mark: usize) {
        for flags in [Default::default(), KEYEVENTF_KEYUP] {
            let key = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0xE8),
                        dwFlags: flags,
                        dwExtraInfo: mark,
                        ..Default::default()
                    },
                },
            };
            unsafe { SendInput(&[key], std::mem::size_of::<INPUT>() as i32) };
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    #[test]
    fn the_running_hook_counts_the_person_and_not_comochi() {
        let _turn = turn();
        if !start() {
            eprintln!("skipped: no hooks here");
            return;
        }
        let before = events();
        tap(0);
        assert!(events() >= before + 2, "an on-screen keyboard's key");
        // The real person may type meanwhile, so one quiet try is enough.
        let quiet = (0..20).any(|_| {
            let before = events();
            tap(OURS);
            events() == before
        });
        assert!(quiet, "CoMochi's own keys were counted as the person's");
    }

    #[test]
    fn an_on_screen_keyboard_is_the_person_and_comochi_is_not() {
        assert!(!software(false, 0));
        assert!(!software(true, 0), "an on-screen keyboard");
        assert!(software(true, OURS));
        assert!(software(true, 0xFF51_578A), "CoMochi's own touch");
        assert!(!software(false, 0xFF51_578A), "a finger");
    }
}
