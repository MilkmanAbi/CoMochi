use crate::process;
use comochi_core::platform::{WindowId, WindowInfo};
use comochi_core::Rect;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetGUIThreadInfo, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, WindowFromPoint, GA_ROOT,
    GUITHREADINFO, GWL_EXSTYLE, GW_OWNER, SW_SHOWNOACTIVATE, WS_EX_TOOLWINDOW,
};

/// The engine's identifier for a window.
pub fn id_of(window: HWND) -> WindowId {
    window.0 as isize as WindowId
}

pub fn handle(id: WindowId) -> HWND {
    from_raw(id as isize)
}

fn from_raw(value: isize) -> HWND {
    HWND(value as *mut core::ffi::c_void)
}

pub fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

fn title(window: HWND) -> String {
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

pub fn frame_rect(window: HWND) -> Rect {
    unsafe {
        let mut r = RECT::default();
        let framed = DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if framed.is_err() && GetWindowRect(window, &mut r).is_err() {
            return Rect::default();
        }
        Rect {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        }
    }
}

fn cloaked(window: HWND) -> bool {
    let mut value = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            &mut value as *mut _ as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && value != 0
    }
}

fn owner(window: HWND) -> Option<HWND> {
    unsafe { GetWindow(window, GW_OWNER) }
        .ok()
        .filter(|h| !h.is_invalid())
}

pub fn pid_and_thread(window: HWND) -> (u32, u32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (pid, thread)
}

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
    let list = unsafe { &mut *(list.0 as *mut Vec<isize>) };
    list.push(window.0 as isize);
    TRUE
}

/// Every top-level window, front to back.
pub fn all_top_level() -> Vec<HWND> {
    let mut list: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list.into_iter().map(from_raw).collect()
}

/// Packaged apps are hosted in a frame window owned by another process.
fn content_pid(window: HWND, class: &str, frame_pid: u32) -> u32 {
    if class != "ApplicationFrameWindow" {
        return frame_pid;
    }
    let mut children: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(
            Some(window),
            Some(collect),
            LPARAM(&mut children as *mut _ as isize),
        );
    }
    children
        .into_iter()
        .map(from_raw)
        .find(|&c| class_name(c) == "Windows.UI.Core.CoreWindow")
        .map(|c| pid_and_thread(c).0)
        .unwrap_or(frame_pid)
}

pub fn info(id: WindowId) -> Option<WindowInfo> {
    let window = handle(id);
    unsafe {
        if !IsWindow(Some(window)).as_bool() {
            return None;
        }
    }
    let class = class_name(window);
    let (frame_pid, _) = pid_and_thread(window);
    let pid = content_pid(window, &class, frame_pid);
    unsafe {
        Some(WindowInfo {
            id,
            pid,
            // A console is a command line whatever program owns it, so it is
            // named for the console host, which policy keeps off limits.
            app: if class == "ConsoleWindowClass" {
                "conhost.exe".into()
            } else {
                process::exe_name(pid).unwrap_or_else(|| "unknown".into())
            },
            title: title(window),
            minimized: IsIconic(window).as_bool(),
            enabled: IsWindowEnabled(window).as_bool(),
            rect: frame_rect(window),
        })
    }
}

/// Windows a person would recognise as open apps. Dialogs are listed with the
/// window that owns them, not on their own.
pub fn list() -> Vec<WindowInfo> {
    all_top_level()
        .into_iter()
        .filter(|&w| unsafe {
            IsWindowVisible(w).as_bool()
                && !cloaked(w)
                && GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
        })
        .filter(|&w| owner(w).is_none_or(|o| !unsafe { IsWindowVisible(o) }.as_bool()))
        .filter(|&w| {
            !matches!(
                class_name(w).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd"
            )
        })
        .filter_map(|w| info(id_of(w)))
        .filter(|i| !i.title.is_empty() && !i.rect.is_empty())
        .collect()
}

/// Visible dialogs and menus that belong to `window`.
pub fn popups_of(window: HWND) -> Vec<HWND> {
    let (pid, thread) = pid_and_thread(window);
    all_top_level()
        .into_iter()
        .filter(|&other| other != window && unsafe { IsWindowVisible(other) }.as_bool())
        .filter(|&other| !cloaked(other))
        .filter(|&other| {
            let mut cursor = owner(other);
            for _ in 0..8 {
                match cursor {
                    Some(o) if o == window => return true,
                    Some(o) => cursor = owner(o),
                    None => break,
                }
            }
            // Classic menus are unowned windows of the same UI thread.
            class_name(other) == "#32768" && pid_and_thread(other) == (pid, thread)
        })
        .collect()
}

/// The control with keyboard focus inside the thread that owns `window`, even
/// when that window is in the background.
pub fn focused_control(window: HWND) -> Option<HWND> {
    let (_, thread) = pid_and_thread(window);
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(thread, &mut info) }.ok()?;
    (!info.hwndFocus.is_invalid()).then_some(info.hwndFocus)
}

pub fn foreground() -> WindowId {
    id_of(unsafe { GetForegroundWindow() })
}

/// Whether `other` is `window` itself, one of its dialogs or menus, or a window
/// owned by it.
pub fn belongs_to(other: HWND, window: HWND) -> bool {
    other == window || popups_of(window).contains(&other)
}

/// The top-level window that would receive a click at a screen position.
pub fn top_level_at(x: i32, y: i32) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

/// The same just before CoMochi presses there: the mochi on the desktop is never
/// what is meant, so it steps aside. Not for looking at the person's own clicks,
/// which may well be meant for it.
pub fn about_to_press(x: i32, y: i32) -> HWND {
    let hit = top_level_at(x, y);
    if crate::buddy::make_way(hit) {
        top_level_at(x, y)
    } else {
        hit
    }
}

/// Whether the lock screen or the sign-in screen is up, so that no window can be
/// brought forward and no input will reach one.
pub fn screen_locked() -> bool {
    let (pid, _) = pid_and_thread(unsafe { GetForegroundWindow() });
    process::exe_name(pid).is_some_and(|name| name == "lockapp.exe" || name == "logonui.exe")
}

/// Starts a program without asking for focus. Apps are free to activate
/// themselves anyway. The arguments are checked again here, against the same
/// allowlist the engine used; `profile` adds the app's own profile folder.
pub fn launch(
    program: &str,
    args: &[String],
    profile: Option<&std::path::Path>,
) -> Result<(), String> {
    let app = comochi_core::policy::normalize(program);
    comochi_core::launch::check_args(&app, args).map_err(|e| format!("denied: {e}"))?;
    let mut all = profile.map_or_else(Vec::new, |dir| {
        comochi_core::launch::profile_args(&app, dir)
    });
    all.extend(args.iter().cloned());
    let parameters: String = all
        .iter()
        .map(|a| crate::session::quoted(a))
        .collect::<Vec<_>>()
        .join(" ");
    let file: Vec<u16> = program.encode_utf16().chain([0]).collect();
    let parameters: Vec<u16> = parameters.encode_utf16().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(file.as_ptr()),
            if all.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(parameters.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNOACTIVATE,
        )
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(format!("could not start `{program}`"))
    }
}
