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
//! | [`capture`] | Pixels of one window |
//! | [`power`] | Keeping the machine awake |
//! | [`dialog`] | Questions for the person |
//! | [`session`] | Child sessions, the base of the separate desktop |
//! | [`logging`] | A log file for programs without a console |

#![cfg(windows)]

pub mod act;
pub mod banner;
pub mod capture;
pub mod dialog;
pub mod focus;
pub mod input;
pub mod logging;
pub mod platform;
pub mod power;
pub mod process;
pub mod session;
pub mod settle;
pub mod uia;
pub mod win;

pub use platform::WindowsPlatform;
pub use power::WindowsPower;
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
