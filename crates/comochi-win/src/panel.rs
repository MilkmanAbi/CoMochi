//! The guide panel: one small window beside the control a step is about,
//! saying what to do in large text, with a few plain buttons. It looks like
//! Windows (system font, theme colours, standard buttons, rounded corners),
//! follows light and dark mode and high contrast, and never takes focus from
//! the person's app.

use comochi_core::model::Rect;
use comochi_core::present::Panel;
use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetDC, GetSysColor, InvalidateRect, ReleaseDC, RoundRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, CLEARTYPE_QUALITY, COLOR_BTNFACE, COLOR_WINDOW, COLOR_WINDOWTEXT,
    DEFAULT_CHARSET, DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
    FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("CoMochiGuide");
const BUTTON: usize = 2000;

enum Order {
    Show(Panel),
    Hide,
}

static PRESSES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static SHOWN_AT: Mutex<Option<Rect>> = Mutex::new(None);

fn sender() -> &'static Mutex<Option<Sender<Order>>> {
    static SENDER: Mutex<Option<Sender<Order>>> = Mutex::new(None);
    &SENDER
}

fn send(order: Order) -> Result<(), String> {
    let mut slot = sender().lock().map_err(|_| "panel stopped")?;
    if slot.is_none() {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run(rx));
        *slot = Some(tx);
    }
    slot.as_ref()
        .and_then(|tx| tx.send(order).ok())
        .ok_or_else(|| "the panel has stopped".to_string())
}

pub fn show(panel: &Panel) -> Result<(), String> {
    send(Order::Show(panel.clone()))
}

pub fn hide() {
    if sender().lock().is_ok_and(|s| s.is_some()) {
        let _ = send(Order::Hide);
    }
}

/// Buttons pressed since the last call, by index.
pub fn presses() -> Vec<usize> {
    PRESSES
        .lock()
        .map(|mut p| std::mem::take(&mut *p))
        .unwrap_or_default()
}

/// Where the panel is on screen, while it shows.
pub fn rect() -> Option<Rect> {
    SHOWN_AT.lock().ok().and_then(|r| *r)
}

struct Look {
    scale: i32,
    text: f32,
    heading: HFONT,
    body: HFONT,
    button: HFONT,
    background: COLORREF,
    foreground: COLORREF,
    muted: COLORREF,
    dark: bool,
    contrast: bool,
}

struct State {
    window: HWND,
    panel: Panel,
    look: Look,
    brush: HBRUSH,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value: u32 = 0;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(value)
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
            w!("Segoe UI Variable Text"),
        )
    }
}

fn look() -> Look {
    let scale = unsafe { GetDpiForSystem() }.max(96) as i32;
    let text = crate::overlay::text_scale();
    let px = |v: f32| (v * text) as i32 * scale / 96;
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let contrast = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::from_mut(&mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    };
    let dark = !contrast
        && dword(
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
        ) == Some(0);
    let (background, foreground, muted) = if contrast {
        unsafe {
            (
                COLORREF(GetSysColor(COLOR_WINDOW)),
                COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
                COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
            )
        }
    } else if dark {
        (
            COLORREF(0x0020_2020),
            COLORREF(0x00FF_FFFF),
            COLORREF(0x00C8_C8C8),
        )
    } else {
        (
            COLORREF(0x00F3_F3F3),
            COLORREF(0x001A_1A1A),
            COLORREF(0x005C_5C5C),
        )
    };
    Look {
        scale,
        text,
        heading: font(px(14.0), FW_NORMAL.0 as i32),
        body: font(px(22.0), FW_SEMIBOLD.0 as i32),
        button: font(px(15.0), FW_NORMAL.0 as i32),
        background,
        foreground,
        muted,
        dark,
        contrast,
    }
}

fn s(look: &Look, v: i32) -> i32 {
    v * look.scale / 96
}

fn width(look: &Look) -> i32 {
    s(look, (460.0 * look.text.min(1.6)) as i32)
}

