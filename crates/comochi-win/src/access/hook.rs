//! The keyboard, for the command layer. The leader is an ordinary Windows
//! shortcut; only after it does a hook take the keys, and only until the layer
//! ends. At any other time nothing here sees a key.
//!
//! The hook answers at once and does nothing else, so typing is never slowed.
//! Escape gives the keyboard back from inside the hook itself, whatever state
//! the rest of the program is in.

use super::Event;
use crate::act::keys;
use crate::input::OURS;
use comochi_core::access::keys::Key;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, KillTimer, PostThreadMessageW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_UP, MSG, WH_KEYBOARD_LL, WM_APP,
    WM_HOTKEY, WM_QUIT, WM_TIMER,
};

const LEADER: i32 = 0x4D43;
const SWITCH: i32 = 0x4D44;
const CAPTURE: u32 = WM_APP + 1;
const KEYS: u32 = WM_APP + 2;

static CAPTURING: AtomicBool = AtomicBool::new(false);
/// Keys whose press was taken, so their release is too.
static HELD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static EVENTS: Mutex<Option<Sender<Event>>> = Mutex::new(None);

fn tell(event: Event) -> bool {
    EVENTS
        .lock()
        .is_ok_and(|e| e.as_ref().is_some_and(|tx| tx.send(event).is_ok()))
}

fn meaning(vk: u32) -> Key {
    match vk {
        0x1B => Key::Escape,
        0x0D => Key::Enter,
        0x20 => Key::Space,
        0x08 => Key::Back,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x30..=0x39 | 0x41..=0x5A => {
            char::from_u32(vk).map_or(Key::Other, |c| Key::Char(c.to_ascii_lowercase()))
        }
        0x60..=0x69 => Key::Char((b'0' + (vk - 0x60) as u8) as char),
        0x6B | 0xBB => Key::Char('='),
        0x6D | 0xBD => Key::Char('-'),
        0xBC => Key::Char(','),
        0xBE => Key::Char('.'),
        0xBF => Key::Char('/'),
        _ => Key::Other,
    }
}

fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Whether Ctrl, Alt or Windows is down: such combinations stay the system's
/// and the app's.
fn combining() -> bool {
    [0x11, 0x12, 0x5B, 0x5C]
        .iter()
        .any(|k| unsafe { GetAsyncKeyState(*k) } < 0)
}

/// Whether to swallow a key event; tells the layer about presses.
fn take(vk: u32, up: bool, combined: bool) -> bool {
    let (slot, bit) = (&HELD[(vk as usize / 64) % 4], 1u64 << (vk % 64));
    if up {
        return slot.fetch_and(!bit, SeqCst) & bit != 0;
    }
    if !CAPTURING.load(SeqCst) || is_modifier(vk) || combined {
        // Held down since the layer ended: still ours until released.
        return slot.load(SeqCst) & bit != 0;
    }
    let again = slot.fetch_or(bit, SeqCst) & bit != 0;
    let key = meaning(vk);
    let repeats = matches!(
        key,
        Key::Left | Key::Right | Key::Up | Key::Down | Key::Back
    );
    if key == Key::Escape {
        CAPTURING.store(false, SeqCst);
    }
    if (!again || repeats) && !tell(Event::Key(key)) {
        CAPTURING.store(false, SeqCst);
    }
    true
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for this hook, lparam points at the event for the call's length.
        let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        // An on-screen keyboard or a switch box is the person too; only what
        // CoMochi itself sends is not.
        if event.dwExtraInfo != OURS
            && take(event.vkCode, event.flags.contains(LLKHF_UP), combining())
        {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

pub struct Keys {
    thread: u32,
}

fn hotkey(id: i32, text: &str) -> Result<(), String> {
    let combo = keys::parse(text).ok_or_else(|| format!("{text} is not a key"))?;
    let mut held = HOT_KEY_MODIFIERS(0);
    for m in &combo.modifiers {
        held |= match *m {
            keys::SHIFT => MOD_SHIFT,
            keys::CONTROL => MOD_CONTROL,
            keys::ALT => MOD_ALT,
            _ => MOD_WIN,
        };
    }
    unsafe { RegisterHotKey(None, id, held | MOD_NOREPEAT, u32::from(combo.key)) }
        .map_err(|_| format!("{text} is taken by another program"))
}

/// What to register: the leader, and the switch that starts scanning.
struct Wanted {
    leader: Option<String>,
    switch: Option<String>,
    reply: Sender<Result<(), String>>,
}
static WANTED: Mutex<Option<Wanted>> = Mutex::new(None);

impl Keys {
    pub fn start(events: Sender<Event>) -> Result<Keys, String> {
        if let Ok(mut slot) = EVENTS.lock() {
            *slot = Some(events);
        }
        let (ready, started) = mpsc::channel();
        std::thread::spawn(move || run(&ready));
        started
            .recv_timeout(Duration::from_secs(2))
            .map(|thread| Keys { thread })
            .map_err(|_| "the keyboard thread did not start".to_string())
    }

    fn post(&self, message: u32, w: usize) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, message, WPARAM(w), LPARAM(0));
        }
    }

    /// Takes the keyboard, or gives it back.
    pub fn capture(&self, on: bool) {
        CAPTURING.store(on, SeqCst);
        self.post(CAPTURE, usize::from(on));
    }

    pub fn shortcuts(&self, leader: Option<&str>, switch: Option<&str>) -> Result<(), String> {
        let (reply, answer) = mpsc::channel();
        if let Ok(mut wanted) = WANTED.lock() {
            *wanted = Some(Wanted {
                leader: leader.map(str::to_string),
                switch: switch.map(str::to_string),
                reply,
            });
        }
        self.post(KEYS, 0);
        answer
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_else(|_| Err("the keyboard thread did not answer".into()))
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        CAPTURING.store(false, SeqCst);
        self.post(WM_QUIT, 0);
    }
}

