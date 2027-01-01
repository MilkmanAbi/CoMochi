//! The notification-area icon: see what CoMochi is doing and change it.
//!
//! Calls to the daemon run on their own threads, because some of them wait for a
//! dialog the person has to answer.

mod icon;
pub mod menu;
mod updates;

use crate::app::{self, Tab};
use crate::buddy;
use comochi_ipc::{connect_or_start, Client};
use comochi_proto::{method, viewer, Response, Status};
use icon::Look;
use menu::Choice;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const SESSION: &str = "tray";
const CLICKED: u32 = WM_APP + 10;
const REFRESH: u32 = WM_APP + 11;
/// Open the app, at the part with this number. Answered with `OPENED`.
const OPEN: u32 = WM_APP + 12;
const OPENED: isize = 1;
const TIMER: usize = 1;
/// Whether a daily update check is due, hourly.
const UPDATE_TIMER: usize = 2;
const ICON: u32 = 1;
/// The shortcut that calls the mochi.
const CALL: i32 = 1;
/// The one to talk to it.
const TALK: i32 = 2;

struct State {
    home: PathBuf,
    status: Option<Status>,
    look: Look,
    /// Sent again by the shell after it restarts.
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Something to tell the person (such as a failure), left by a thread for the
/// window.
static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

fn with<T>(body: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(body))
}

/// A daemon that is already running; the icon alone never starts one.
fn running(home: &Path) -> Option<Client> {
    let name = comochi_ipc::pipe_name(home).ok()?;
    Client::connect(&name, SESSION, Duration::ZERO).ok()
}

fn query(home: &Path) -> Option<Status> {
    let reply = running(home)?
        .call(method::STATUS, json!({"json": true}))
        .ok()?;
    serde_json::from_str(&reply.joined_text()).ok()
}

fn perform(window: HWND, home: PathBuf, name: &'static str, params: Value) {
    // Window handles may be used from any thread.
    let window = window.0 as isize;
    std::thread::spawn(move || {
        let result = comochi_ipc::sibling("mochid")
            .and_then(|daemon| connect_or_start(&home, &daemon, SESSION))
            .map_err(|e| e.to_string())
            .and_then(|mut client| client.call(name, params).map_err(|e| e.to_string()));
        let problem = match result {
            Ok(Response { ok: true, .. }) => None,
            Ok(response) => Some(response.joined_text()),
            Err(e) => Some(e),
        };
        if let Ok(mut slot) = PROBLEM.lock() {
            *slot = problem;
        }
        // Give a stopping daemon a moment before asking how things are.
        std::thread::sleep(Duration::from_millis(200));
        unsafe {
            let _ = PostMessageW(Some(HWND(window as *mut _)), REFRESH, WPARAM(0), LPARAM(0));
        }
    });
}

/// Shows `note` as a notification from the icon, from any thread.
fn tell(window: HWND, note: String) {
    if let Ok(mut slot) = PROBLEM.lock() {
        *slot = Some(note);
    }
    unsafe {
        let _ = PostMessageW(Some(window), REFRESH, WPARAM(0), LPARAM(0));
    }
}

fn text_into(target: &mut [u16], text: &str) {
    let last = target.len() - 1;
    for (slot, unit) in target[..last]
        .iter_mut()
        .zip(text.encode_utf16().chain(std::iter::repeat(0)))
    {
        *slot = unit;
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON,
        ..Default::default()
    }
}

fn look_of(status: Option<&Status>) -> (Look, String) {
    match status {
        None => (Look::Plain, "CoMochi (not running)".into()),
        Some(s) if s.stopped => (Look::Stopped, "CoMochi: stopped, waiting for you".into()),
        Some(s) => {
            let mut text = format!("CoMochi: {}", s.mode.name());
            if s.awake {
                text.push_str(", keeping awake");
            }
            let look = if s.awake || s.separate_open {
                Look::Busy
            } else {
                Look::Plain
            };
            (look, text)
        }
    }
}

/// Adds or updates the icon.
fn paint(window: HWND, add: bool, note: Option<&str>) {
    let Some((look, tip, changed)) = with(|s| {
        let (look, tip) = look_of(s.status.as_ref());
        let changed = look != s.look;
        s.look = look;
        (look, tip, changed)
    }) else {
        return;
    };
    let mut data = data(window);
    data.uFlags = NIF_TIP | NIF_MESSAGE;
    data.uCallbackMessage = CLICKED;
    text_into(&mut data.szTip, &tip);
    let icon = (add || changed).then(|| icon::create(look)).flatten();
    if let Some(icon) = icon {
        data.uFlags |= NIF_ICON;
        data.hIcon = icon;
    }
    if let Some(note) = note {
        data.uFlags |= NIF_INFO;
        text_into(&mut data.szInfoTitle, "CoMochi");
        text_into(&mut data.szInfo, note);
    }
    unsafe {
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &data);
        // The shell keeps its own copy.
        if let Some(icon) = icon {
            let _ = DestroyIcon(icon);
        }
    }
}

fn refresh(window: HWND) {
    let Some(home) = with(|s| s.home.clone()) else {
        return;
    };
    let status = query(&home);
    with(|s| s.status = status);
    let problem = PROBLEM.lock().ok().and_then(|mut p| p.take());
    paint(window, false, problem.as_deref());
}