fn measure(dc: HDC, text: &str, font: HFONT, width: i32) -> i32 {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut r = RECT {
        right: width,
        ..Default::default()
    };
    unsafe {
        let old = SelectObject(dc, HGDIOBJ(font.0));
        DrawTextW(
            dc,
            &mut wide,
            &mut r,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(dc, old);
    }
    r.bottom
}

/// Heights: (heading, body, buttons top, total).
fn layout(window: HWND, look: &Look, panel: &Panel) -> (i32, i32, i32, i32) {
    let pad = s(look, 18);
    let inner = width(look) - pad * 2;
    unsafe {
        let dc = GetDC(Some(window));
        let heading = measure(dc, &panel.heading, look.heading, inner);
        let body = measure(dc, &panel.text, look.body, inner);
        ReleaseDC(Some(window), dc);
        let buttons = pad + heading + s(look, 6) + body + s(look, 16);
        let total = buttons + s(look, 34) + pad;
        (heading, body, buttons, total)
    }
}

/// Beside the control: below it if there is room, else above, else at the
/// bottom of the screen; never over it.
fn place(look: &Look, near: Option<Rect>, size: (i32, i32)) -> (i32, i32) {
    let mut work = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    let gap = s(look, 16);
    let (w, h) = size;
    let fit_x = |x: i32| x.clamp(work.left + gap, (work.right - gap - w).max(work.left));
    let bottom = (
        fit_x((work.left + work.right - w) / 2),
        work.bottom - gap - h,
    );
    let Some(r) = near else {
        return bottom;
    };
    let x = fit_x(r.x + r.w / 2 - w / 2);
    if r.y + r.h + gap + h <= work.bottom {
        (x, r.y + r.h + gap)
    } else if r.y - gap - h >= work.top {
        (x, r.y - gap - h)
    } else {
        bottom
    }
}

fn paint(window: HWND) {
    STATE.with_borrow(|state| {
        let Some(state) = state.as_ref() else {
            return;
        };
        let look = &state.look;
        let pad = s(look, 18);
        let (heading_h, body_h, _, _) = layout(window, look, &state.panel);
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut ps);
            let mut all = RECT::default();
            let _ = GetClientRect(window, &mut all);
            FillRect(dc, &all, state.brush);
            SetBkMode(dc, TRANSPARENT);
            let draw = |text: &str, font: HFONT, colour: COLORREF, top: i32, height: i32| {
                let mut wide: Vec<u16> = text.encode_utf16().collect();
                let mut r = RECT {
                    left: pad,
                    top,
                    right: all.right - pad,
                    bottom: top + height,
                };
                SelectObject(dc, HGDIOBJ(font.0));
                SetTextColor(dc, colour);
                DrawTextW(dc, &mut wide, &mut r, DT_WORDBREAK | DT_NOPREFIX);
            };
            draw(
                &state.panel.heading,
                look.heading,
                look.muted,
                pad,
                heading_h,
            );
            draw(
                &state.panel.text,
                look.body,
                look.foreground,
                pad + heading_h + s(look, 6),
                body_h,
            );
            let _ = EndPaint(window, &ps);
        }
    });
}

/// Buttons drawn as Windows 11 draws them: a soft rounded box with a thin
/// edge, in the panel's light or dark colours; system colours in high
/// contrast.
fn draw_button(item: &DRAWITEMSTRUCT) {
    STATE.with_borrow(|state| {
        let Some(state) = state.as_ref() else {
            return;
        };
        let look = &state.look;
        let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
        let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
        let (fill, edge, text) = if look.contrast {
            unsafe {
                (
                    COLORREF(GetSysColor(COLOR_BTNFACE)),
                    COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
                    COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
                )
            }
        } else if look.dark {
            (
                COLORREF(if pressed { 0x0027_2727 } else { 0x0032_3232 }),
                COLORREF(0x0045_4545),
                COLORREF(0x00FF_FFFF),
            )
        } else {
            (
                COLORREF(if pressed { 0x00F0_F0F0 } else { 0x00FD_FDFD }),
                COLORREF(0x00D5_D5D5),
                COLORREF(0x001A_1A1A),
            )
        };
        let dc = item.hDC;
        let r = item.rcItem;
        unsafe {
            FillRect(dc, &r, state.brush);
            let brush = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, if focused { 2 } else { 1 }, edge);
            let old_brush = SelectObject(dc, HGDIOBJ(brush.0));
            let old_pen = SelectObject(dc, HGDIOBJ(pen.0));
            let round = s(look, 8);
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, round, round);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let _ = DeleteObject(HGDIOBJ(pen.0));
            let mut label = [0u16; 128];
            let length = GetWindowTextW(item.hwndItem, &mut label) as usize;
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, text);
            SelectObject(dc, HGDIOBJ(look.button.0));
            let mut area = r;
            DrawTextW(
                dc,
                &mut label[..length],
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
    });
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLORBTN => {
            // The strip around themed buttons takes the panel's colour.
            let brush = STATE.with_borrow(|s| s.as_ref().map(|s| (s.brush, s.look.background)));
            if let Some((brush, background)) = brush {
                unsafe {
                    SetBkColor(HDC(w.0 as _), background);
                }
                return LRESULT(brush.0 as isize);
            }
        }
        WM_DRAWITEM => {
            draw_button(unsafe { &*(l.0 as *const DRAWITEMSTRUCT) });
            return LRESULT(1);
        }
        WM_COMMAND => {
            let id = w.0 & 0xFFFF;
            if id >= BUTTON {
                if let Ok(mut presses) = PRESSES.lock() {
                    presses.push(id - BUTTON);
                }
            }
            return LRESULT(0);
        }
        // Pressing a button never takes focus from the person's app.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn create() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("CoMochi guide"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        // Rounded corners, as Windows 11 draws its own small windows.
        let round: u32 = 2;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWINDOWATTRIBUTE(33),
            std::ptr::from_ref(&round).cast(),
            4,
        );
        Some(window)
    }
}