fn run(ready: &Sender<u32>) {
    let mut message = MSG::default();
    unsafe {
        // Makes the thread's message queue, so nothing posted is lost.
        let _ = windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
            &mut message,
            None,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::PM_NOREMOVE,
        );
        let _ = ready.send(GetCurrentThreadId());
    }
    let mut hook: Option<HHOOK> = None;
    let mut timer = 0;
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        match message.message {
            WM_HOTKEY if message.wParam.0 == LEADER as usize => {
                tell(Event::Leader);
            }
            WM_HOTKEY if message.wParam.0 == SWITCH as usize => {
                tell(Event::Switch);
            }
            CAPTURE if message.wParam.0 == 1 => {
                if hook.is_none() {
                    hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) }.ok();
                    if hook.is_none() {
                        CAPTURING.store(false, SeqCst);
                        tell(Event::Key(Key::Escape));
                    }
                }
            }
            CAPTURE => {
                // The hook stays until every key it took has been let go.
                if timer == 0 {
                    timer = unsafe { SetTimer(None, 0, 100, None) };
                }
            }
            WM_TIMER => {
                let done = HELD.iter().all(|h| h.load(SeqCst) == 0);
                if CAPTURING.load(SeqCst) || done {
                    unsafe {
                        let _ = KillTimer(None, timer);
                    }
                    timer = 0;
                }
                if done && !CAPTURING.load(SeqCst) {
                    if let Some(h) = hook.take() {
                        unsafe {
                            let _ = UnhookWindowsHookEx(h);
                        }
                    }
                }
            }
            KEYS => {
                let Some(wanted) = WANTED.lock().ok().and_then(|mut w| w.take()) else {
                    continue;
                };
                let mut result = Ok(());
                for (id, text) in [(LEADER, wanted.leader), (SWITCH, wanted.switch)] {
                    unsafe {
                        let _ = UnregisterHotKey(None, id);
                    }
                    if let Some(text) = text {
                        result = result.and(hotkey(id, &text));
                    }
                }
                let _ = wanted.reply.send(result);
            }
            _ => {}
        }
    }
    if let Some(h) = hook {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_are_taken_with_their_releases_and_nothing_else_is() {
        let _turn = crate::input::turn();
        let (tx, rx) = mpsc::channel();
        *EVENTS.lock().unwrap() = Some(tx);
        let (s, shift, escape) = (0x53, 0xA0, 0x1B);
        // Before the layer opens the app has every key.
        assert!(!take(s, false, false) && !take(s, true, false));
        CAPTURING.store(true, SeqCst);
        // Pressed before, released during: the app saw it go down.
        assert!(!take(0x41, true, false));
        assert!(!take(shift, false, false), "Shift stays the system's");
        assert!(!take(0x09, false, true), "so does Alt+Tab");
        assert!(take(s, false, false));
        // Holding a key down is one press.
        assert!(take(s, false, false));
        CAPTURING.store(false, SeqCst);
        // Released after the layer has gone: still ours, once.
        assert!(take(s, true, false));
        assert!(!take(s, true, false));

        CAPTURING.store(true, SeqCst);
        assert!(take(escape, false, false));
        assert!(
            !CAPTURING.load(SeqCst),
            "Escape frees the keyboard by itself"
        );
        assert!(take(escape, true, false));
        let keys: Vec<Key> = rx
            .try_iter()
            .filter_map(|e| match e {
                Event::Key(k) => Some(k),
                _ => None,
            })
            .collect();
        assert_eq!(keys, [Key::Char('s'), Key::Escape]);

        // With nobody listening the keyboard is given back.
        drop(rx);
        CAPTURING.store(true, SeqCst);
        take(s, false, false);
        assert!(!CAPTURING.load(SeqCst));
        take(s, true, false);
    }
}
