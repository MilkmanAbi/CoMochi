//! A question for the person that looks like the mochi's own bubble: large
//! words, large buttons, and the refusal ready under the keyboard. Like the
//! plain dialog it stands in for, it belongs to the daemon, which no agent may
//! drive.

use std::cell::{Cell, RefCell};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromWindow, HDC, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

const CLASS: PCWSTR = w!("CoMochiQuestion");
const INK: u32 = 0x47_3032;
const CARD: u32 = 0xFF_FBF5;
const WHITE: u32 = 0xFF_FFFF;
const PINK: u32 = 0xF9_ADA9;
/// From `dwmapi.h`.
const CORNERS: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const BORDER: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
const ROUND: u32 = 2;

pub struct Ask<'a> {
    pub heading: &'a str,
    pub body: &'a str,
    /// What each button answers, and its words. The last one is the refusal.
    pub buttons: &'a [(i32, &'a str)],
}

struct Artist {
    dwrite: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    _d2d: ID2D1Factory,
}

struct Open {
    artist: Artist,
    scale: f32,
    heading: IDWriteTextLayout,
    body: IDWriteTextLayout,
    body_at: f32,
    icon: HICON,
    buttons: Vec<(HWND, i32, IDWriteTextLayout)>,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    static ANSWER: Cell<Option<i32>> = const { Cell::new(None) };
}

fn colour(rgb: u32) -> D2D1_COLOR_F {
    let part = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(16),
        g: part(8),
        b: part(0),
        a: 1.0,
    }
}

impl Artist {
    fn new() -> Result<Artist> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                // Pixels: sizes are scaled by hand.
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            Ok(Artist {
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                target,
                _d2d: d2d,
            })
        }
    }

    /// Words no wider than `most`, and how large they turn out.
    fn words(
        &self,
        text: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        most: f32,
    ) -> Result<(IDWriteTextLayout, f32, f32)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                w!("Segoe UI Variable Display"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            let layout = self.dwrite.CreateTextLayout(&wide, &format, most, 4000.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Ok((layout, m.width.ceil(), m.height.ceil()))
        }
    }

    fn brush(&self, rgb: u32) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.target.CreateSolidColorBrush(&colour(rgb), None) }
    }

    fn draw(&self, dc: HDC, area: &RECT, paint: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.target.BindDC(dc, area)?;
            self.target.BeginDraw();
            self.target.Clear(Some(&colour(CARD)));
            let done = paint();
            self.target.EndDraw(None, None)?;
            done
        }
    }
}

