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
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
    use std::sync::OnceLock;
    use std::time::Instant;
    /// Sent after the pointer has rested on a window that asked for it.
    const WM_MOUSEHOVER: u32 = 0x02A1;
    use windows::core::{w, Result, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{GetStockObject, COLOR_BTNFACE, DEFAULT_GUI_FONT, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{
        GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TME_HOVER, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::Input::Pointer::GetPointerType;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Timers: 1 ends the app, 2 draws one more mark of a slow repaint.
    const SLOW_TIMER: usize = 2;
    /// A slow app: the status line grows by a mark every 60 ms, this many times.
    const SLOW_MARKS: u32 = 30;
    static SLOW_DRAWN: AtomicU32 = AtomicU32::new(0);
    const EDIT: i32 = 101;
    const APPLY: i32 = 102;
    const STATUS: i32 = 103;
    const CHECK: i32 = 104;
    const LIST: i32 = 105;
    const OPEN: i32 = 106;
    const SECRET: i32 = 108;
    const DISABLED: i32 = 109;
    const COMBO: i32 = 110;
    const PAD: i32 = 111;
    const OK: i32 = 1;
    const CANCEL: i32 = 2;
    /// Closes itself eventually, so a failed test leaves nothing behind.
    const LIFETIME_MS: u32 = 180_000;

    static LOG: OnceLock<String> = OnceLock::new();
    /// The pad's original button procedure.
    static BUTTON_PROC: AtomicIsize = AtomicIsize::new(0);

    /// What the pad has seen of one pointer: start, last place, when it began.
    struct Contact {
        start: (i32, i32),
        last: (i32, i32),
        since: Instant,
        moves: u32,
        pen: bool,
    }

    thread_local! {
        static CONTACTS: RefCell<BTreeMap<u32, Contact>> = const { RefCell::new(BTreeMap::new()) };
        static DOWN_AT: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
        /// The finished gesture: fingers, first finger's movement, gap and turn.
        static TOUCHES: RefCell<Vec<Contact>> = const { RefCell::new(Vec::new()) };
    }

    fn screen_point(lparam: LPARAM) -> (i32, i32) {
        (
            (lparam.0 & 0xffff) as i16 as i32,
            ((lparam.0 >> 16) & 0xffff) as i16 as i32,
        )
    }

    fn gap(a: (i32, i32), b: (i32, i32)) -> f64 {
        (((a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)) as f64).sqrt()
    }

    fn angle(a: (i32, i32), b: (i32, i32)) -> f64 {
        ((b.1 - a.1) as f64).atan2((b.0 - a.0) as f64).to_degrees()
    }

    /// A button that reports what pointers, fingers and the wheel do on it.
    unsafe extern "system" fn pad_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let id = (wparam.0 & 0xffff) as u32;
        match message {
            WM_POINTERDOWN => {
                CONTACTS.with_borrow_mut(|c| {
                    let at = screen_point(lparam);
                    let mut kind = POINTER_INPUT_TYPE(0);
                    let _ = unsafe { GetPointerType(id, &mut kind) };
                    c.insert(
                        id,
                        Contact {
                            start: at,
                            last: at,
                            since: Instant::now(),
                            moves: 0,
                            pen: kind == PT_PEN,
                        },
                    );
                });
                return LRESULT(0);
            }
            WM_POINTERUPDATE => {
                CONTACTS.with_borrow_mut(|c| {
                    if let Some(contact) = c.get_mut(&id) {
                        contact.last = screen_point(lparam);
                        contact.moves += 1;
                    }
                });
                return LRESULT(0);
            }
            WM_POINTERUP => {
                let finished = CONTACTS.with_borrow_mut(|c| c.remove(&id));
                if let Some(stroke) = finished.as_ref().filter(|c| c.pen) {
                    log(&format!(
                        "pad:pen moved={},{} moves={}",
                        stroke.last.0 - stroke.start.0,
                        stroke.last.1 - stroke.start.1,
                        stroke.moves
                    ));
                    return LRESULT(0);
                }
                let empty = CONTACTS.with_borrow(|c| c.is_empty());
                if let Some(contact) = finished {
                    TOUCHES.with_borrow_mut(|t| t.push(contact));
                }
                if empty {
                    let touches = TOUCHES.with_borrow_mut(std::mem::take);
                    if let Some(first) = touches.first() {
                        let held = first.since.elapsed().as_millis();
                        let moved = (first.last.0 - first.start.0, first.last.1 - first.start.1);
                        let mut entry = format!(
                            "pad:touch fingers={} moved={},{} held={held}",
                            touches.len(),
                            moved.0,
                            moved.1
                        );
                        if let [a, b, ..] = touches.as_slice() {
                            let turn = angle(a.last, b.last) - angle(a.start, b.start);
                            let turn = (turn + 540.0).rem_euclid(360.0) - 180.0;
                            entry.push_str(&format!(
                                " gap={:.0}->{:.0} turn={turn:.0}",
                                gap(a.start, b.start),
                                gap(a.last, b.last)
                            ));
                        }
                        log(&entry);
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => DOWN_AT.set(screen_point(lparam)),
            WM_LBUTTONUP => {
                let (x, y) = screen_point(lparam);
                let (sx, sy) = DOWN_AT.get();
                // Client coordinates; only the difference matters.
                log(&format!("pad:drag {},{}", x - sx, y - sy));
            }
            WM_RBUTTONUP => log("pad:right"),
            WM_MOUSEWHEEL => {
                log(&format!("pad:wheel {}", (wparam.0 >> 16) as u16 as i16));
                return LRESULT(0);
            }
            WM_MOUSEMOVE => unsafe {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_HOVER,
                    hwndTrack: window,
                    dwHoverTime: 400,
                };
                let _ = TrackMouseEvent(&mut track);
            },
            WM_MOUSEHOVER => log("pad:hover"),
            _ => {}
        }
        let original = BUTTON_PROC.load(Ordering::SeqCst);
        unsafe {
            let original: WNDPROC = std::mem::transmute(original);
            CallWindowProcW(original, window, message, wparam, lparam)
        }
    }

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
            WM_TIMER if wparam.0 == SLOW_TIMER => {
                let drawn = SLOW_DRAWN.fetch_add(1, Ordering::SeqCst) + 1;
                let status = wide(&"#".repeat(drawn as usize));
                unsafe {
                    let _ = SetDlgItemTextW(window, STATUS, PCWSTR(status.as_ptr()));
                    if drawn >= SLOW_MARKS {
                        let _ = KillTimer(Some(window), SLOW_TIMER);
                        log("slowpaint:done");
                    }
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
        // `slowpaint`: keeps redrawing for about two seconds, as a slow app
        // still working through input would.
        let mode = args.next();
        let slow = mode.as_deref() == Some("slowpaint");
        // `busy`: keeps a processor core busy all the time, as a playing video
        // does, while the window itself stays still.
        if mode.as_deref() == Some("busy") {
            std::thread::spawn(|| {
                let mut x = 0u64;
                loop {
                    x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                }
            });
        }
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
            control(
                window,
                w!("BUTTON"),
                "Apply",
                APPLY,
                WS_TABSTOP.0,
                (300, 10, 90, 28),
            )?;
            control(window, w!("STATIC"), "ready", STATUS, 0, (16, 46, 370, 20))?;
            control(
                window,
                w!("BUTTON"),
                "Enable thing",
                CHECK,
                BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
                (16, 72, 160, 24),
            )?;
            // A static created just before a control becomes its accessible name.
            control(window, w!("STATIC"), "Rows", 205, 0, (230, 76, 60, 20))?;
            let list = control(
                window,
                w!("LISTBOX"),
                "",
                LIST,
                (WS_BORDER | WS_VSCROLL | WS_TABSTOP).0 | LBS_NOTIFY as u32,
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
                CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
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
                WS_TABSTOP.0,
                (16, 260, 120, 28),
            )?;
            control(window, w!("STATIC"), "Secret", 207, 0, (16, 304, 60, 20))?;
            control(
                window,
                w!("EDIT"),
                "",
                SECRET,
                (WS_BORDER | WS_TABSTOP).0 | ES_PASSWORD as u32,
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
            let pad = control(window, w!("BUTTON"), "Pad", PAD, 0, (140, 336, 250, 86))?;
            let original = SetWindowLongPtrW(pad, GWLP_WNDPROC, pad_proc as *const () as isize);
            BUTTON_PROC.store(original, Ordering::SeqCst);
            SetTimer(Some(window), 1, LIFETIME_MS, None);
            if slow {
                SetTimer(Some(window), SLOW_TIMER, 60, None);
            }
            // Shown without activation, so tests do not take the user's focus.
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            log("ready");

            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                // Tab, Shift+Tab, Enter and Esc between controls, as dialogs do.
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
