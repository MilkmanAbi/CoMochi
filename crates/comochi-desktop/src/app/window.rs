//! The app's window: a web view with the built-in page, on a thread of its own.

use super::requests::{self, Daemon, Health};
use super::Tab;
use base64::Engine as _;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, CapturePreviewCompletedHandler, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, ProcessFailedEventHandler, WebMessageReceivedEventHandler,
};
use windows::core::{w, Interface, BOOL, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_POINTER, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH, WHITE_BRUSH};
use windows::Win32::System::Com::{
    CoInitializeEx, COINIT_APARTMENTTHREADED, STGM_CREATE, STGM_WRITE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
use windows::Win32::UI::WindowsAndMessaging::*;

const PAGE: &str = include_str!("page.html");
const MOCHI: &[u8] = include_bytes!("../../../../assets/mochi-96.png");
const CLASS: PCWSTR = w!("CoMochiApp");
/// There is something for the page.
const NEWS: u32 = WM_APP + 1;
/// An answer came: back above the windows the assistant worked in.
const RAISE: u32 = WM_APP + 2;
/// The mochi's task has ended: to the front, with the keyboard.
const FRONT: u32 = WM_APP + 3;
/// Take the picture (picture mode).
const SHOOT: usize = 1;
const SIZE: (i32, i32) = (460, 720);

/// The window, 0 when there is none, or -1 while it is being made.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Messages for the page, from any thread.
static NEWS_FOR_PAGE: Mutex<Vec<Value>> = Mutex::new(Vec::new());

struct View {
    controller: ICoreWebView2Controller,
    page: ICoreWebView2,
}

thread_local! {
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
    /// The page has said it listens; until then messages wait.
    static READY: Cell<bool> = const { Cell::new(false) };
    static PICTURE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn news(message: Value) {
    NEWS_FOR_PAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(message);
    let window = WINDOW.load(SeqCst);
    if window > 0 {
        // SAFETY: a message to a window that has gone is only refused.
        unsafe {
            let _ = PostMessageW(Some(HWND(window as _)), NEWS, WPARAM(0), LPARAM(0));
        }
    }
}

/// How a picture should look (picture mode).
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    pub dark: Option<bool>,
    pub zoom: Option<f64>,
}

/// Shows the app, or brings it to the front, at a part of the page.
pub fn open(home: PathBuf, tab: Tab) {
    news(json!({ "tab": tab.name() }));
    if let Err(window) = WINDOW.compare_exchange(0, -1, SeqCst, SeqCst) {
        if window > 0 {
            let window = HWND(window as _);
            // SAFETY: as above.
            unsafe {
                if IsIconic(window).as_bool() {
                    let _ = ShowWindow(window, SW_RESTORE);
                }
                let _ = SetForegroundWindow(window);
            }
        }
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = live(&home, None, Look::default()) {
            eprintln!("app: {e}");
            let text = format!(
                "The CoMochi window could not open.\n\n{e}\n\nIt needs Microsoft Edge WebView2, \
                 which is part of Windows 11."
            );
            // SAFETY: the strings live through the call.
            unsafe {
                MessageBoxW(None, &HSTRING::from(text), w!("CoMochi"), MB_ICONERROR);
            }
        }
        ended();
    });
}

fn ended() {
    VIEW.set(None);
    WINDOW.store(0, SeqCst);
    NEWS_FOR_PAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}

/// Saves how the app looks now, without showing it. `extra` is one more message
/// for the page, such as a conversation.
pub fn picture(
    home: &Path,
    file: &Path,
    tab: Tab,
    look: Look,
    extra: Option<Value>,
) -> Result<(), String> {
    comochi_win::init_ui();
    WINDOW.store(-1, SeqCst);
    news(json!({ "tab": tab.name() }));
    if let Some(extra) = extra {
        news(extra);
    }
    let result = live(home, Some(file), look);
    ended();
    result
}

/// Whether the person has apps dark.
fn dark() -> bool {
    let mut light = 1u32;
    let mut size = 4;
    // SAFETY: the value is four bytes, as said.
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        );
    }
    light == 0
}

fn fit(window: HWND) {
    let mut area = RECT::default();
    // SAFETY: plain calls about our own window.
    unsafe {
        let _ = GetClientRect(window, &mut area);
        VIEW.with_borrow(|v| {
            if let Some(view) = v {
                let _ = view.controller.SetBounds(area);
            }
        });
    }
}

