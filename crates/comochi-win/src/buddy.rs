//! The mochi on the desktop belongs to the tray program. This is what the rest
//! of CoMochi needs to know: how to get it out of the way of a click.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_APP,
};

pub const CLASS: PCWSTR = w!("CoMochiBuddy");
/// Asks it to let clicks through for a moment.
pub const MAKE_WAY: u32 = WM_APP + 20;

/// If `window` is the mochi, has it step aside. Whether it was.
pub(crate) fn make_way(window: HWND) -> bool {
    let mut name = [0u16; 32];
    unsafe {
        let length = GetClassNameW(window, &mut name).max(0) as usize;
        if name[..length] != *CLASS.as_wide() {
            return false;
        }
        SendMessageTimeoutW(
            window,
            MAKE_WAY,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            300,
            None,
        )
        .0 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};

    #[test]
    #[ignore = "needs the mochi on the desktop, with nothing above it"]
    fn what_is_under_the_mochi_is_found() {
        crate::init().unwrap();
        let mochi = unsafe { FindWindowW(CLASS, None) }.unwrap();
        let mut r = RECT::default();
        unsafe { GetWindowRect(mochi, &mut r) }.unwrap();
        let (x, y) = ((r.left + r.right) / 2, r.top + (r.bottom - r.top) * 7 / 10);
        let hit = |x, y| unsafe {
            windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(
                windows::Win32::Foundation::POINT { x, y },
            )
        };
        assert_eq!(hit(x, y), mochi, "the mochi is there");
        assert_ne!(hit(r.left + 2, r.top + 2), mochi, "its corner is not");
        assert_eq!(crate::win::top_level_at(x, y), mochi, "looking is no press");
        assert_ne!(crate::win::about_to_press(x, y), mochi);
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert_eq!(hit(x, y), mochi, "it is back");
    }
}