fn build(window: HWND, panel: &Panel) {
    let look = look();
    unsafe {
        // Dark title-less windows want the dark frame too.
        let dark: u32 = look.dark.into();
        let _ = DwmSetWindowAttribute(
            window,
            DWMWINDOWATTRIBUTE(20),
            std::ptr::from_ref(&dark).cast(),
            4,
        );
        while let Ok(child) = GetWindow(window, GW_CHILD) {
            let _ = DestroyWindow(child);
        }
    }
    let (_, _, buttons_top, height) = layout(window, &look, panel);
    let total = width(&look);
    let (x, y) = place(&look, panel.near, (total, height));
    let pad = s(&look, 18);
    let gap = s(&look, 8);
    let count = panel.buttons.len().max(1) as i32;
    let each = (total - pad * 2 - gap * (count - 1)) / count;
    for (i, label) in panel.buttons.iter().enumerate() {
        unsafe {
            if let Ok(button) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                &HSTRING::from(label.as_str()),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                pad + i as i32 * (each + gap),
                buttons_top,
                each,
                s(&look, 34),
                Some(window),
                Some(HMENU((BUTTON + i) as *mut _)),
                None,
                None,
            ) {
                SendMessageW(
                    button,
                    WM_SETFONT,
                    Some(WPARAM(look.button.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
    }
    // The window's name is the instruction, so screen readers read it.
    unsafe {
        let _ = SetWindowTextW(
            window,
            &HSTRING::from(format!("{}. {}", panel.heading, panel.text)),
        );
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            x,
            y,
            total,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(window), None, true);
    }
    if let Ok(mut at) = SHOWN_AT.lock() {
        *at = Some(Rect {
            x,
            y,
            w: total,
            h: height,
        });
    }
    let brush = unsafe {
        if look.contrast {
            CreateSolidBrush(COLORREF(GetSysColor(COLOR_BTNFACE)))
        } else {
            CreateSolidBrush(look.background)
        }
    };
    STATE.with_borrow_mut(|state| {
        if let Some(old) = state.take() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.brush.0));
                for f in [old.look.heading, old.look.body, old.look.button] {
                    let _ = DeleteObject(HGDIOBJ(f.0));
                }
            }
        }
        *state = Some(State {
            window,
            panel: panel.clone(),
            look,
            brush,
        });
    });
    let _ = crate::overlay::announce(&format!("{}. {}", panel.heading, panel.text));
}

fn run(orders: Receiver<Order>) {
    let mut window = None;
    loop {
        match orders.recv_timeout(Duration::from_millis(30)) {
            Ok(Order::Show(panel)) => {
                if window.is_none() {
                    window = create();
                }
                if let Some(w) = window {
                    build(w, &panel);
                }
            }
            Ok(Order::Hide) => {
                if let Some(w) = window {
                    unsafe {
                        let _ = ShowWindow(w, SW_HIDE);
                    }
                }
                if let Ok(mut at) = SHOWN_AT.lock() {
                    *at = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        let _ = STATE.with_borrow(|s| s.as_ref().map(|s| s.window));
    }
}