fn tell_page(window: HWND) {
    if !READY.get() {
        return;
    }
    let page = VIEW.with_borrow(|v| v.as_ref().map(|v| v.page.clone()));
    let Some(page) = page else { return };
    let messages =
        std::mem::take(&mut *NEWS_FOR_PAGE.lock().unwrap_or_else(PoisonError::into_inner));
    for message in messages {
        // SAFETY: the string lives through the call.
        let sent = unsafe { page.PostWebMessageAsJson(&HSTRING::from(message.to_string())) };
        if let Err(e) = sent {
            eprintln!("app: {}", e.message());
        }
    }
    if PICTURE.with_borrow(Option::is_some) {
        // Once it has been drawn.
        unsafe {
            SetTimer(Some(window), SHOOT, 700, None);
        }
    }
}

fn shoot(window: HWND) {
    let Some(file) = PICTURE.take() else { return };
    let Some(page) = VIEW.with_borrow(|v| v.as_ref().map(|v| v.page.clone())) else {
        return;
    };
    // SAFETY: the stream is kept by the web view until it is done.
    let begun = unsafe {
        SHCreateStreamOnFileEx(
            &HSTRING::from(file.as_os_str()),
            (STGM_CREATE | STGM_WRITE).0,
            0x80,
            true,
            None,
        )
        .and_then(|stream| {
            let target = window.0 as isize;
            page.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &CapturePreviewCompletedHandler::create(Box::new(move |_| {
                    PostMessageW(Some(HWND(target as _)), WM_CLOSE, WPARAM(0), LPARAM(0))
                })),
            )
        })
    };
    if let Err(e) = begun {
        eprintln!("app: {}", e.message());
        unsafe {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        NEWS => tell_page(window),
        // Shown above the rest without taking the keyboard from where it is.
        RAISE => unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            }
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(window, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        },
        FRONT => unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            if !SetForegroundWindow(window).as_bool() {
                SendMessageW(window, RAISE, None, None);
            }
        },
        WM_TIMER if w.0 == SHOOT => unsafe {
            let _ = KillTimer(Some(window), SHOOT);
            shoot(window);
        },
        WM_SIZE => fit(window),
        WM_SETFOCUS => {
            let controller = VIEW.with_borrow(|v| v.as_ref().map(|v| v.controller.clone()));
            if let Some(controller) = controller {
                let _ =
                    unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
            }
        }
        WM_DPICHANGED => unsafe {
            let area = *(l.0 as *const RECT);
            let _ = SetWindowPos(
                window,
                None,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        },
        WM_GETMINMAXINFO => unsafe {
            let limits = &mut *(l.0 as *mut MINMAXINFO);
            let scale = GetDpiForWindow(window).max(96) as i32;
            limits.ptMinTrackSize.x = 340 * scale / 96;
            limits.ptMinTrackSize.y = 360 * scale / 96;
        },
        WM_DESTROY => {
            // Its programs end with it.
            if let Some(view) = VIEW.take() {
                let _ = unsafe { view.controller.Close() };
            }
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    LRESULT(0)
}

fn create(picture: bool) -> Result<HWND, String> {
    // SAFETY: ordinary window making; the class lives as long as the program.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        // The program's icon is resource 1.
        let icon = LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: if dark() {
                HBRUSH(GetStockObject(BLACK_BRUSH).0)
            } else {
                HBRUSH(GetStockObject(WHITE_BRUSH).0)
            },
            ..Default::default()
        });
        let scale = GetDpiForSystem().max(96) as i32;
        let (x, y) = if picture {
            (-32000, -32000)
        } else {
            (CW_USEDEFAULT, CW_USEDEFAULT)
        };
        // A picture is taken where nobody sees it, and is nobody's window.
        let style = if picture {
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
        } else {
            WINDOW_EX_STYLE(0)
        };
        let window = CreateWindowExW(
            style,
            CLASS,
            w!("CoMochi"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            SIZE.0 * scale / 96,
            SIZE.1 * scale / 96,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message())?;
        let on = BOOL::from(dark());
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const on).cast(),
            size_of::<BOOL>() as u32,
        );
        Ok(window)
    }
}

