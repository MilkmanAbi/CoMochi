//! The window onto the separate desktop. The person may watch through it, and
//! click in if they choose; otherwise it stays out of their way:
//!
//! - it takes focus only when clicked;
//! - closing or minimizing it only hides it, because a minimized viewer stops
//!   input reaching the separate desktop;
//! - ending the separate desktop is its own menu item (right-click the title bar).

mod rdp;

use comochi_ipc::Client;
use comochi_proto::{method, viewer};
use rdp::Rdp;
use serde_json::json;
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;
const TIMER: usize = 1;
const END_DESKTOP: usize = 0x1000;
/// How long a sign-in may take before the viewer gives up.
const SIGN_IN: Duration = Duration::from_secs(600);
/// A connection that stays down this long without ever succeeding was refused.
const REFUSED: Duration = Duration::from_secs(60);
const NO_ACTIVATE: isize = WS_EX_NOACTIVATE.0 as isize;
const REMEMBERED: usize = 8;

struct State {
    rdp: Option<std::rc::Rc<Rdp>>,
    home: PathBuf,
    started: Instant,
    /// The connection state last seen, and since when.
    link: (i32, Instant),
    was_connected: bool,
    /// The person clicked in, so focus belongs here.
    clicked: bool,
    /// Windows of other programs that were in front, the latest last.
    elsewhere: Vec<HWND>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<T>(body: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(body))
}

/// The control, borrowed only long enough to clone it: calls into it can send
/// messages back to this window.
fn control() -> Option<std::rc::Rc<Rdp>> {
    with(|s| s.rdp.clone()).flatten()
}

fn client_area(window: HWND) -> RECT {
    let mut area = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut area);
    }
    area
}

fn set_no_activate(window: HWND, on: bool) {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let wanted = if on {
            style | NO_ACTIVATE
        } else {
            style & !NO_ACTIVATE
        };
        SetWindowLongPtrW(window, GWL_EXSTYLE, wanted);
    }
}

