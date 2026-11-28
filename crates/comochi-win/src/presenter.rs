//! The engine's `Presenter` on Windows: each method only connects to the module
//! that does the work.

use crate::magnify::Magnifier;
use crate::speech::Voice;
use crate::{input, notice, overlay, sound};
use comochi_core::notify::{Kind, Notice, Reply};
use comochi_core::platform::Point;
use comochi_core::present::{Chime, Colours, Overlay, Presenter};
use comochi_core::Rect;
use std::collections::HashSet;
use std::time::Instant;

#[derive(Default)]
pub struct WindowsPresenter {
    magnifier: Magnifier,
    voice: Voice,
    drawn: bool,
    /// Cards already shown, so updating one does not chime again.
    shown: HashSet<u64>,
}

impl WindowsPresenter {
    pub fn new() -> Self {
        WindowsPresenter::default()
    }
}

impl Presenter for WindowsPresenter {
    fn draw(&mut self, overlays: &[Overlay]) -> Result<(), String> {
        overlay::show(overlays, overlay::text_scale())?;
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
    fn notify(&mut self, card: &Notice) -> Result<(), String> {
        let fresh = self.shown.insert(card.id);
        if fresh && card.sound {
            sound::play(match card.kind {
                Kind::Info | Kind::Progress => Chime::Info,
                Kind::Done => Chime::Done,
                Kind::Stuck | Kind::Attention | Kind::Ask => Chime::Attention,
            });
        }
        if fresh && card.speak {
            let _ = self
                .voice
                .say(&format!("{}. {}", card.kind.title(), card.text));
        }
        notice::show(card)
    }
    fn dismiss(&mut self, id: u64) {
        notice::dismiss(id);
    }
    fn replies(&mut self) -> Vec<(u64, Reply)> {
        notice::replies()
    }
}