/// Puts the web view into the window and loads the page.
fn fill(window: HWND, home: &Path, look: Look) -> Result<(), String> {
    let folder = HSTRING::from(home.join("app-view").as_os_str());
    let lost = || windows::core::Error::from(E_POINTER);
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |done| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None, &done)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |code, environment| {
            code?;
            let _ = tx.send(environment);
            Ok(())
        }),
    )
    .map_err(|e| e.to_string())?;
    let environment: ICoreWebView2Environment = rx.recv().ok().flatten().ok_or("no web view")?;
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |done| unsafe {
            environment
                .CreateCoreWebView2Controller(window, &done)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |code, controller| {
            code?;
            let _ = tx.send(controller);
            Ok(())
        }),
    )
    .map_err(|e| e.to_string())?;
    let controller: ICoreWebView2Controller = rx.recv().ok().flatten().ok_or("no web view")?;
    let asked = home.to_path_buf();
    let set_up = || -> windows::core::Result<()> {
        // SAFETY: calls to the web view on the thread it was made on.
        unsafe {
            let page = controller.CoreWebView2()?;
            let settings = page.Settings()?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            // F5 would lose the conversation.
            settings
                .cast::<ICoreWebView2Settings3>()?
                .SetAreBrowserAcceleratorKeysEnabled(false)?;
            if let Some(dark) = look.dark {
                let scheme = if dark {
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK
                } else {
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
                };
                page.cast::<ICoreWebView2_13>()?
                    .Profile()?
                    .SetPreferredColorScheme(scheme)?;
            }
            if let Some(zoom) = look.zoom {
                controller.SetZoomFactor(zoom)?;
            }
            let mut token = 0;
            // This page and no other: it may change what agents are allowed.
            let loaded = Cell::new(false);
            page.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| match args {
                    Some(args) if loaded.replace(true) => args.SetCancel(true),
                    _ => Ok(()),
                })),
                &mut token,
            )?;
            page.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    args.map_or(Ok(()), |a| a.SetHandled(true))
                })),
                &mut token,
            )?;
            let owner = window.0 as isize;
            page.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                    // An empty window is worse than none; it can be opened again.
                    PostMessageW(Some(HWND(owner as _)), WM_CLOSE, WPARAM(0), LPARAM(0))
                })),
                &mut token,
            )?;
            page.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    let args = args.ok_or_else(lost)?;
                    let mut text = PWSTR::null();
                    args.WebMessageAsJson(&mut text)?;
                    if let Ok(request) = serde_json::from_str::<Value>(&take_pwstr(text)) {
                        READY.set(true);
                        answer(asked.clone(), request);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let nonce = GUID::new()?.to_u128().to_string();
            let mochi = base64::engine::general_purpose::STANDARD.encode(MOCHI);
            let html = PAGE.replace("%NONCE%", &nonce).replace("%MOCHI%", &mochi);
            page.NavigateToString(&HSTRING::from(html))?;
            VIEW.set(Some(View {
                controller: controller.clone(),
                page,
            }));
            controller.SetIsVisible(true)
        }
    };
    set_up().map_err(|e| e.message())?;
    fit(window);
    Ok(())
}

/// Carries out a request on a thread of its own, then tells how things are.
fn answer(home: PathBuf, request: Value) {
    std::thread::spawn(move || {
        let result = requests::perform(&home, &request);
        let health = Daemon::default().health(&home, false);
        news(json!({ "state": requests::state(&home, &health) }));
        let (ok, text) = match result {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        };
        news(json!({"answer": request["id"], "ok": ok, "text": text}));
        // What it did may have brought another window over the chat.
        let window = WINDOW.load(SeqCst);
        if request["do"] == "front" && window > 0 {
            // SAFETY: as below.
            unsafe {
                let _ = PostMessageW(Some(HWND(window as _)), FRONT, WPARAM(0), LPARAM(0));
            }
        }
        if request["do"] == "chat" && window > 0 {
            // SAFETY: a message to a window that has gone is only refused.
            unsafe {
                let _ = PostMessageW(Some(HWND(window as _)), RAISE, WPARAM(0), LPARAM(0));
            }
        }
    });
}

/// Keeps the page up to date while its window is there.
fn follow(home: &Path, window: isize) {
    let mut daemon = Daemon::default();
    let mut last = Value::Null;
    while WINDOW.load(SeqCst) == window {
        let health = daemon.health(home, true);
        let now = requests::state(home, &health);
        if now != last {
            news(json!({ "state": now }));
            last = now;
        }
        let rest = if matches!(health, Health::Running(_)) {
            100
        } else {
            1000
        };
        std::thread::sleep(Duration::from_millis(rest));
    }
}

fn live(home: &Path, picture: Option<&Path>, look: Look) -> Result<(), String> {
    // SAFETY: once for this thread, which the web view needs to be like this.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.message())?;
    }
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let window = create(picture.is_some())?;
    // SAFETY: our own window, on its thread.
    unsafe {
        // Seen at once: the web view takes a moment.
        let _ = ShowWindow(
            window,
            if picture.is_some() {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOWNORMAL
            },
        );
        if let Err(e) = fill(window, home, look) {
            let _ = DestroyWindow(window);
            return Err(e);
        }
        if picture.is_none() {
            let _ = SetForegroundWindow(window);
        }
        PICTURE.set(picture.map(Path::to_path_buf));
        WINDOW.store(window.0 as isize, SeqCst);
        if picture.is_none() {
            let (home, target) = (home.to_path_buf(), window.0 as isize);
            std::thread::spawn(move || follow(&home, target));
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