fn show(window: HWND) {
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        let _ = SetWindowPos(
            window,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

fn hide(window: HWND) {
    unsafe {
        let _ = ShowWindow(window, SW_HIDE);
    }
}

/// Asks the daemon to end the separate desktop. On another thread: the daemon
/// answers by messaging this window.
fn end_desktop(home: PathBuf) {
    std::thread::spawn(move || {
        let call = || -> Result<(), String> {
            let name = comochi_ipc::pipe_name(&home).map_err(|e| e.to_string())?;
            let mut client = Client::connect(&name, "viewer", Duration::from_secs(5))
                .map_err(|e| e.to_string())?;
            let reply = client
                .call(method::DESKTOP, json!({"command": "close"}))
                .map_err(|e| e.to_string())?;
            if reply.ok {
                Ok(())
            } else {
                Err(reply.joined_text())
            }
        };
        if let Err(e) = call() {
            eprintln!("viewer: could not end the separate desktop: {e}");
        }
    });
}

/// How long an orderly exit may take before the process is simply ended.
const EXIT_WAIT: Duration = Duration::from_secs(2);

fn quit(window: HWND) {
    // While a sign-in box is up, the control runs a loop of its own that can
    // swallow the quit message and keep the process, and that box, alive.
    std::thread::spawn(|| {
        std::thread::sleep(EXIT_WAIT);
        std::process::exit(0);
    });
    if let Some(rdp) = control() {
        rdp.disconnect();
    }
    unsafe {
        let _ = DestroyWindow(window);
    }
}

/// The person pressed the button over this window since the last look. The
/// control covers the window and does not always pass its clicks on.
fn clicked_in(window: HWND) -> bool {
    unsafe {
        let pressed = GetAsyncKeyState(i32::from(VK_LBUTTON.0)) != 0;
        let mut at = POINT::default();
        pressed
            && GetForegroundWindow() != window
            && GetCursorPos(&mut at).is_ok()
            && GetAncestor(WindowFromPoint(at), GA_ROOT) == window
    }
}

/// The person clicked in, so the keyboard belongs to the separate desktop.
fn take_focus(window: HWND) {
    with(|s| s.clicked = true);
    set_no_activate(window, false);
    unsafe {
        let _ = SetForegroundWindow(window);
    }
    if let Some(rdp) = control() {
        rdp.focus();
    }
}

/// Every quarter second: follow the connection and give back stray focus.
fn tick(window: HWND) {
    let Some(rdp) = control() else { return };
    let connected = rdp.connected();
    let finished = with(|s| {
        if connected != s.link.0 {
            eprintln!("viewer: connection state {connected} (0 off, 1 on, 2 connecting)");
            s.link = (connected, Instant::now());
        }
        if connected == 1 {
            s.was_connected = true;
        }
        let ended = connected == 0 && s.was_connected;
        let never = connected != 1 && !s.was_connected && s.started.elapsed() > SIGN_IN;
        let refused = connected == 0 && !s.was_connected && s.link.1.elapsed() > REFUSED;
        ended || never || refused
    })
    .unwrap_or(false);
    if finished {
        eprintln!(
            "viewer: the connection ended (reason {})",
            rdp.disconnect_reason()
        );
        quit(window);
        return;
    }
    if clicked_in(window) {
        take_focus(window);
    }
    let front = unsafe { GetForegroundWindow() };
    let restore = with(|s| {
        if front == window {
            // Dialogs of this process are separate windows and keep focus. The
            // latest other window may be gone, such as a finished sign-in box.
            let usable = |w: &&HWND| unsafe {
                IsWindow(Some(**w)).as_bool() && IsWindowVisible(**w).as_bool()
            };
            return (!s.clicked)
                .then(|| s.elsewhere.iter().rev().find(usable).copied())
                .flatten();
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };
        if pid != std::process::id() && !front.is_invalid() {
            s.elsewhere.retain(|&w| w != front);
            s.elsewhere.push(front);
            if s.elsewhere.len() > REMEMBERED {
                s.elsewhere.remove(0);
            }
        }
        None
    })
    .flatten();
    if let Some(other) = restore {
        unsafe {
            let _ = SetForegroundWindow(other);
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => tick(window),
        viewer::SHOW => show(window),
        viewer::HIDE => hide(window),
        viewer::QUIT => quit(window),
        WM_CLOSE => hide(window),
        WM_SYSCOMMAND if (w.0 & 0xFFF0) == SC_MINIMIZE as usize => hide(window),
        WM_SYSCOMMAND if w.0 == END_DESKTOP => {
            if let Some(home) = with(|s| s.home.clone()) {
                end_desktop(home);
            }
        }
        // Minimized some other way, such as "show desktop": restore, then hide.
        WM_SIZE if w.0 == SIZE_MINIMIZED as usize => unsafe {
            let _ = PostMessageW(Some(window), viewer::SHOW, WPARAM(0), LPARAM(0));
            let _ = PostMessageW(Some(window), viewer::HIDE, WPARAM(0), LPARAM(0));
        },
        WM_SIZE => {
            if let Some(rdp) = control() {
                rdp.resize(client_area(window));
            }
        }
        WM_MOUSEACTIVATE => {
            take_focus(window);
            return LRESULT(MA_ACTIVATE as isize);
        }
        WM_ACTIVATE if (w.0 & 0xFFFF) == WA_INACTIVE as usize => {
            with(|s| s.clicked = false);
            set_no_activate(window, true);
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    LRESULT(0)
}

fn create_window(class: &[u16]) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.message())?,
            // The program's own icon (resource 1, see crates/build-icon.rs).
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&definition);
        let dpi = GetDpiForSystem().max(96) as i32;
        // The desktop is shown at its own size where the screen allows.
        let screen = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let width = WIDTH.min(screen.0 * 9 / 10);
        let height = HEIGHT * width / WIDTH;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let style = WS_OVERLAPPEDWINDOW;
        let _ = AdjustWindowRectEx(&mut frame, style, false, WS_EX_NOACTIVATE);
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            w!("CoMochi separate desktop - watch only, please"),
            style,
            24 * dpi / 96,
            24 * dpi / 96,
            frame.right - frame.left,
            frame.bottom - frame.top,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message())
    }
}

/// Runs the viewer until the connection ends. `check` creates and configures
/// everything, reports, and leaves without connecting or showing a window.
pub fn run(home: PathBuf, check: bool) -> Result<(), String> {
    comochi_win::init_ui();
    unsafe { OleInitialize(None) }.map_err(|e| e.message())?;
    let pipe = comochi_ipc::pipe_name(&home).map_err(|e| e.to_string())?;
    let class: Vec<u16> = viewer::window_class(&pipe)
        .encode_utf16()
        .chain([0])
        .collect();
    if unsafe { FindWindowW(PCWSTR(class.as_ptr()), None) }.is_ok() && !check {
        return Err("the viewer is already open".into());
    }
    let window = create_window(&class)?;
    unsafe {
        let menu = GetSystemMenu(window, false);
        if !menu.is_invalid() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, END_DESKTOP, w!("End separate desktop"));
        }
    }
    STATE.set(Some(State {
        rdp: None,
        home,
        started: Instant::now(),
        link: (0, Instant::now()),
        was_connected: false,
        clicked: false,
        elsewhere: vec![unsafe { GetForegroundWindow() }],
    }));
    let rdp = std::rc::Rc::new(Rdp::create(window, client_area(window))?);
    rdp.configure(WIDTH, HEIGHT)?;
    if check {
        println!("ok: the control is ready (connected={})", rdp.connected());
        return Ok(());
    }
    with(|s| s.rdp = Some(rdp.clone()));
    show(window);
    rdp.connect()?;
    unsafe {
        SetTimer(Some(window), TIMER, 250, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    // Release the control before the apartment goes.
    STATE.set(None);
    Ok(())
}
