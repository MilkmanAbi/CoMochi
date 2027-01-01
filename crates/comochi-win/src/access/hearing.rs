//! For someone who cannot hear the PC. Windows' own Live Captions is opened for
//! them, and a program flashing on the taskbar gets a still card in the corner
//! that stays until they go there or dismiss it. The card never takes focus and
//! never flashes. Nothing here reads a message: only which program asked, and
//! its window's title, which are kept in memory.

use crate::{overlay, process, win};
use comochi_core::access::alerts::{Alerts, Card, MOST_CARDS};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DrawTextW, GetDC, ReleaseDC, SelectObject, SetBkColor,
    SetTextColor, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK,
    FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("CoMochiAlerts");
const CAPTIONS: &str = "LiveCaptions.exe";
/// How often answered and closed windows are noticed.
const TICK_MS: u32 = 500;
const DISMISS: usize = 3000;
const DISMISS_ALL: u32 = WM_APP + 1;
const CHANGED: u32 = WM_APP + 2;
/// A static control that shows an ampersand as itself.
const PLAIN_TEXT: u32 = 0x80;

fn captions_program() -> PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(windows).join("System32").join(CAPTIONS)
}

fn running(name: &str) -> bool {
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more && !found {
            let end = entry.szExeFile.iter().position(|c| *c == 0);
            let file = String::from_utf16_lossy(&entry.szExeFile[..end.unwrap_or(0)]);
            found = file.eq_ignore_ascii_case(name);
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
        found
    }
}

/// Opens Windows 11's Live Captions and says what happened. One that is open is
/// left alone: its shortcut, Win+Ctrl+L, would close it, so the program is
/// started instead.
pub fn open_captions() -> Result<&'static str, String> {
    if running(CAPTIONS) {
        return Ok("Live Captions is already open.");
    }
    let program = captions_program();
    if !program.is_file() {
        return Err(
            "This PC has no Live Captions. It comes with Windows 11, version 22H2 \
             or newer: look in Windows Update."
                .into(),
        );
    }
    // Through the shell: Windows may refuse to start it any other way.
    let started = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(program.as_os_str()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if started.0 as isize > 32 {
        Ok("Opening Live Captions.")
    } else {
        Err("Live Captions did not open. Press Windows, Ctrl and L together.".into())
    }
}

/// The controls of one card.
#[derive(Clone, Copy)]
struct Slot {
    heading: HWND,
    detail: HWND,
    button: HWND,
}

struct State {
    alerts: Alerts,
    slots: [Slot; MOST_CARDS],
    /// How to answer or dismiss by keyboard.
    footer: HWND,
    big: HFONT,
    small: HFONT,
    scale: i32,
    text: f32,
    hint: String,
    /// What is on screen, so that nothing is redrawn for no reason.
    shown: (Vec<Card>, usize, String),
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// Apart from the rest: Windows asks for it while the card is being changed.
    static BRUSH: Cell<HBRUSH> = Cell::default();
    static CONTRAST: Cell<bool> = const { Cell::new(false) };
}

/// What changes while the card is watching.
struct Change {
    every: Duration,
    hint: String,
}

static CHANGE: std::sync::Mutex<Option<Change>> = std::sync::Mutex::new(None);

/// Watching for programs that flash, until dropped.
pub struct AlertWatch {
    window: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AlertWatch {
    /// `hint` says how to dismiss a card by keyboard.
    pub fn start(every: Duration, hint: String) -> Result<AlertWatch, String> {
        let (ready, started) = mpsc::channel();
        let thread = std::thread::spawn(move || run(every, hint, ready));
        let window = started
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "the alerts did not start".to_string())??;
        Ok(AlertWatch {
            window,
            thread: Some(thread),
        })
    }

    fn post(&self, message: u32) {
        let window = win::handle(self.window as _);
        let _ = unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) };
    }

    pub fn set(&self, every: Duration, hint: String) {
        if let Ok(mut change) = CHANGE.lock() {
            *change = Some(Change { every, hint });
        }
        self.post(CHANGED);
    }

    pub fn dismiss_all(&self) {
        self.post(DISMISS_ALL);
    }
}

