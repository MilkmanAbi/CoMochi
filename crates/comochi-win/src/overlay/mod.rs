//! Overlays: highlights, arrows, dimming and captions drawn over the screen in
//! one click-through, never-activated, topmost window. Shapes follow the window
//! they belong to, and hide while it is minimised or gone.
//!
//! Everything runs on one thread that owns the window and the Direct2D objects.
//! The window is not hidden from screen capture: someone helping remotely
//! should see what the person sees.

mod draw;

use crate::win;
use comochi_core::present::{Overlay, Shape};
use comochi_core::Rect;
use draw::Painter;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{
    NotificationKind_Other, NotificationProcessing_ImportantAll, NotifyWinEvent,
    UiaHostProviderFromHwnd, UiaRaiseNotificationEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, PeekMessageW, RegisterClassW, SetPropW,
    SetWindowTextW, ShowWindow, UpdateLayeredWindow, CHILDID_SELF, EVENT_OBJECT_LIVEREGIONCHANGED,
    MSG, OBJID_CLIENT, PM_REMOVE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// The overlay window's class, so tests and tools can find it.
pub const CLASS: PCWSTR = w!("CoMochiOverlay");
/// How often moved windows are noticed.
const FOLLOW: Duration = Duration::from_millis(150);

enum Order {
    Show {
        overlays: Vec<Overlay>,
        text_scale: f32,
    },
    /// Tells the person's screen reader something.
    Announce(String),
}

/// A window of marks of its own: what one owner clears is never another's.
struct Layer {
    class: PCWSTR,
    sender: Mutex<Option<Sender<Order>>>,
}

// SAFETY: the class is a constant string.
unsafe impl Sync for Layer {}

const fn layer(class: PCWSTR) -> Layer {
    Layer {
        class,
        sender: Mutex::new(None),
    }
}

/// What agents draw.
static AGENTS: Layer = layer(CLASS);
/// What the person's own tools draw, and what goes with their pointer.
static PERSON: Layer = layer(w!("CoMochiPersonOverlay"));
static POINTER: Layer = layer(w!("CoMochiPointerOverlay"));

fn send(layer: &'static Layer, order: Order) -> Result<(), String> {
    let mut slot = layer.sender.lock().map_err(|_| "overlay thread poisoned")?;
    if slot.is_none() {
        let (tx, rx) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        std::thread::spawn(move || run(rx, ready, layer.class_name()));
        started
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "the overlay did not start".to_string())??;
        *slot = Some(tx);
    }
    slot.as_ref()
        .and_then(|tx| tx.send(order).ok())
        .ok_or_else(|| "the overlay has stopped".to_string())
}

/// The name of a window class, which may cross threads.
#[derive(Clone, Copy)]
struct ClassName(PCWSTR);
// SAFETY: as above.
unsafe impl Send for ClassName {}

impl Layer {
    fn class_name(&self) -> ClassName {
        ClassName(self.class)
    }
}

fn replace(layer: &'static Layer, overlays: &[Overlay], text_scale: f32) -> Result<(), String> {
    // Nothing to clear if nothing was ever drawn.
    if overlays.is_empty() && layer.sender.lock().is_ok_and(|s| s.is_none()) {
        return Ok(());
    }
    send(
        layer,
        Order::Show {
            overlays: overlays.to_vec(),
            text_scale,
        },
    )
}

/// Replaces what agents have drawn. Empty clears.
pub fn show(overlays: &[Overlay], text_scale: f32) -> Result<(), String> {
    replace(&AGENTS, overlays, text_scale)
}

/// Replaces what the person's own tools have drawn.
pub fn show_person(overlays: &[Overlay], text_scale: f32) -> Result<(), String> {
    replace(&PERSON, overlays, text_scale)
}

/// Replaces what goes with the pointer.
pub fn show_pointer(overlays: &[Overlay]) -> Result<(), String> {
    replace(&POINTER, overlays, 1.0)
}

/// The whole monitor a point is on.
pub fn monitor_at(x: i32, y: i32) -> Rect {
    draw::monitor_bounds(Rect { x, y, w: 1, h: 1 })
}

/// Has the person's screen reader say this.
pub fn announce(text: &str) -> Result<(), String> {
    send(&AGENTS, Order::Announce(text.to_string()))
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn create(class: PCWSTR) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            class,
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
        .map_err(|e| e.message())?;
        // Not a full-screen app: Windows keeps showing its notifications.
        let _ = SetPropW(
            window,
            w!("NonRudeHWND"),
            Some(HANDLE(std::ptr::dangling_mut())),
        );
        Ok(window)
    }
}

