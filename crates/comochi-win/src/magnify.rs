//! Full-screen magnification and colour filters, through the Windows
//! Magnification API. Both end with the process, so a crash never leaves the
//! screen zoomed or tinted.

use crate::process;
use comochi_core::platform::Point;
use comochi_core::present::Colours;
use windows::Win32::UI::Magnification::{
    MagGetFullscreenColorEffect, MagInitialize, MagSetFullscreenColorEffect,
    MagSetFullscreenTransform, MagUninitialize, MAGCOLOREFFECT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

#[derive(Default)]
pub struct Magnifier {
    started: bool,
    zoomed: bool,
    tinted: bool,
}

fn running(name: &str) -> bool {
    process::running(name)
}

impl Magnifier {
    fn start(&mut self) -> Result<(), String> {
        if !self.started {
            if !unsafe { MagInitialize() }.as_bool() {
                return Err("Windows would not start magnification".into());
            }
            self.started = true;
        }
        Ok(())
    }

    fn stop_if_idle(&mut self) {
        if self.started && !self.zoomed && !self.tinted {
            unsafe {
                let _ = MagUninitialize();
            }
            self.started = false;
        }
    }

    pub fn zoom(&mut self, level: f64, centre: Option<Point>) -> Result<(), String> {
        if level > 1.0 && running("magnify.exe") {
            return Err(
                "conflict: Windows Magnifier is already on; use it, or close it first".into(),
            );
        }
        self.start()?;
        let (width, height) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let level = level.max(1.0);
        let (view_w, view_h) = (width as f64 / level, height as f64 / level);
        let (cx, cy) = centre.unwrap_or((width / 2, height / 2));
        let x = (cx as f64 - view_w / 2.0).clamp(0.0, width as f64 - view_w);
        let y = (cy as f64 - view_h / 2.0).clamp(0.0, height as f64 - view_h);
        if !unsafe { MagSetFullscreenTransform(level as f32, x as i32, y as i32) }.as_bool() {
            return Err("Windows would not zoom the screen".into());
        }
        self.zoomed = level > 1.0;
        self.stop_if_idle();
        Ok(())
    }

    /// Whether some other program has the screen colours changed.
    fn someone_else_tints(&self) -> bool {
        if self.tinted {
            return false;
        }
        let mut now = MAGCOLOREFFECT::default();
        if !unsafe { MagGetFullscreenColorEffect(&mut now) }.as_bool() {
            return false;
        }
        (0..25).any(|i| {
            let identity = if i % 6 == 0 { 1.0 } else { 0.0 };
            (now.transform[i] - identity).abs() > 1e-3
        })
    }

    pub fn colours(&mut self, colours: Colours) -> Result<(), String> {
        self.start()?;
        if colours != Colours::Normal && self.someone_else_tints() {
            self.stop_if_idle();
            let who = if running("backdrop.exe") {
                "Backdrop's colour filter is on"
            } else {
                "another program already changes the screen colours"
            };
            return Err(format!("conflict: {who}; turn it off first"));
        }
        let mut effect = MAGCOLOREFFECT::default();
        let m = &mut effect.transform;
        // Row = input channel, column = output channel, row 4 = offset.
        let set = |m: &mut [f32; 25], row: usize, column: usize, v: f32| m[row * 5 + column] = v;
        match colours {
            Colours::Normal => (0..5).for_each(|i| set(m, i, i, 1.0)),
            Colours::Invert => {
                for i in 0..3 {
                    set(m, i, i, -1.0);
                    set(m, 4, i, 1.0);
                }
                set(m, 3, 3, 1.0);
                set(m, 4, 4, 1.0);
            }
            Colours::Grayscale => {
                for (row, weight) in [0.299, 0.587, 0.114].into_iter().enumerate() {
                    (0..3).for_each(|column| set(m, row, column, weight));
                }
                set(m, 3, 3, 1.0);
                set(m, 4, 4, 1.0);
            }
            Colours::Contrast => {
                for i in 0..3 {
                    set(m, i, i, 1.5);
                    set(m, 4, i, -0.25);
                }
                set(m, 3, 3, 1.0);
                set(m, 4, 4, 1.0);
            }
        }
        if !unsafe { MagSetFullscreenColorEffect(&effect) }.as_bool() {
            return Err("Windows would not change the screen colours".into());
        }
        self.tinted = colours != Colours::Normal;
        self.stop_if_idle();
        Ok(())
    }

    pub fn reset(&mut self) {
        if self.zoomed {
            let _ = self.zoom(1.0, None);
        }
        if self.tinted {
            let _ = self.colours(Colours::Normal);
        }
        self.zoomed = false;
        self.tinted = false;
        self.stop_if_idle();
    }
}