impl Open {
    fn paint(&self, window: HWND, dc: HDC) -> Result<()> {
        let mut all = RECT::default();
        unsafe { GetClientRect(window, &mut all)? };
        let s = self.scale;
        let left = (PAD + ICON + GAP) * s;
        self.artist.draw(dc, &all, || {
            let ink = self.artist.brush(INK)?;
            for (layout, top) in [(&self.heading, PAD * s), (&self.body, self.body_at)] {
                unsafe {
                    self.artist.target.DrawTextLayout(
                        Vector2 { X: left, Y: top },
                        layout,
                        &ink,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
            Ok(())
        })?;
        let (at, size) = ((PAD * s) as i32, (ICON * s) as i32);
        unsafe { DrawIconEx(dc, at, at, self.icon, size, size, 0, None, DI_NORMAL) }
    }

    fn button(&self, item: &DRAWITEMSTRUCT) -> Result<()> {
        let Some(n) = self.buttons.iter().position(|b| b.0 == item.hwndItem) else {
            return Ok(());
        };
        let s = self.scale;
        let down = item.itemState.0 & ODS_SELECTED.0 != 0;
        let focus = item.itemState.0 & ODS_FOCUS.0 != 0;
        let (w, h) = (item.rcItem.right as f32, item.rcItem.bottom as f32);
        let shape = |inset: f32| D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: inset,
                top: inset,
                right: w - inset,
                bottom: h - inset,
            },
            radiusX: h / 2.0 - inset,
            radiusY: h / 2.0 - inset,
        };
        let words = &self.buttons[n].2;
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { words.GetMetrics(&mut m)? };
        self.artist.draw(item.hDC, &item.rcItem, || {
            let ink = self.artist.brush(INK)?;
            let fill = self.artist.brush(if n + 1 == self.buttons.len() {
                WHITE
            } else {
                PINK
            })?;
            let target = &self.artist.target;
            unsafe {
                // A second line around the one the keyboard is on.
                if focus {
                    target.DrawRoundedRectangle(&shape(1.5 * s), &ink, 2.4 * s, None);
                }
                let pill = shape(RING * s);
                target.FillRoundedRectangle(&pill, &fill);
                target.DrawRoundedRectangle(&pill, &ink, 2.0 * s, None);
                let drop = if down { s } else { 0.0 };
                let at = Vector2 {
                    X: (w - m.width) / 2.0,
                    Y: (h - m.height) / 2.0 + drop,
                };
                target.DrawTextLayout(at, words, &ink, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            Ok(())
        })
    }
}

const PAD: f32 = 26.0;
const ICON: f32 = 92.0;
const GAP: f32 = 20.0;
const WIDE: f32 = 400.0;
/// Around each button, for the line that shows where the keyboard is.
const RING: f32 = 5.0;

fn report(done: Result<()>) {
    if let Err(e) = done {
        eprintln!("question: {}", e.message());
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(window, &mut ps) };
            OPEN.with_borrow(|open| {
                if let Some(open) = open {
                    report(open.paint(window, dc));
                }
            });
            let _ = unsafe { EndPaint(window, &ps) };
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_DRAWITEM => {
            let item = unsafe { &*(l.0 as *const DRAWITEMSTRUCT) };
            OPEN.with_borrow(|open| {
                if let Some(open) = open {
                    report(open.button(item));
                }
            });
            LRESULT(1)
        }
        WM_COMMAND => {
            if (w.0 >> 16) as u32 == BN_CLICKED {
                ANSWER.set(Some((w.0 & 0xFFFF) as i32));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            ANSWER.set(refusal());
            LRESULT(0)
        }
        // Back from another window: on the refusal, as at first.
        WM_SETFOCUS => {
            let last = OPEN.with_borrow(|o| o.as_ref()?.buttons.last().map(|b| b.0));
            let _ = unsafe { SetFocus(last) };
            LRESULT(0)
        }
        // It can be dragged off what it covers.
        WM_NCHITTEST => LRESULT(HTCAPTION as isize),
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

fn refusal() -> Option<i32> {
    OPEN.with_borrow(|o| o.as_ref()?.buttons.last().map(|b| b.1))
}

/// Tab and the arrows go around, Enter presses the one the keyboard is on and
/// Escape refuses.
fn key(message: &MSG) -> bool {
    if message.message != WM_KEYDOWN {
        return false;
    }
    let all: Vec<HWND> = OPEN.with_borrow(|o| {
        o.as_ref()
            .map(|o| o.buttons.iter().map(|b| b.0).collect())
            .unwrap_or_default()
    });
    let focus = unsafe { GetFocus() };
    let Some(at) = all.iter().position(|b| *b == focus) else {
        return false;
    };
    let count = all.len();
    let back = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
    let pressed = message.wParam.0 as u16;
    let to = match pressed {
        k if k == VK_RETURN.0 => {
            // Held down since before, it was meant for something else.
            if message.lParam.0 & (1 << 30) == 0 {
                unsafe { SendMessageW(focus, BM_CLICK, None, None) };
            }
            return true;
        }
        k if k == VK_ESCAPE.0 => {
            ANSWER.set(refusal());
            return true;
        }
        k if k == VK_TAB.0 && back => at + count - 1,
        k if k == VK_LEFT.0 || k == VK_UP.0 => at + count - 1,
        k if k == VK_TAB.0 || k == VK_RIGHT.0 || k == VK_DOWN.0 => at + 1,
        _ => return false,
    };
    let _ = unsafe { SetFocus(Some(all[to % count])) };
    true
}

/// Gives the keyboard to the question that is open. Whether it has it. Windows
/// lets only the program in use hand the keyboard on, so this is for the program
/// in which the person has just asked for what the question is about.
pub fn to_front() -> bool {
    unsafe {
        let found = FindWindowW(CLASS, None).ok();
        let Some(window) = found.filter(|w| IsWindowVisible(*w).as_bool()) else {
            return false;
        };
        // Only a thread with a queue of its own can join another's.
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let ours = GetCurrentThreadId();
        let _ = AttachThreadInput(ours, front, true);
        let _ = BringWindowToTop(window);
        let _ = SetForegroundWindow(window);
        let _ = AttachThreadInput(ours, front, false);
        GetForegroundWindow() == window
    }
}

/// Shows it and blocks until it is answered. `None` if it cannot be shown.
pub fn ask(ask: &Ask) -> Option<i32> {
    ANSWER.set(None);
    let window = match open(ask) {
        Ok(window) => window?,
        Err(e) => {
            eprintln!("question: {}", e.message());
            return None;
        }
    };
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(window));
        let mut message = MSG::default();
        while ANSWER.get().is_none() && GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if !key(&message) {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        let _ = DestroyWindow(window);
    }
    OPEN.set(None);
    // Never a yes by accident.
    ANSWER.take().or(ask.buttons.last().map(|b| b.0))
}

fn open(ask: &Ask) -> Result<Option<HWND>> {
    let artist = Artist::new()?;
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let s = dpi as f32 / 96.0;
        let text = crate::overlay::text_scale();
        let work = info.rcWork;
        let room = (
            (work.right - work.left) as f32,
            (work.bottom - work.top) as f32,
        );
        let left = (PAD + ICON + GAP) * s;
        let most = (WIDE * s * text.min(1.6)).min(room.0 - left - 3.0 * PAD * s);
        let (heading, hw, hh) =
            artist.words(ask.heading, 25.0 * s * text, DWRITE_FONT_WEIGHT_BOLD, most)?;
        let (body, bw, bh) = artist.words(
            ask.body,
            18.0 * s * text,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            most,
        )?;
        let body_at = PAD * s + hh + 8.0 * s;
        // The buttons, in as many rows as they need.
        let ring = RING * s;
        let labels = ask
            .buttons
            .iter()
            .map(|(_, l)| artist.words(l, 19.0 * s * text, DWRITE_FONT_WEIGHT_BOLD, most))
            .collect::<Result<Vec<_>>>()?;
        let tall = labels.iter().map(|l| l.2).fold(0.0, f32::max) + 24.0 * s + 2.0 * ring;
        let first = (body_at + bh + 18.0 * s).max((PAD + ICON) * s - tall);
        let (mut x, mut y, mut right) = (0.0, first, hw.max(bw));
        let mut spots = Vec::new();
        for (_, w, _) in &labels {
            let wide = (w + 48.0 * s).max(96.0 * s) + 2.0 * ring;
            if x > 0.0 && x + wide > most {
                (x, y) = (0.0, y + tall);
            }
            spots.push((left - ring + x, y, wide));
            x += wide;
            right = right.max(x);
        }
        let size = (left + right + PAD * s, y + tall + (PAD - RING) * s);
        if size.0 > room.0 || size.1 > room.1 {
            return Ok(None);
        }
        let instance = GetModuleHandleW(None)?;
        let pixels = (ICON * s) as i32;
        // The program's own icon is the mochi.
        let icon = LoadImageW(
            Some(instance.into()),
            PCWSTR(1 as _),
            IMAGE_ICON,
            pixels,
            pixels,
            LR_SHARED,
        )
        .map(|i| HICON(i.0))
        .or_else(|_| LoadIconW(None, IDI_QUESTION))?;
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            ..Default::default()
        });
        let (wide, high) = (size.0 as i32, size.1 as i32);
        // The whole question, for a screen reader coming to it.
        let title = HSTRING::from(format!("{} {}", ask.heading, ask.body));
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
            CLASS,
            &title,
            WS_POPUP,
            (work.left + work.right - wide) / 2,
            (work.top + work.bottom - high) / 2,
            wide,
            high,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        for (what, value) in [(CORNERS, ROUND), (BORDER, bgr(INK).0)] {
            let _ = DwmSetWindowAttribute(window, what, std::ptr::from_ref(&value).cast(), 4);
        }
        let mut buttons = Vec::new();
        for (((id, label), (layout, ..)), (x, y, w)) in ask.buttons.iter().zip(labels).zip(spots) {
            let button = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                &HSTRING::from(*label),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                x as i32,
                y as i32,
                w as i32,
                tall as i32,
                Some(window),
                Some(HMENU(*id as isize as *mut _)),
                Some(instance.into()),
                None,
            );
            match button {
                Ok(button) => buttons.push((button, *id, layout)),
                // Half a question is worse than the plain one.
                Err(e) => {
                    let _ = DestroyWindow(window);
                    return Err(e);
                }
            }
        }
        OPEN.set(Some(Open {
            artist,
            scale: s,
            heading,
            body,
            body_at,
            icon,
            buttons,
        }));
        Ok(Some(window))
    }
}

fn bgr(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xFF) << 16 | (rgb & 0xFF00) | rgb >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "opens a window for a moment"]
    fn closing_it_or_escape_is_a_no() {
        crate::init_ui();
        for message in [(WM_CLOSE, 0), (WM_KEYDOWN, usize::from(VK_ESCAPE.0))] {
            let asked = std::thread::spawn(|| {
                ask(&Ask {
                    heading: "Press \u{201C}Send\u{201D} in Edge?",
                    body: "A test.",
                    buttons: &[(1, "Yes"), (2, "No")],
                })
            });
            let window = (0..50)
                .find_map(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    unsafe { FindWindowW(CLASS, None) }.ok()
                })
                .expect("it opens");
            std::thread::sleep(std::time::Duration::from_millis(300));
            unsafe {
                let last = GetWindow(GetWindow(window, GW_CHILD).unwrap(), GW_HWNDLAST).unwrap();
                let to = if message.0 == WM_CLOSE { window } else { last };
                PostMessageW(Some(to), message.0, WPARAM(message.1), LPARAM(0)).unwrap();
            }
            assert_eq!(asked.join().unwrap(), Some(2));
        }
    }
}
