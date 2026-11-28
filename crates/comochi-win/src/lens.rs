//! The lens: one control shown enlarged, live, right beside itself, so the
//! person can read it without magnifying the whole screen. Built on the
//! windowed magnifier of the Magnification API; it runs on the magnifier's
//! thread, which has already started magnification.

use crate::win;
use comochi_core::model::Rect;
use comochi_core::present::Lens;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Magnification::{
    MagSetWindowFilterList, MagSetWindowSource, MagSetWindowTransform, MAGTRANSFORM,
    MW_FILTERMODE_EXCLUDE, WC_MAGNIFIER,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The lens never grows past this share of the screen.
const MOST_WIDTH: f64 = 0.6;
const MOST_HEIGHT: f64 = 0.4;

pub struct Shown {
    lens: Lens,
    host: HWND,
    view: HWND,
    placed: Option<(Rect, Rect)>,
}

fn screen() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

fn work_area() -> RECT {
    let mut work = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    work
}

unsafe extern "system" fn host_procedure(
    window: HWND,
    message: u32,
    w: windows::Win32::Foundation::WPARAM,
    l: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

pub fn open(lens: Lens) -> Result<Shown, String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(host_procedure),
            hInstance: instance.into(),
            lpszClassName: w!("CoMochiLens"),
            ..Default::default()
        });
        // Click-through and never focused: it is only for looking.
        let host = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("CoMochiLens"),
            w!("CoMochi lens"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("could not open the lens: {}", e.message()))?;
        let _ = SetLayeredWindowAttributes(host, COLORREF(0), 255, LWA_ALPHA);
        // Rounded corners and a visible edge, so it reads as a separate view.
        let round: u32 = 2;
        let _ = DwmSetWindowAttribute(
            host,
            DWMWINDOWATTRIBUTE(33),
            std::ptr::from_ref(&round).cast(),
            4,
        );
        let edge: u32 = 0x0000_A5FF;
        let _ = DwmSetWindowAttribute(
            host,
            DWMWINDOWATTRIBUTE(34),
            std::ptr::from_ref(&edge).cast(),
            4,
        );
        let view = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_MAGNIFIER,
            w!("CoMochi lens view"),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            10,
            10,
            Some(host),
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("could not open the lens: {}", e.message()))?;
        let mut shown = Shown {
            lens,
            host,
            view,
            placed: None,
        };
        shown.update(None);
        Ok(shown)
    }
}

impl Shown {
    pub fn close(self) {
        unsafe {
            let _ = DestroyWindow(self.host);
        }
    }

    /// What to show now: the control where its window has moved it, or the
    /// keyboard focus.
    fn source(&self, focus: Option<Rect>) -> Option<Rect> {
        let base = match self.lens.source {
            Some(r) => r,
            None => {
                let f = focus?;
                // Some room around the text cursor, to read the words by it.
                let w = f.w.max(240);
                Rect {
                    x: f.x + f.w / 2 - w / 2,
                    y: f.y - 6,
                    w,
                    h: f.h + 12,
                }
            }
        };
        let Some(id) = self.lens.window else {
            return Some(base);
        };
        let window = win::handle(id);
        if !unsafe { IsWindowVisible(window) }.as_bool() || unsafe { IsIconic(window) }.as_bool() {
            return None;
        }
        if self.lens.source.is_none() {
            return Some(base);
        }
        let now = win::frame_rect(window);
        Some(Rect {
            x: base.x + now.x - self.lens.frame.x,
            y: base.y + now.y - self.lens.frame.y,
            ..base
        })
    }

    /// Follows the control (or focus) and keeps the view fresh. `focus` is the
    /// keyboard focus, for a lens that follows it.
    pub fn update(&mut self, focus: Option<Rect>) {
        let Some(source) = self.source(focus) else {
            unsafe {
                let _ = ShowWindow(self.host, SW_HIDE);
            }
            self.placed = None;
            return;
        };
        let source = Rect {
            x: source.x - 6,
            y: source.y - 6,
            w: source.w + 12,
            h: source.h + 12,
        };
        let (sw, sh) = screen();
        let factor = self
            .lens
            .factor
            .min(sw as f64 * MOST_WIDTH / source.w.max(1) as f64)
            .min(sh as f64 * MOST_HEIGHT / source.h.max(1) as f64)
            .max(1.0);
        let size = (
            (source.w as f64 * factor) as i32,
            (source.h as f64 * factor) as i32,
        );
        let at = place(source, size);
        let placed = (source, at);
        unsafe {
            if self.placed != Some(placed) {
                let mut transform = MAGTRANSFORM {
                    v: [
                        factor as f32,
                        0.0,
                        0.0,
                        0.0,
                        factor as f32,
                        0.0,
                        0.0,
                        0.0,
                        1.0,
                    ],
                };
                let _ = MagSetWindowTransform(self.view, &mut transform);
                let _ = MagSetWindowSource(
                    self.view,
                    RECT {
                        left: source.x,
                        top: source.y,
                        right: source.x + source.w,
                        bottom: source.y + source.h,
                    },
                );
                // Not CoMochi's own marks, nor the lens itself.
                let mut skip: Vec<HWND> =
                    [w!("CoMochiOverlay"), w!("CoMochiGuide"), w!("CoMochiLens")]
                        .into_iter()
                        .filter_map(|class| FindWindowW(class, None).ok())
                        .collect();
                let _ = MagSetWindowFilterList(
                    self.view,
                    MW_FILTERMODE_EXCLUDE,
                    skip.len() as i32,
                    skip.as_mut_ptr(),
                );
                let _ = SetWindowPos(
                    self.view,
                    None,
                    0,
                    0,
                    at.w,
                    at.h,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                let _ = SetWindowPos(
                    self.host,
                    Some(HWND_TOPMOST),
                    at.x,
                    at.y,
                    at.w,
                    at.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.placed = Some(placed);
            }
            // Above CoMochi's own dimming, which is redrawn now and then.
            let _ = SetWindowPos(
                self.host,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(self.view), None, true);
        }
    }
}

/// Beside the control and not over it: below, above, right, or left, as
/// there is room; inside the work area.
fn place(source: Rect, (w, h): (i32, i32)) -> Rect {
    let work = work_area();
    let gap = 12;
    let fit_x = |x: i32| x.clamp(work.left + gap, (work.right - gap - w).max(work.left));
    let fit_y = |y: i32| y.clamp(work.top + gap, (work.bottom - gap - h).max(work.top));
    let centre_x = fit_x(source.x + source.w / 2 - w / 2);
    let centre_y = fit_y(source.y + source.h / 2 - h / 2);
    let options = [
        (centre_x, source.y + source.h + gap),
        (centre_x, source.y - gap - h),
        (source.x + source.w + gap, centre_y),
        (source.x - gap - w, centre_y),
    ];
    let inside = |&(x, y): &(i32, i32)| {
        x >= work.left && y >= work.top && x + w <= work.right && y + h <= work.bottom
    };
    let (x, y) = options
        .into_iter()
        .find(inside)
        .unwrap_or((centre_x, fit_y(work.bottom - h)));
    Rect { x, y, w, h }
}