fn choose(window: HWND) {
    refresh(window);
    let Some((home, status)) = with(|s| (s.home.clone(), s.status.clone())) else {
        return;
    };
    let newer = updates::available(&home);
    let file = home.join(comochi_core::access::FILE);
    let settings = comochi_core::access::Settings::load(&file).unwrap_or_default();
    let Some(choice) = menu::show(window, status.as_ref(), newer.as_deref(), &settings) else {
        return;
    };
    match choice {
        Choice::App(tab) => open_app(home, tab),
        Choice::Buddy(true) => buddy::show(home),
        Choice::Buddy(false) => buddy::hide(),
        Choice::BuddySize(width) => buddy::resize(width),
        Choice::Exit => unsafe {
            let _ = DestroyWindow(window);
        },
        Choice::OpenFolder => unsafe {
            let _ = std::fs::create_dir_all(&home);
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(home.as_os_str()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        },
        Choice::Update => {
            paint(
                window,
                false,
                Some("Updating CoMochi. It restarts when done."),
            );
            updates::install(window, tell);
        }
        Choice::CheckUpdates => updates::check(window, &home, true, tell),
        Choice::Continue => {
            if let Some(status) = status {
                let params = json!({ "set": status.mode });
                perform(window, home, method::MODE, params);
            }
        }
        other => {
            if let Some((name, params)) = other.call() {
                perform(window, home, name, params);
            }
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        CLICKED => {
            let event = l.0 as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                choose(window);
            }
        }
        WM_TIMER if w.0 == UPDATE_TIMER => {
            if let Some(home) = with(|s| s.home.clone()) {
                updates::check(window, &home, false, tell);
            }
        }
        REFRESH | WM_TIMER => refresh(window),
        OPEN => {
            if let Some(home) = with(|s| s.home.clone()) {
                open_app(home, w.0.into());
            }
            return LRESULT(OPENED);
        }
        WM_HOTKEY => {
            if let Some(home) = with(|s| s.home.clone()) {
                if w.0 == TALK as usize {
                    buddy::talk_to(home);
                } else {
                    buddy::call(home, true);
                }
            }
        }
        viewer::QUIT => unsafe {
            let _ = DestroyWindow(window);
        },
        WM_DESTROY => unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(window));
            PostQuitMessage(0);
        },
        other if with(|s| s.taskbar_created) == Some(other) => paint(window, true, None),
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    LRESULT(0)
}

/// Closes the icon and everything with it, from any thread.
pub fn quit(home: &Path) {
    let Ok(pipe) = comochi_ipc::pipe_name(home) else {
        return;
    };
    let class = HSTRING::from(viewer::window_class(&pipe).replace("Viewer", "Tray"));
    // SAFETY: a message with no pointers, to a window that may even have gone.
    unsafe {
        if let Ok(tray) = FindWindowW(&class, None) {
            let _ = PostMessageW(Some(tray), viewer::QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

/// The app; the first time, the mochi instead, which asks what would help.
fn open_app(home: PathBuf, tab: Tab) {
    if app::setup_done(&home) {
        app::open(home, tab);
    } else {
        buddy::welcome(home);
    }
}

/// Has the icon that is already there open the app.
fn ask_to_open(tray: HWND, tab: Tab) -> Result<(), String> {
    let mut answer = 0;
    // SAFETY: a message with no pointers, to a window that may even have gone.
    unsafe {
        // It may come to the front, as this program could.
        let mut pid = 0;
        GetWindowThreadProcessId(tray, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        SendMessageTimeoutW(
            tray,
            OPEN,
            WPARAM(tab as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            5000,
            Some(&mut answer),
        );
        if answer == OPENED as usize {
            return Ok(());
        }
        // One from before the app does not know the message.
        MessageBoxW(
            None,
            w!("An older CoMochi is running. Close its icon by the clock, then open CoMochi again."),
            w!("CoMochi"),
            MB_ICONINFORMATION,
        );
    }
    Err("an older icon is running".into())
}

/// Shows the icon until the person closes it, and the app if `tab` says where to
/// begin. Only one per data folder.
pub fn run(home: PathBuf, tab: Option<Tab>) -> Result<(), String> {
    comochi_win::init_ui();
    let pipe = comochi_ipc::pipe_name(&home).map_err(|e| e.to_string())?;
    let class = HSTRING::from(viewer::window_class(&pipe).replace("Viewer", "Tray"));
    if let Ok(tray) = unsafe { FindWindowW(&class, None) } {
        return tab.map_or(Ok(()), |tab| ask_to_open(tray, tab));
    }
    // Opening the app means wanting it on: start the daemon.
    let daemon = comochi_ipc::sibling("mochid").map_err(|e| e.to_string())?;
    if let Err(e) = connect_or_start(&home, &daemon, SESSION) {
        eprintln!("tray: {e}");
    }
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&definition);
        // A hidden ordinary window: message-only ones miss shell broadcasts.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &class,
            w!("CoMochi"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message())?;
        STATE.set(Some(State {
            home,
            status: None,
            look: Look::Plain,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        }));
        // The M of mochi.
        let held = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        for (id, key, name) in [(CALL, b'M', buddy::KEYS), (TALK, b'T', buddy::TALK_KEYS)] {
            if RegisterHotKey(Some(window), id, held, u32::from(key)).is_err() {
                eprintln!("tray: another program uses {name}");
            }
        }
        if let Some(home) = with(|s| s.home.clone()) {
            if !app::setup_done(&home) {
                buddy::welcome(home);
            } else {
                if buddy::wanted(&home) {
                    buddy::show(home.clone());
                }
                if let Some(tab) = tab {
                    open_app(home, tab);
                }
            }
        }
        let status = with(|s| query(&s.home)).flatten();
        with(|s| s.status = status);
        paint(window, true, None);
        SetTimer(Some(window), TIMER, 3000, None);
        if let Some(home) = with(|s| s.home.clone()) {
            if let Some(note) = updates::started(&home) {
                tell(window, note);
            }
            updates::check(window, &home, false, tell);
        }
        SetTimer(Some(window), UPDATE_TIMER, 60 * 60 * 1000, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
