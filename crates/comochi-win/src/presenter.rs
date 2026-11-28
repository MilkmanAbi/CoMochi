//! The engine's `Presenter` on Windows: each method only connects to the module
//! that does the work.

use crate::magnify::Magnifier;
use crate::speech::Voice;
use crate::{input, overlay, sound};
use comochi_core::platform::Point;
use comochi_core::present::{Chime, Colours, Overlay, Presenter};
use comochi_core::Rect;
use std::time::Instant;

#[derive(Default)]
pub struct WindowsPresenter {
    magnifier: Magnifier,
    voice: Voice,
    drawn: bool,
}

impl WindowsPresenter {
    pub fn new() -> Self {
        WindowsPresenter::default()
    }
}

impl Presenter for WindowsPresenter {
    fn draw(&mut self, overlays: &[Overlay]) -> Result<(), String> {
        overlay::show(overlays, 1.0)?;
        self.drawn = !overlays.is_empty();
        Ok(())
    }
    fn zoom(&mut self, level: f64, centre: Option<Point>) -> Result<(), String> {
        self.magnifier.zoom(level, centre)
    }
    fn colours(&mut self, colours: Colours) -> Result<(), String> {
        self.magnifier.colours(colours)
    }
    fn speak(&mut self, text: &str) -> Result<(), String> {
        self.voice.say(text)
    }
    fn chime(&mut self, chime: Chime) {
        sound::play(chime);
    }
    fn clicked_inside(&mut self, rect: Rect, since: Instant) -> bool {
        input::start();
        input::clicked_since(since.elapsed()).is_some_and(|p| {
            p.x >= rect.x && p.y >= rect.y && p.x < rect.x + rect.w && p.y < rect.y + rect.h
        })
    }
    fn reset(&mut self) {
        if self.drawn {
            let _ = overlay::show(&[], 1.0);
            self.drawn = false;
        }
        self.magnifier.reset();
        self.voice.hush();
    }
}