impl Drop for AlertWatch {
    fn drop(&mut self) {
        self.post(WM_CLOSE);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The window a person would say they are going to: a dialog's owner.
fn root(window: HWND) -> HWND {
    let root = unsafe { GetAncestor(window, GA_ROOTOWNER) };
    if root.is_invalid() {
        window
    } else {
        root
    }
}

fn front() -> isize {
    root(unsafe { GetForegroundWindow() }).0 as isize
}

fn exists(window: isize) -> bool {
    unsafe { IsWindow(Some(win::handle(window as _))) }.as_bool()
}

fn flashed(state: &mut State, window: HWND) {
    let top = root(window);
    let (Some(info), Some(owner)) = (win::info(win::id_of(window)), win::info(win::id_of(top)))
    else {
        return;
    };
    let app = if owner.app == "unknown" {
        process::exe_name(owner.pid).unwrap_or(owner.app)
    } else {
        owner.app
    };
    let title = if info.title.is_empty() {
        owner.title
    } else {
        info.title
    };
    let id = top.0 as isize;
    if let Some(told) = state
        .alerts
        .flash(&app, id, &title, id == front(), Instant::now())
    {
        let _ = overlay::announce(&told);
    }
}

/// Sets a control's words only if they differ, so that nothing blinks.
fn set_text(control: HWND, text: &str) {
    let mut now = [0u16; 512];
    let length = unsafe { GetWindowTextW(control, &mut now) }.max(0) as usize;
    if String::from_utf16_lossy(&now[..length]) != text {
        let _ = unsafe { SetWindowTextW(control, &HSTRING::from(text)) };
    }
}

fn height(window: HWND, text: &str, font: HFONT, width: i32) -> i32 {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut area = RECT {
        right: width,
        ..Default::default()
    };
    unsafe {
        let dc = GetDC(Some(window));
        let old = SelectObject(dc, HGDIOBJ(font.0));
        DrawTextW(
            dc,
            &mut wide,
            &mut area,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(Some(window), dc);
    }
    area.bottom
}

fn place(control: HWND, x: i32, y: i32, w: i32, h: i32) {
    let _ = unsafe {
        SetWindowPos(
            control,
            None,
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

/// Makes the window show the cards there are now, in the top right corner.
/// `again` brings it above other windows, without hiding or redrawing it.
fn show(window: HWND, state: &mut State, again: bool) {
    let cards = state.alerts.cards(Instant::now());
    let now = (cards, state.alerts.more(), state.hint.clone());
    if now.0.is_empty() {
        if !state.shown.0.is_empty() {
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
            state.shown = now;
        }
        return;
    }
    if now == state.shown && !again {
        return;
    }
    let s = |v: i32| v * state.scale / 96;
    let pad = s(16);
    let width = s((420.0 * state.text.min(1.6)) as i32);
    let inner = width - pad * 2;
    let button = s((34.0 * state.text) as i32);
    let mut y = pad;
    for (i, slot) in state.slots.iter().enumerate() {
        let Some(card) = now.0.get(i) else {
            for control in [slot.heading, slot.detail, slot.button] {
                let _ = unsafe { ShowWindow(control, SW_HIDE) };
            }
            continue;
        };
        let mut detail = card.title.clone();
        if !card.note.is_empty() {
            if !detail.is_empty() {
                detail.push('\n');
            }
            detail.push_str(&card.note);
        }
        set_text(slot.heading, &card.heading);
        set_text(slot.detail, &detail);
        let name = card
            .heading
            .strip_suffix(" wants your attention")
            .unwrap_or(&card.heading);
        set_text(slot.button, &format!("Dismiss {name}"));
        let h = height(window, &card.heading, state.big, inner);
        place(slot.heading, pad, y, inner, h);
        y += h + s(4);
        let h = height(window, &detail, state.small, inner);
        place(slot.detail, pad, y, inner, h);
        y += h + s(8);
        place(slot.button, pad, y, inner, button);
        y += button + pad;
    }
    let mut footer = state.hint.clone();
    if now.1 > 0 {
        let more = match now.1 {
            1 => "1 more program is waiting.".to_string(),
            n => format!("{n} more programs are waiting."),
        };
        footer = format!("{more}\n{footer}");
    }
    set_text(state.footer, &footer);
    let h = height(window, &footer, state.small, inner);
    place(state.footer, pad, y, inner, h);
    y += h + pad;
    let names: Vec<&str> = now.0.iter().map(|c| c.heading.as_str()).collect();
    set_text(window, &names.join(". "));
    let mut work = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        // The border takes a pixel on each side.
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            work.right - width - 2 - pad,
            work.top + pad,
            width + 2,
            y + 2,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    state.shown = now;
}

fn with_state(change: impl FnOnce(&mut State)) {
    STATE.with(|state| {
        // Windows may call back in while the card is being changed.
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(state) = state.as_mut() {
                change(state);
            }
        }
    });
}

fn tick(window: HWND) {
    with_state(|state| {
        let now = Instant::now();
        state.alerts.answered(front());
        state.alerts.tidy(exists, now);
        let due = state.alerts.due(now);
        for told in &due {
            let _ = overlay::announce(told);
        }
        show(window, state, !due.is_empty());
    });
}

fn shell_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => tick(window),
        WM_COMMAND => {
            let at = (w.0 & 0xFFFF).wrapping_sub(DISMISS);
            with_state(|state| {
                if let Some(card) = state.shown.0.get(at) {
                    let app = card.app.clone();
                    state.alerts.dismiss(&app);
                    show(window, state, false);
                }
            });
        }
        DISMISS_ALL => with_state(|state| {
            state.alerts.dismiss_all();
            show(window, state, false);
        }),
        CHANGED => with_state(|state| {
            if let Some(change) = CHANGE.lock().ok().and_then(|mut c| c.take()) {
                state.alerts.set_every(change.every);
                state.hint = change.hint;
                show(window, state, false);
            }
        }),
        // Pressing a button never takes focus from the person's app.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // White on black; a high contrast theme keeps its own colours.
        WM_CTLCOLORSTATIC if !CONTRAST.get() => {
            let dc = HDC(w.0 as _);
            unsafe {
                SetTextColor(dc, COLORREF(0x00FF_FFFF));
                SetBkColor(dc, COLORREF(0));
            }
            return LRESULT(BRUSH.get().0 as isize);
        }
        WM_ERASEBKGND if !CONTRAST.get() => {
            let mut area = RECT::default();
            unsafe {
                let _ = GetClientRect(window, &mut area);
                windows::Win32::Graphics::Gdi::FillRect(HDC(w.0 as _), &area, BRUSH.get());
            }
            return LRESULT(1);
        }
        WM_DESTROY => unsafe {
            let _ = DeregisterShellHookWindow(window);
            PostQuitMessage(0);
        },
        _ if message == shell_message() => {
            if w.0 as u32 == HSHELL_REDRAW | HSHELL_HIGHBIT {
                let flashing = HWND(l.0 as _);
                with_state(|state| {
                    flashed(state, flashing);
                    show(window, state, false);
                });
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    LRESULT(0)
}

pub fn high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::from_mut(&mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

fn font(size: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}

fn create(every: Duration, hint: String) -> Result<HWND, String> {
    let fail = |e: windows::core::Error| e.message();
    unsafe {
        let instance = GetModuleHandleW(None).map_err(fail)?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(fail)?,
            hbrBackground: windows::Win32::Graphics::Gdi::GetSysColorBrush(
                windows::Win32::Graphics::Gdi::COLOR_BTNFACE,
            ),
            ..Default::default()
        });
        CONTRAST.set(high_contrast());
        BRUSH.set(CreateSolidBrush(COLORREF(0)));
        // A real top-level window, hidden until needed: Windows tells only such
        // a window about flashing.
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("CoMochi alerts"),
            WS_POPUP | WS_BORDER,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(fail)?;
        let scale = GetDpiForSystem().max(96) as i32;
        let text = overlay::text_scale();
        let px = |v: f32| (v * text) as i32 * scale / 96;
        let big = font(px(20.0), FW_SEMIBOLD.0 as i32);
        let small = font(px(15.0), FW_NORMAL.0 as i32);
        let control = |class: PCWSTR, style: u32, id: usize, font: HFONT| {
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!(""),
                WS_CHILD | WINDOW_STYLE(style),
                0,
                0,
                1,
                1,
                Some(window),
                Some(HMENU(id as *mut _)),
                None,
                None,
            )
            .map_err(fail)?;
            SendMessageW(
                child,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            Ok::<HWND, String>(child)
        };
        let slot = |i: usize| {
            Ok::<Slot, String>(Slot {
                heading: control(w!("STATIC"), PLAIN_TEXT, 0, big)?,
                detail: control(w!("STATIC"), PLAIN_TEXT, 0, small)?,
                button: control(w!("BUTTON"), WS_TABSTOP.0, DISMISS + i, small)?,
            })
        };
        let state = State {
            alerts: Alerts::new(every),
            slots: [slot(0)?, slot(1)?, slot(2)?],
            footer: control(w!("STATIC"), PLAIN_TEXT, 0, small)?,
            big,
            small,
            scale,
            text,
            hint,
            shown: Default::default(),
        };
        STATE.set(Some(state));
        if !RegisterShellHookWindow(window).as_bool()
            || SetTimer(Some(window), 1, TICK_MS, None) == 0
        {
            let _ = DestroyWindow(window);
            return Err("Windows would not say when programs ask for attention.".into());
        }
        Ok(window)
    }
}

fn run(every: Duration, hint: String, ready: mpsc::Sender<Result<isize, String>>) {
    let window = create(every, hint);
    let _ = ready.send(window.as_ref().map(|w| w.0 as isize).map_err(Clone::clone));
    if window.is_err() {
        return;
    }
    unsafe {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
    STATE.set(None);
}
