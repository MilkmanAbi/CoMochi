//! What an operating system backend provides to the engine.
//!
//! Keep this as small as the engine needs: every item here has to be written
//! again for another operating system, and faked in the engine tests.

use crate::model::{Node, Rect};
use std::time::Duration;

/// The backend's own identifier for a window.
pub type WindowId = i64;

#[derive(Clone, Debug, Default)]
pub struct WindowInfo {
    pub id: WindowId,
    pub pid: u32,
    /// Lower-case executable name, for example `notepad.exe`.
    pub app: String,
    pub title: String,
    pub minimized: bool,
    /// False while a dialog blocks the window.
    pub enabled: bool,
    /// Visible frame in physical screen pixels.
    pub rect: Rect,
}

/// Pixels of one window.
pub struct Shot {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGB, row by row.
    pub rgb: Vec<u8>,
    /// Screen position of the top-left pixel.
    pub origin: (i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

/// Keys held down during a click, as in Shift+click to extend a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
}

impl Modifiers {
    pub fn any(self) -> bool {
        self.shift || self.ctrl
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// A screen position in physical pixels.
pub type Point = (i32, i32);

/// About how fast the pen travels, to tell before a drawing starts whether it
/// fits in the time a batch has left.
pub const PEN_PIXELS_PER_SECOND: f64 = 1000.0;

/// Pointer and touch movements beyond a click. Points are on screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    /// Mouse wheel notches at a point.
    Wheel {
        at: Point,
        direction: Direction,
        notches: u32,
    },
    Drag {
        from: Point,
        to: Point,
        button: Button,
    },
    Hover {
        at: Point,
        millis: u32,
    },
    Tap {
        at: Point,
        count: u32,
    },
    Hold {
        at: Point,
        millis: u32,
    },
    Swipe {
        at: Point,
        /// Where the fingers end, relative to where they start.
        by: Point,
        fingers: u32,
    },
    /// Two fingers around `at`; above 1 spreads them.
    Pinch {
        at: Point,
        scale: f64,
    },
    Rotate {
        at: Point,
        degrees: f64,
    },
    /// Pen strokes, each a line through its points.
    Draw {
        strokes: Vec<Vec<Point>>,
    },
}

/// Which input routes an action may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputRules {
    /// Real mouse and keyboard input, with the window in front, is allowed.
    pub real_input: bool,
    /// Prefer real input for keys and pointer clicks over posted messages.
    pub prefer_real: bool,
}

/// Why an action was not done.
#[derive(Clone, Debug)]
pub struct Refusal {
    /// A short stable word, for example `needs_foreground`.
    pub code: &'static str,
    pub detail: String,
}

impl Refusal {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Refusal {
            code,
            detail: detail.into(),
        }
    }
}

/// On success, the route that was used (`invoke`, `postmsg`, `foreground`...).
pub type Acted = Result<&'static str, Refusal>;

/// Live handles to the elements of one read of a window. A handle is the
/// `handle` stored on a [`Node`] of that same read.
pub trait Elements {
    /// The element's current name, to check it is still what the caller saw.
    fn name(&self, handle: u32) -> Option<String>;
    /// What a single click would do.
    fn press(&self, handle: u32, rules: InputRules) -> Acted;
    /// A pointer click on the element.
    fn click(
        &self,
        handle: u32,
        button: Button,
        count: u32,
        with: Modifiers,
        rules: InputRules,
    ) -> Acted;
    /// Replaces a value.
    fn set_value(&self, handle: u32, value: &str) -> Acted;
    /// Inserts text, into the focused control when `handle` is `None`.
    fn type_text(&self, handle: Option<u32>, text: &str, rules: InputRules) -> Acted;
    /// Scrolls the first scrollable element in `chain` (innermost first).
    fn scroll(&self, chain: &[u32], direction: Direction, pages: u32, rules: InputRules) -> Acted;
    /// A named secondary action.
    fn invoke(&self, handle: u32, action: &str, rules: InputRules) -> Acted;
    /// Scrolls the element into view if needed and gives its rectangle once it
    /// has stopped moving.
    fn reveal(&self, handle: u32) -> Option<Rect>;
    /// Scrolls the element into the window's view, with the wheel when the app
    /// cannot do it itself, and checks it got there.
    fn show(&self, handle: u32, rules: InputRules) -> Acted {
        let _ = rules;
        self.reveal(handle)
            .map(|_| "shown")
            .ok_or_else(|| Refusal::new("unsupported", "it cannot be scrolled into view"))
    }
    /// Selects the text from the start of one element to the end of another
    /// (the same for one element), as a person would by dragging over it.
    fn select_text(&self, _from: u32, _to: u32) -> Acted {
        Err(Refusal::new(
            "unsupported",
            "this app does not offer its text for selecting",
        ))
    }
    /// Moves keyboard focus to the element with Tab, or Shift+Tab when
    /// `estimate` is negative. `estimate` is the expected number of presses.
    /// Returns the presses used, negative for Shift+Tab.
    fn tab_to(&self, handle: u32, estimate: i32, rules: InputRules) -> Result<i32, Refusal>;
}

