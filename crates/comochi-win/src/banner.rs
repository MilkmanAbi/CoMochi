//! What the person sees while an agent has control: a small notice at the top of
//! the screen that clicks pass through and that never takes focus. The same
//! thread keeps the display on when asked.

use crate::input;
use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    InvalidateRect, ReleaseDC, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    DEFAULT_CHARSET, DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_SEMIBOLD,
    HFONT, HGDIOBJ, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetSystemMetrics,
    PeekMessageW, RegisterClassW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE, SM_CXSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS: PCWSTR = w!("CoMochiNotice");
const STOPPED: &str = "Stopped. CoMochi will ask you before the agent continues.";
/// How long a one-off notice stays.
const NOTICE: Duration = Duration::from_secs(6);

pub enum Order {
    /// Control began: show this text, and perhaps keep the display on.
    Hold { text: Option<String>, display: bool },
    /// Control ended; keep showing for a while.
    Release { linger: Duration },
    /// A brief message.
    Notice { text: String },
}

pub fn send(order: Order) {
    static THREAD: OnceLock<Sender<Order>> = OnceLock::new();
    let sender = THREAD.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || run(receiver));
        sender
    });
    let _ = sender.send(order);
}

#[derive(Default)]
struct State {
    held: u32,
    text: Option<String>,
    display: bool,
    /// When the lingering notice ends.
    until: Option<Instant>,
    notice: Option<(String, Instant)>,
}

impl State {
    fn apply(&mut self, order: Order) {
        match order {
            Order::Hold { text, display } => {
                self.held += 1;
                self.text = text;
                self.display = display;
                self.until = None;
            }
            Order::Release { linger } => {
                self.held = self.held.saturating_sub(1);
                if self.held == 0 {
                    self.until = Some(Instant::now() + linger);
                }
            }
            Order::Notice { text } => self.notice = Some((text, Instant::now() + NOTICE)),
        }
    }

    fn expire(&mut self) {
        let now = Instant::now();
        if self.held == 0 && self.until.is_some_and(|u| now >= u) {
            self.until = None;
            self.text = None;
            self.display = false;
        }
        if self.notice.as_ref().is_some_and(|n| now >= n.1) {
            self.notice = None;
        }
    }

    fn showing(&self) -> Option<&str> {
        if let Some((text, _)) = &self.notice {
            return Some(text);
        }
        let text = self.text.as_deref()?;
        Some(if input::stop_pressed() { STOPPED } else { text })
    }

    fn quiet(&self) -> bool {
        self.held == 0 && self.until.is_none() && self.notice.is_none()
    }
}

thread_local! {
    /// What the window paints.
    static PAINTED: RefCell<(Vec<u16>, Option<HFONT>)> = const { RefCell::new((Vec::new(), None)) };
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message != WM_PAINT {
        return unsafe { DefWindowProcW(window, message, w, l) };
    }
    PAINTED.with_borrow_mut(|(text, font)| unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut paint);
        let mut area = RECT::default();
        let _ = GetClientRect(window, &mut area);
        let back = CreateSolidBrush(COLORREF(0x0026_2020));
        FillRect(dc, &area, back);
        let _ = DeleteObject(HGDIOBJ(back.0));
        if let Some(font) = *font {
            SelectObject(dc, HGDIOBJ(font.0));
        }
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        // Windows may paint the window before there is anything to say, and
        // DrawTextW reads from the pointer even when the length is zero.
        if !text.is_empty() {
            DrawTextW(
                dc,
                text,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        let _ = EndPaint(window, &paint);
    });
    LRESULT(0)
}

fn create() -> Option<(HWND, HFONT, i32)> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            CLASS,
            w!("CoMochi"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 232, LWA_ALPHA);
        let dpi = GetDpiForSystem().max(96) as i32;
        let font = CreateFontW(
            -14 * dpi / 96,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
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
        Some((window, font, dpi))
    }
}

/// Sizes the window to the text and shows it at the top centre of the screen.
fn show(window: HWND, font: HFONT, dpi: i32, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let dc = GetDC(Some(window));
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let mut area = RECT::default();
        DrawTextW(
            dc,
            &mut wide,
            &mut area,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(Some(window), dc);
        let width = area.right - area.left + 32 * dpi / 96;
        let height = area.bottom - area.top + 16 * dpi / 96;
        PAINTED.set((wide, Some(font)));
        let x = (GetSystemMetrics(SM_CXSCREEN) - width) / 2;
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            x.max(0),
            8 * dpi / 96,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(window), None, true);
    }
}

fn run(orders: Receiver<Order>) {
    let window = create();
    let mut state = State::default();
    let mut shown: Option<String> = None;
    let mut display_held = false;
    loop {
        let next = if state.quiet() {
            orders.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            orders.recv_timeout(Duration::from_millis(100))
        };
        match next {
            Ok(order) => state.apply(order),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(order) = orders.try_recv() {
            state.apply(order);
        }
        state.expire();

        if state.display != display_held {
            display_held = state.display;
            let flags = if display_held {
                ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            unsafe { SetThreadExecutionState(flags) };
        }

        let Some((window, font, dpi)) = window else {
            continue;
        };
        let wanted = state.showing().map(str::to_string);
        if wanted != shown {
            match &wanted {
                Some(text) => show(window, font, dpi, text),
                None => unsafe {
                    let _ = ShowWindow(window, SW_HIDE);
                },
            }
            shown = wanted;
        }
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    /// Painting happens inside a Windows callback, where a fault ends the
    /// process. Both an empty notice and a real one must survive it.
    #[test]
    fn the_notice_paints_with_and_without_text() {
        let (window, font, dpi) = create().expect("a notice window");
        let paint = || unsafe { SendMessageW(window, WM_PAINT, None, None) };
        paint();
        show(window, font, dpi, "CoMochi test");
        paint();
        PAINTED.set((Vec::new(), Some(font)));
        paint();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window);
        }
    }
}
