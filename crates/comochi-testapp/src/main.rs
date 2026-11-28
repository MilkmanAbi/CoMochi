//! A small window with ordinary Win32 controls, used as the target of the
//! end-to-end tests. It writes what happened to it to a log file, so tests can
//! check effects independently of what CoMochi reports.
//!
//! Usage: comochi-testapp <log file> <title>

#![windows_subsystem = "windows"]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    app::run()
}

#[cfg(windows)]
mod app {
    use std::io::Write;
    use std::sync::OnceLock;
    use windows::core::{w, Result, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{GetStockObject, COLOR_BTNFACE, DEFAULT_GUI_FONT, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{
        GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const EDIT: i32 = 101;
    const APPLY: i32 = 102;
    const STATUS: i32 = 103;
    const CHECK: i32 = 104;
    const LIST: i32 = 105;
    const OPEN: i32 = 106;
    const SECRET: i32 = 108;
    const DISABLED: i32 = 109;
    const COMBO: i32 = 110;
    const OK: i32 = 1;
    const CANCEL: i32 = 2;
    /// Closes itself eventually, so a failed test leaves nothing behind.
    const LIFETIME_MS: u32 = 180_000;

    static LOG: OnceLock<String> = OnceLock::new();

    fn log(entry: &str) {
        if let Some(path) = LOG.get() {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(f, "{entry}");
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn scale(v: i32) -> i32 {
        v * unsafe { GetDpiForSystem() } as i32 / 96
    }

    fn control(
        parent: HWND,
        class: PCWSTR,
        text: &str,
        id: i32,
        style: u32,
        (x, y, width, height): (i32, i32, i32, i32),
    ) -> Result<HWND> {
        let text = wide(text);
        unsafe {
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR(text.as_ptr()),
                WINDOW_STYLE(style) | WS_CHILD | WS_VISIBLE,
                scale(x),
                scale(y),
                scale(width),
                scale(height),
                Some(parent),
                Some(HMENU(id as isize as *mut _)),
                None,
                None,
            )?;
            SendMessageW(
                child,
                WM_SETFONT,
                Some(WPARAM(GetStockObject(DEFAULT_GUI_FONT).0 as usize)),
                Some(LPARAM(1)),
            );
            Ok(child)
        }
    }

    fn text_of(parent: HWND, id: i32) -> String {
        let mut buffer = [0u16; 512];
        let length = unsafe { GetDlgItemTextW(parent, id, &mut buffer) };
        String::from_utf16_lossy(&buffer[..length as usize])
    }

    fn send(parent: HWND, id: i32, message: u32) -> isize {
        unsafe {
            GetDlgItem(Some(parent), id)
                .map(|c| SendMessageW(c, message, None, None).0)
                .unwrap_or(-1)
        }
    }

    unsafe extern "system" fn main_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_COMMAND => {
                let id = (wparam.0 & 0xffff) as i32;
                let code = (wparam.0 >> 16) as u32;
                match (id, code) {
                    (APPLY, BN_CLICKED) => {
                        let value = text_of(window, EDIT);
                        log(&format!("apply:{value}"));
                        let status = wide(&format!("applied: {value}"));
                        unsafe {
                            let _ = SetDlgItemTextW(window, STATUS, PCWSTR(status.as_ptr()));
                        }
                    }
                    (CHECK, BN_CLICKED) => {
                        log(&format!("check:{}", send(window, CHECK, BM_GETCHECK)));
                    }
                    (OPEN, BN_CLICKED) => {
                        log("dialog:open");
                        if let Err(e) = open_dialog(window) {
                            log(&format!("error:{e}"));
                        }
                    }
                    (DISABLED, BN_CLICKED) => log("disabled:clicked"),
                    (LIST, LBN_SELCHANGE) => {
                        log(&format!("list:{}", send(window, LIST, LB_GETCURSEL)));
                    }
                    (COMBO, CBN_SELCHANGE) => {
                        log(&format!("combo:{}", send(window, COMBO, CB_GETCURSEL)));
                    }
                    (SECRET, EN_CHANGE) => log("secret:changed"),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_TIMER => {
                unsafe {
                    let _ = DestroyWindow(window);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    unsafe extern "system" fn dialog_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let close = |result: &str| unsafe {
            log(result);
            if let Ok(owner) = GetWindow(window, GW_OWNER) {
                let _ = EnableWindow(owner, true);
            }
            let _ = DestroyWindow(window);
        };
        match message {
            WM_COMMAND => {
                match (wparam.0 & 0xffff) as i32 {
                    OK => close("dialog:ok"),
                    CANCEL => close("dialog:cancel"),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                close("dialog:closed");
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    fn open_dialog(owner: HWND) -> Result<()> {
        unsafe {
            let dialog = CreateWindowExW(
                WS_EX_DLGMODALFRAME,
                w!("CoMochiTestDialog"),
                w!("Confirm"),
                WS_POPUP | WS_CAPTION | WS_SYSMENU,
                scale(120),
                scale(160),
                scale(280),
                scale(140),
                Some(owner),
                None,
                None,
                None,
            )?;
            control(
                dialog,
                w!("STATIC"),
                "Proceed with it?",
                20,
                0,
                (16, 16, 220, 20),
            )?;
            control(dialog, w!("BUTTON"), "OK", OK, 0, (16, 52, 90, 28))?;
            control(dialog, w!("BUTTON"), "Cancel", CANCEL, 0, (120, 52, 90, 28))?;
            let _ = EnableWindow(owner, false);
            let _ = ShowWindow(dialog, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    pub fn run() -> Result<()> {
        let mut args = std::env::args().skip(1);
        let _ = LOG.set(args.next().unwrap_or_else(|| {
            let fallback = std::env::temp_dir().join("comochi-testapp.log");
            fallback.to_string_lossy().into_owned()
        }));
        let title = wide(&args.next().unwrap_or_else(|| "comochi-testapp".into()));
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            for (name, procedure) in [
                (
                    w!("CoMochiTest"),
                    main_proc as unsafe extern "system" fn(_, _, _, _) -> _,
                ),
                (w!("CoMochiTestDialog"), dialog_proc),
            ] {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: name,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut _),
                    ..Default::default()
                };
                RegisterClassW(&class);
            }
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("CoMochiTest"),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                scale(40),
                scale(40),
                scale(420),
                scale(470),
                None,
                None,
                Some(instance),
                None,
            )?;
            control(window, w!("STATIC"), "Name", 201, 0, (16, 14, 60, 20))?;
            control(
                window,
                w!("EDIT"),
                "",
                EDIT,
                (WS_BORDER | WS_TABSTOP).0 | ES_AUTOHSCROLL as u32,
                (90, 12, 200, 24),
            )?;
            control(window, w!("BUTTON"), "Apply", APPLY, 0, (300, 10, 90, 28))?;
            control(window, w!("STATIC"), "ready", STATUS, 0, (16, 46, 370, 20))?;
            control(
                window,
                w!("BUTTON"),
                "Enable thing",
                CHECK,
                BS_AUTOCHECKBOX as u32,
                (16, 72, 160, 24),
            )?;
            // A static created just before a control becomes its accessible name.
            control(window, w!("STATIC"), "Rows", 205, 0, (230, 76, 60, 20))?;
            let list = control(
                window,
                w!("LISTBOX"),
                "",
                LIST,
                (WS_BORDER | WS_VSCROLL).0 | LBS_NOTIFY as u32,
                (16, 104, 200, 140),
            )?;
            for i in 0..60 {
                let item = wide(&format!("row {i:02}"));
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(item.as_ptr() as isize)),
                );
            }
            control(window, w!("STATIC"), "Choice", 210, 0, (300, 76, 80, 20))?;
            let combo = control(
                window,
                w!("COMBOBOX"),
                "",
                COMBO,
                CBS_DROPDOWNLIST as u32,
                (240, 104, 150, 120),
            )?;
            for name in ["alpha", "beta", "gamma"] {
                let item = wide(name);
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    None,
                    Some(LPARAM(item.as_ptr() as isize)),
                );
            }
            control(
                window,
                w!("BUTTON"),
                "Open dialog",
                OPEN,
                0,
                (16, 260, 120, 28),
            )?;
            control(window, w!("STATIC"), "Secret", 207, 0, (16, 304, 60, 20))?;
            control(
                window,
                w!("EDIT"),
                "",
                SECRET,
                WS_BORDER.0 | ES_PASSWORD as u32,
                (90, 302, 200, 24),
            )?;
            control(
                window,
                w!("BUTTON"),
                "Disabled",
                DISABLED,
                WS_DISABLED.0,
                (16, 340, 100, 28),
            )?;
            SetTimer(Some(window), 1, LIFETIME_MS, None);
            // Shown without activation, so tests do not take the user's focus.
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            log("ready");

            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }
}