/// One read of a window.
pub struct Reading {
    pub root: Node,
    pub elements: Box<dyn Elements>,
    /// True when the tree was too large to read completely.
    pub truncated: bool,
}

/// How long the UI gets to react to an action.
#[derive(Clone, Copy, Debug)]
pub struct Settle {
    pub minimum: Duration,
    /// Quiet period that counts as settled.
    pub gap: Duration,
    pub maximum: Duration,
}

/// Listens for a window's changes, from before an action until it settles.
pub trait Watch {
    /// Waits, calling `tick` often. Returns false if still busy at the maximum.
    fn settle(&mut self, timing: Settle, tick: &mut dyn FnMut()) -> bool;
}

/// Keeps the person's window in front while another is acted on. Restores on
/// drop.
pub trait Guard {
    fn check(&mut self);
}

/// What to show and watch while the agent controls the screen.
#[derive(Clone, Debug, Default)]
pub struct ControlRequest {
    /// Swallow Escape and report it as a request to stop.
    pub stop_key: bool,
    /// A notice kept on screen while acting.
    pub banner: Option<String>,
    /// Keep the display on while acting.
    pub keep_display_on: bool,
    /// How long the banner, stop key and display stay after control ends, so
    /// they hold between one call and the next.
    pub linger: Duration,
}

/// An ongoing period of control. Ends on drop.
pub trait Control {
    /// The person used the mouse or keyboard since control began.
    fn touched(&self) -> bool;
    /// The person pressed the stop key.
    fn stop_requested(&self) -> bool;
}

pub trait Platform {
    fn windows(&mut self) -> Vec<WindowInfo>;
    fn window(&mut self, id: WindowId) -> Option<WindowInfo>;
    fn read(&mut self, id: WindowId) -> Result<Reading, String>;
    /// Open dialogs and menus of a window. Changes when one opens or closes.
    fn popups(&mut self, id: WindowId) -> Vec<WindowId>;
    /// The window the person is looking at, or 0.
    fn foreground(&mut self) -> WindowId;
    /// Tries to bring a window to the front.
    fn bring_forward(&mut self, id: WindowId) -> bool;
    /// A pointer click at a screen position inside a window.
    #[allow(clippy::too_many_arguments)]
    fn click_at(
        &mut self,
        id: WindowId,
        x: i32,
        y: i32,
        button: Button,
        count: u32,
        with: Modifiers,
        rules: InputRules,
    ) -> Acted;
    /// A key or shortcut such as `ctrl+s`, sent to a window.
    fn key(&mut self, id: WindowId, combo: &str, rules: InputRules) -> Acted;
    /// A gesture inside a window. Every point must be in that window.
    fn gesture(&mut self, id: WindowId, gesture: &Gesture, rules: InputRules) -> Acted;
    fn capture(&mut self, id: WindowId) -> Result<Shot, String>;
    /// Waits until a window's pixels stop changing (a blinking caret aside),
    /// for input an app may still be working through after the call that sent
    /// it returned. False if it was still changing at `timing.maximum`.
    fn wait_unchanged(&mut self, _id: WindowId, _timing: Settle) -> bool {
        true
    }
    /// Notes how busy the window's app is before input is sent, so that
    /// [`Platform::wait_unchanged`] counts only the work the input causes, not
    /// what the app does anyway (a playing video).
    fn note_baseline(&mut self, _id: WindowId) {}
    /// The top-level window at a screen point.
    fn window_at(&mut self, _at: Point) -> Option<WindowId> {
        None
    }
    /// Lines of text in a capture, with boxes in its pixels (OCR).
    fn read_text(&mut self, _shot: &Shot) -> Result<Vec<(String, Rect)>, String> {
        Err("unsupported: reading text from pixels is not available here".into())
    }
    /// Starts a program (already checked to be a plain program, its arguments
    /// by [`crate::launch::check_args`]) without asking for focus. `profile` is
    /// a folder of its own, for apps that would otherwise join a copy that runs
    /// elsewhere.
    fn launch(
        &mut self,
        program: &str,
        args: &[String],
        profile: Option<&std::path::Path>,
    ) -> Result<(), String>;
    /// Whether `app` runs in another Windows session of this user (the
    /// person's own desktop, seen from the separate one).
    fn running_elsewhere(&mut self, _app: &str) -> bool {
        false
    }
    fn watch(&mut self, pid: u32) -> Box<dyn Watch>;
    /// A number that grows whenever this process's windows change, for cheap
    /// waiting. `None` when it cannot be told; the caller then reads instead.
    fn activity(&mut self, _pid: u32) -> Option<u64> {
        None
    }
    fn guard(&mut self, id: WindowId) -> Box<dyn Guard>;
    /// A guard against windows that do not exist yet, around a program launch.
    fn guard_new_windows(&mut self) -> Box<dyn Guard>;
    /// Time since the person (not an agent) last used the mouse or keyboard.
    fn idle(&mut self) -> Duration;
    fn control(&mut self, request: &ControlRequest) -> Box<dyn Control>;
    /// A brief on-screen notice.
    fn notify(&mut self, text: &str);
    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
    /// A Windows permission prompt (or the like) is waiting for the person;
    /// nothing else can be used until it is answered.
    fn secure_prompt(&mut self) -> bool {
        false
    }
}