/// Where each overlay is now: moved with its window, or None if hidden.
fn placed(overlays: &[Overlay]) -> Vec<Shape> {
    overlays
        .iter()
        .filter_map(|o| {
            let (dx, dy) = match o.window {
                None => (0, 0),
                Some(id) => {
                    let info = win::info(id)?;
                    if info.minimized {
                        return None;
                    }
                    (info.rect.x - o.frame.x, info.rect.y - o.frame.y)
                }
            };
            let shift = |r: Rect| Rect {
                x: r.x + dx,
                y: r.y + dy,
                ..r
            };
            Some(match &o.shape {
                Shape::Outline { rect } => Shape::Outline { rect: shift(*rect) },
                Shape::Arrow { target } => Shape::Arrow {
                    target: shift(*target),
                },
                Shape::Spotlight { rect } => Shape::Spotlight { rect: shift(*rect) },
                Shape::Focus { rects } => Shape::Focus {
                    rects: rects.iter().map(|r| shift(*r)).collect(),
                },
                Shape::Caption { near, text } => Shape::Caption {
                    near: shift(*near),
                    text: text.clone(),
                },
                Shape::Explain { over, text } => Shape::Explain {
                    over: shift(*over),
                    text: text.clone(),
                },
                Shape::Tag { near, text } => Shape::Tag {
                    near: shift(*near),
                    text: text.clone(),
                },
                Shape::Grid { .. } | Shape::Rest { .. } => o.shape.clone(),
            })
        })
        .collect()
}

/// Paints shapes into the layered window, or hides it.
fn render(
    window: HWND,
    painter: &Painter,
    shapes: &[Shape],
    text_scale: f32,
) -> Result<(), String> {
    let Some((area, paints)) = painter.plan(shapes, text_scale) else {
        unsafe {
            let _ = ShowWindow(window, SW_HIDE);
        }
        return Ok(());
    };
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: area.w,
                biHeight: -area.h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let result = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) => {
                let old = SelectObject(dc, HGDIOBJ(bitmap.0));
                let painted = painter.paint(dc, area, &paints).map_err(|e| e.message());
                let updated = painted.and_then(|()| {
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    UpdateLayeredWindow(
                        window,
                        Some(screen),
                        Some(&POINT {
                            x: area.x,
                            y: area.y,
                        }),
                        Some(&SIZE {
                            cx: area.w,
                            cy: area.h,
                        }),
                        Some(dc),
                        Some(&POINT::default()),
                        windows::Win32::Foundation::COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    )
                    .map_err(|e| e.message())
                });
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                updated
            }
            Err(e) => Err(e.message()),
        };
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if result.is_ok() {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        result
    }
}

/// Windows that hold announcements, used in turn: a screen reader reads the
/// words a moment later, when the next ones may already be there.
const VOICES: usize = 4;

thread_local! {
    static SAID: std::cell::RefCell<(Vec<HWND>, usize)> =
        const { std::cell::RefCell::new((Vec::new(), 0)) };
}

/// Tells NVDA. It passes over notifications from any program but the one in
/// front, which CoMochi never is, but listens to live regions of windows that
/// stay on top. The window is never shown.
fn tell_live(text: &str) {
    SAID.with_borrow_mut(|(windows, next)| unsafe {
        if windows.len() < VOICES {
            let made = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            );
            windows.extend(made);
        }
        let Some(&window) = windows.get(*next % windows.len().max(1)) else {
            return;
        };
        *next = (*next + 1) % VOICES;
        if SetWindowTextW(window, &HSTRING::from(text)).is_ok() {
            NotifyWinEvent(
                EVENT_OBJECT_LIVEREGIONCHANGED,
                window,
                OBJID_CLIENT.0,
                CHILDID_SELF as i32,
            );
        }
    });
}

fn announce_now(window: HWND, text: &str) {
    tell_live(text);
    unsafe {
        if let Ok(provider) = UiaHostProviderFromHwnd(window) {
            let _ = UiaRaiseNotificationEvent(
                &provider,
                NotificationKind_Other,
                NotificationProcessing_ImportantAll,
                &windows::core::BSTR::from(text),
                &windows::core::BSTR::from("CoMochi"),
            );
        }
    }
}

fn run(orders: Receiver<Order>, ready: Sender<Result<(), String>>, class: ClassName) {
    let started = create(class.0).and_then(|window| {
        Painter::new()
            .map(|painter| (window, painter))
            .map_err(|e| e.message())
    });
    let (window, painter) = match started {
        Ok(parts) => {
            let _ = ready.send(Ok(()));
            parts
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut current: Vec<Overlay> = Vec::new();
    let mut scale = 1.0;
    let mut drawn: Vec<Shape> = Vec::new();
    loop {
        match orders.recv_timeout(FOLLOW) {
            Ok(Order::Show {
                overlays,
                text_scale,
            }) => {
                current = overlays;
                scale = text_scale;
                drawn.clear();
            }
            Ok(Order::Announce(text)) => announce_now(window, &text),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let shapes = placed(&current);
        if shapes != drawn || (drawn.is_empty() && current.is_empty()) {
            if let Err(e) = render(window, &painter, &shapes, scale) {
                eprintln!("comochi: overlay: {e}");
            }
            drawn = shapes;
        }
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }
}

/// For tests: the overlay window, if one has been made.
pub fn window() -> Option<HWND> {
    unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(CLASS, None) }.ok()
}

/// The person's Windows text size (Settings, Accessibility, Text size), as a
/// factor from 1 to 2.25.
pub fn text_scale() -> f32 {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut percent: u32 = 100;
    let mut size = std::mem::size_of::<u32>() as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Accessibility"),
            w!("TextScaleFactor"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut percent).cast()),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return 1.0;
    }
    (percent.clamp(100, 225) as f32) / 100.0
}
