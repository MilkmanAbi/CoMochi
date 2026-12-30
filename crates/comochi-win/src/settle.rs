//! Waiting for a window to finish reacting, by listening for accessibility
//! events from its process instead of sleeping for a fixed time.

use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

thread_local! {
    static LAST_EVENT: Cell<Option<Instant>> = const { Cell::new(None) };
    static EVENTS: Cell<u32> = const { Cell::new(0) };
}

pub(crate) const OBJID_CARET: i32 = -8;
pub(crate) const OBJID_CURSOR: i32 = -9;

/// Menus and dialogs; object create/destroy/show/hide/reorder/focus/selection
/// and state; name; value. Location changes are left out: they never stop.
pub(crate) const RANGES: [(u32, u32); 4] = [
    (0x0004, 0x0011),
    (0x8000, 0x800A),
    (0x800C, 0x800C),
    (0x800E, 0x800E),
];

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: windows::Win32::Foundation::HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_CARET && object != OBJID_CURSOR {
        LAST_EVENT.set(Some(Instant::now()));
        EVENTS.set(EVENTS.get().saturating_add(1));
    }
}

/// Install before acting; events queue until [`Watch::wait`] pumps them. Must
/// be used on the thread that created it.
pub struct Watch {
    hooks: Vec<HWINEVENTHOOK>,
}

pub struct Settled {
    /// False when the app was still busy at the deadline.
    pub quiet: bool,
    pub events: u32,
    pub elapsed: Duration,
}

impl Watch {
    pub fn new(pid: u32) -> Self {
        LAST_EVENT.set(None);
        EVENTS.set(0);
        let hooks = RANGES
            .iter()
            .map(|&(low, high)| unsafe {
                SetWinEventHook(
                    low,
                    high,
                    None,
                    Some(on_event),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            })
            .filter(|h| !h.is_invalid())
            .collect();
        Watch { hooks }
    }

    /// Returns once at least `minimum` has passed and no event has arrived for
    /// `gap`, or at `maximum`.
    pub fn wait(&self, minimum: Duration, gap: Duration, maximum: Duration) -> Settled {
        self.wait_with(minimum, gap, maximum, || {})
    }

    /// Like [`Watch::wait`], calling `tick` every few milliseconds.
    pub fn wait_with(
        &self,
        minimum: Duration,
        gap: Duration,
        maximum: Duration,
        mut tick: impl FnMut(),
    ) -> Settled {
        let start = Instant::now();
        loop {
            pump(Duration::from_millis(5));
            tick();
            let now = Instant::now();
            let elapsed = now - start;
            let idle = LAST_EVENT
                .get()
                .is_none_or(|t| now.duration_since(t) >= gap);
            if (elapsed >= minimum && idle) || elapsed >= maximum {
                return Settled {
                    quiet: idle,
                    events: EVENTS.get(),
                    elapsed,
                };
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for &hook in &self.hooks {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}

/// Waits up to `timeout` for messages and dispatches whatever arrived.
fn pump(timeout: Duration) {
    unsafe {
        MsgWaitForMultipleObjectsEx(
            None,
            timeout.as_millis() as u32,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

impl comochi_core::platform::Watch for Watch {
    fn settle(&mut self, timing: comochi_core::platform::Settle, tick: &mut dyn FnMut()) -> bool {
        self.wait_with(timing.minimum, timing.gap, timing.maximum, tick)
            .quiet
    }
}
