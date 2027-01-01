//! The soft ring round the thing the mochi is talking about. It slides from one
//! to the next, and clicks go through it.

use super::canvas::Canvas;
use super::draw::Artist;
use super::travel::Spring;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Room for the ring outside what it goes round.
const ROOM: f32 = 30.0;

pub struct Glow {
    window: HWND,
    canvas: Option<Canvas>,
    sides: [Spring; 4],
    alpha: Spring,
    to: Option<[f32; 4]>,
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

impl Glow {
    pub fn new() -> Result<Glow, String> {
        let window = unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                lpszClassName: w!("CoMochiGlow"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                w!("CoMochiGlow"),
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
            .map_err(|e| e.message())?
        };
        Ok(Glow {
            window,
            canvas: None,
            sides: [Spring::new(0.0, 260.0, 27.0); 4],
            alpha: Spring::new(0.0, 200.0, 28.0),
            to: None,
        })
    }

    /// Goes to a place, or away.
    pub fn go(&mut self, at: Option<[i32; 4]>) {
        let to = at.map(|a| a.map(|n| n as f32));
        // It does not fly in from where it was long ago.
        if let (Some(to), true) = (to, self.alpha.now < 0.05) {
            for (side, to) in self.sides.iter_mut().zip(to) {
                side.put(to);
            }
        }
        self.to = to;
    }

    /// Whether it is on its way.
    pub fn moves(&self) -> bool {
        match self.to {
            Some(to) => {
                !self.alpha.rests(1.0, 0.02)
                    || self.sides.iter().zip(to).any(|(s, to)| !s.rests(to, 0.4))
            }
            None => self.alpha.now > 0.02,
        }
    }

    pub fn is_seen(&self) -> bool {
        self.to.is_some() || self.alpha.now > 0.02
    }

    pub fn draw(&mut self, artist: &Artist, scale: f32, t: f32, dt: f32, calm: bool) {
        if !self.is_seen() {
            return;
        }
        if let Some(to) = self.to {
            for (side, to) in self.sides.iter_mut().zip(to) {
                if calm {
                    side.put(to);
                } else {
                    side.follow(to, dt);
                }
            }
        }
        let wanted = if self.to.is_some() { 1.0 } else { 0.0 };
        if calm {
            self.alpha.put(wanted);
        } else {
            self.alpha.follow(wanted, dt);
        }
        let alpha = self.alpha.now.clamp(0.0, 1.0);
        unsafe {
            if alpha <= 0.02 {
                let _ = ShowWindow(self.window, SW_HIDE);
                return;
            }
        }
        let room = ROOM * scale;
        let [x, y, w, h] = self.sides.map(|s| s.now);
        let (w, h) = (w.max(4.0), h.max(4.0));
        let corner = ((x - room).floor(), (y - room).floor());
        // In steps, so that not every picture needs a new bitmap.
        let step = |v: f32| ((v + 2.0 * room + 2.0) / 32.0).ceil() as i32 * 32;
        let size = (step(w), step(h));
        if self.canvas.as_ref().is_none_or(|c| c.size != size) {
            self.canvas = Canvas::new(size).ok();
        }
        let Some(canvas) = &self.canvas else { return };
        let inside = (x - corner.0, y - corner.1, w, h);
        let beat = if calm { 0.0 } else { t };
        let drawn = artist
            .glow(canvas.dc, size, inside, scale, beat, alpha)
            .and_then(|()| canvas.show(self.window, (corner.0 as i32, corner.1 as i32), 255));
        if let Err(e) = drawn {
            eprintln!("buddy: glow: {}", e.message());
            return;
        }
        unsafe {
            if !IsWindowVisible(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
    }
}

impl Drop for Glow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}
