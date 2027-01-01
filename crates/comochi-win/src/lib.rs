//! The Windows backend.
//!
//! | Module | Does |
//! |---|---|
//! | [`platform`] | Implements the engine's `Platform` from the modules below |
//! | [`win`], [`process`] | Top-level windows and the processes behind them |
//! | [`uia`] | Reads a window through UI Automation |
//! | [`act`] | Acts on elements: accessibility patterns, posted messages or real input |
//! | [`focus`] | Keeps the person's window in front |
//! | [`input`] | Notices the person's own mouse and keyboard, and the stop key |
//! | [`banner`] | The on-screen notice |
//! | [`settle`] | Waits until an app stops changing |
//! | [`pulse`] | Counts an app's changes, for waiting without reading |
//! | [`capture`] | Pixels of one window |
//! | [`power`] | Keeping the machine awake |
//! | [`dialog`] | Questions for the person |
//! | [`session`] | Child sessions, the base of the separate desktop |
//! | [`overlay`] | Highlights, arrows and captions drawn over the screen |
//! | [`magnify`] | Full-screen zoom and colour filters |
//! | [`speech`], [`sound`] | Speaking to the person, and chimes |
//! | [`access`] | The person's own tools: hearing windows, keys, pointer aids, colours |
//! | [`white`] | Where white is, for colour effects with HDR on |
//! | [`toast`] | Windows notifications, their buttons, and the stop shortcut |
//! | [`presenter`] | Implements the engine's `Presenter` from the three above |
//! | [`logging`] | A log file for programs without a console |
//! | [`update`] | Newer releases from GitHub, and installing them |

#![cfg(windows)]

pub mod access;
pub mod act;
pub mod ai;
pub mod ask;
pub mod banner;
pub mod buddy;
pub mod capture;
pub mod dialog;
pub mod focus;
pub mod http;
pub mod input;
pub mod lens;
pub mod logging;
pub mod magnify;
pub mod ocr;
pub mod overlay;
pub mod panel;
pub mod platform;
pub mod power;
pub mod presenter;
pub mod process;
pub mod pulse;
pub mod session;
pub mod settle;
pub mod sound;
pub mod speech;
pub mod toast;
pub mod uia;
pub mod update;
pub mod white;
pub mod win;

pub use platform::WindowsPlatform;
pub use power::WindowsPower;
pub use presenter::WindowsPresenter;
pub use windows::core::{Error, Result};

use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Makes every coordinate a physical pixel, for programs with windows of their
/// own. They choose their own COM apartment.
pub fn init_ui() {
    // Fails harmlessly if a manifest already set it.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Call once on the thread that will drive windows, before anything else. Makes
/// every coordinate a physical pixel and joins the multithreaded COM apartment.
pub fn init() -> Result<()> {
    init_ui();
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
}
