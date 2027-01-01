//! `comochi-practice`: a pretend email, for practising with the mochi. It is an
//! ordinary window with ordinary buttons, so the guide, a screen reader and
//! ask-first treat it as they would a real one. It opens no connection and
//! writes no file: nothing in it can be sent.

#![windows_subsystem = "windows"]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    window::run()
}

#[cfg(windows)]
mod window {
    use std::cell::Cell;
    use windows::core::{w, Result, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, CLEARTYPE_QUALITY, COLOR_WINDOW, DEFAULT_CHARSET, HBRUSH,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows::Win32::UI::HiDpi::{
        GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const TITLE: PCWSTR = w!("Practice email");
    const REPLY: i32 = 101;
    const DELETE: i32 = 102;
    const MESSAGE: i32 = 103;
    const PHOTO: i32 = 104;
    const SEND: i32 = 105;
    const ADDED: i32 = 106;
    const RESULT: i32 = 107;
    const AGAIN: i32 = 108;
    const CLOSE: i32 = 109;

    /// What each page shows.
    const INBOX: &[i32] = &[201, 202, REPLY, DELETE];
    const WRITING: &[i32] = &[203, 204, MESSAGE, PHOTO, ADDED, SEND];
    const ENDED: &[i32] = &[RESULT, AGAIN, CLOSE];

    thread_local! {
        static PHOTO_IN: Cell<bool> = const { Cell::new(false) };
    }

    /// Larger words when the person has asked Windows for them.
    fn words() -> f32 {
        let mut percent = 100u32;
        let mut size = 4;
        // SAFETY: the value is four bytes, as said.
        unsafe {
            let _ = RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Accessibility"),
                w!("TextScaleFactor"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut percent).cast()),
                Some(&mut size),
            );
        }
        percent.clamp(100, 225) as f32 / 100.0
    }

    /// The window grows with its words, as far as the screen allows.
    fn scale(v: i32) -> i32 {
        // SAFETY: plain questions about the system.
        let (dpi, tall) = unsafe { (GetDpiForSystem() as i32, GetSystemMetrics(SM_CYSCREEN)) };
        let room = (tall * 96 / dpi) as f32 / 560.0;
        (v as f32 * words().min(room.max(1.0))) as i32 * dpi / 96
    }

    fn item(window: HWND, id: i32) -> HWND {
        // SAFETY: our own window; a missing control is a null handle.
        unsafe { GetDlgItem(Some(window), id).unwrap_or_default() }
    }

    fn set(window: HWND, id: i32, text: &str) {
        // SAFETY: the string lives through the call.
        unsafe {
            let _ = SetWindowTextW(item(window, id), &HSTRING::from(text));
        }
    }

    fn page(window: HWND, shown: &[i32], focus: i32) {
        for id in INBOX.iter().chain(WRITING).chain(ENDED) {
            let how = if shown.contains(id) { SW_SHOW } else { SW_HIDE };
            // SAFETY: as above.
            unsafe {
                let _ = ShowWindow(item(window, *id), how);
            }
        }
        unsafe {
            let _ = SetFocus(Some(item(window, focus)));
        }
    }

    fn start(window: HWND) {
        PHOTO_IN.set(false);
        set(window, MESSAGE, "");
        set(window, ADDED, "No photo yet.");
        page(window, INBOX, REPLY);
    }

    fn end(window: HWND, text: &str) {
        set(window, RESULT, text);
        page(window, ENDED, AGAIN);
    }

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        match message {
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                REPLY => page(window, WRITING, MESSAGE),
                DELETE => end(window, "Deleted. This was only practice."),
                PHOTO => {
                    PHOTO_IN.set(true);
                    set(window, ADDED, "garden.jpg is added.");
                }
                SEND => end(
                    window,
                    if PHOTO_IN.get() {
                        "Sent, with your photo.\n\nThis was practice, so nothing left your computer."
                    } else {
                        "Sent, but without a photo.\n\nThis was practice, so nothing left your \
                         computer. You can start again."
                    },
                ),
                AGAIN => start(window),
                CLOSE => unsafe {
                    let _ = DestroyWindow(window);
                },
                _ => {}
            },
            // White behind the words, as the window is.
            WM_CTLCOLORSTATIC => return LRESULT((COLOR_WINDOW.0 + 1) as isize),
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            _ => return unsafe { DefWindowProcW(window, message, w, l) },
        }
        LRESULT(0)
    }

    pub fn run() -> Result<()> {
        // SAFETY: ordinary window making; the class lives as long as the program.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // One is enough.
            if let Ok(open) = FindWindowW(w!("CoMochiPractice"), None) {
                let _ = ShowWindow(open, SW_RESTORE);
                let _ = SetForegroundWindow(open);
                let _ = SendMessageW(open, WM_COMMAND, Some(WPARAM(AGAIN as usize)), None);
                return Ok(());
            }
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: w!("CoMochiPractice"),
                hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
                ..Default::default()
            });
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("CoMochiPractice"),
                TITLE,
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                scale(60),
                scale(40),
                scale(560),
                scale(440),
                None,
                None,
                Some(instance),
                None,
            )?;
            let font = CreateFontW(
                -scale(20),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                Default::default(),
                Default::default(),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let button = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
            let edit = (WS_TABSTOP | WS_BORDER).0 | (ES_MULTILINE | ES_AUTOVSCROLL) as u32;
            // A label made just before a field becomes its name.
            for (class, text, id, style, (x, y, wide, tall)) in [
                (w!("STATIC"), "From: Priya", 201, 0, (24, 20, 490, 30)),
                (
                    w!("STATIC"),
                    "Hi! Do you have a photo of the garden?",
                    202,
                    0,
                    (24, 64, 490, 90),
                ),
                (w!("BUTTON"), "Reply", REPLY, button, (24, 180, 160, 56)),
                (w!("BUTTON"), "Delete", DELETE, button, (204, 180, 160, 56)),
                (w!("STATIC"), "To: Priya", 203, 0, (24, 20, 490, 30)),
                (w!("STATIC"), "Message", 204, 0, (24, 60, 490, 30)),
                (w!("EDIT"), "", MESSAGE, edit, (24, 94, 490, 110)),
                (
                    w!("BUTTON"),
                    "Add a photo",
                    PHOTO,
                    button,
                    (24, 224, 200, 56),
                ),
                (w!("STATIC"), "", ADDED, 0, (244, 238, 270, 30)),
                (w!("BUTTON"), "Send", SEND, button, (24, 304, 200, 56)),
                (w!("STATIC"), "", RESULT, 0, (24, 24, 490, 150)),
                (
                    w!("BUTTON"),
                    "Start again",
                    AGAIN,
                    button,
                    (24, 200, 200, 56),
                ),
                (w!("BUTTON"), "Close", CLOSE, button, (244, 200, 160, 56)),
            ] {
                let child = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    &HSTRING::from(text),
                    WINDOW_STYLE(style) | WS_CHILD,
                    scale(x),
                    scale(y),
                    scale(wide),
                    scale(tall),
                    Some(window),
                    Some(HMENU(id as isize as *mut _)),
                    None,
                    None,
                )?;
                SendMessageW(
                    child,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            let _ = ShowWindow(window, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(window);
            start(window);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                // Tab and Shift+Tab between controls, as dialogs do.
                if IsDialogMessageW(window, &message).as_bool() {
                    continue;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }
}
