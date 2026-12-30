//! Notices that an app's windows changed, without reading them: a count per
//! process, kept by one thread listening for accessibility events.
//!
//! Listening to every process costs a little for every change anywhere, so it
//! runs only while someone asks, and ends by itself soon after.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetWindowThreadProcessId, MsgWaitForMultipleObjectsEx, PeekMessageW, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

/// The listener ends when nobody has asked for this long.
const LINGER: Duration = Duration::from_secs(10);

struct State {
    counts: HashMap<u32, u64>,
    asked: Option<Instant>,
    running: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if object == crate::settle::OBJID_CARET || object == crate::settle::OBJID_CURSOR {
        return;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if let Ok(mut state) = STATE.lock() {
        if let Some(state) = state.as_mut() {
            *state.counts.entry(pid).or_default() += 1;
        }
    }
}

/// How many changes this process has made since listening began. `None` if
/// Windows refused to report them.
pub fn count(pid: u32) -> Option<u64> {
    let start = {
        let mut state = STATE.lock().ok()?;
        let state = state.get_or_insert_with(|| State {
            counts: HashMap::new(),
            asked: None,
            running: false,
        });
        state.asked = Some(Instant::now());
        if state.running {
            return Some(state.counts.get(&pid).copied().unwrap_or(0));
        }
        state.running = true;
        // Starting again: old counts stay, so a number never goes down.
        state.counts.get(&pid).copied().unwrap_or(0)
    };
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || listen(&ready));
    let listening = started
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or(false);
    listening.then_some(start)
}

fn listen(ready: &mpsc::Sender<bool>) {
    let hooks: Vec<HWINEVENTHOOK> = crate::settle::RANGES
        .iter()
        .map(|&(low, high)| unsafe {
            SetWinEventHook(
                low,
                high,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        })
        .filter(|h| !h.is_invalid())
        .collect();
    let _ = ready.send(!hooks.is_empty());
    loop {
        unsafe {
            MsgWaitForMultipleObjectsEx(None, 1000, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        let Ok(mut state) = STATE.lock() else { break };
        let Some(state) = state.as_mut() else { break };
        if hooks.is_empty() || state.asked.is_none_or(|t| t.elapsed() > LINGER) {
            state.running = false;
            break;
        }
    }
    for hook in hooks {
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
    }
}
