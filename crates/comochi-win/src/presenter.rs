//! The engine's `Presenter` on Windows: each method only connects to the module
//! that does the work.

use crate::magnify::Magnifier;
use crate::speech::Voice;
use crate::{input, overlay, sound, toast};
use comochi_core::notify::{Notice, Reply};
use comochi_core::platform::Point;
use comochi_core::present::{Chime, Colours, Lens, Overlay, Panel, Presenter};
use comochi_core::Rect;
use std::collections::HashSet;
use std::path::Path;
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
    /// Registers CoMochi's notifications for this data folder; the stop
    /// shortcut works from then on.
    pub fn new(home: &Path) -> Self {
        toast::start(home);
        WindowsPresenter {
            voice: Voice::new(home.join(comochi_core::access::FILE)),
            ..WindowsPresenter::default()
        }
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
        // The guide panel has already given these words to the screen reader.
        if crate::speech::screen_reader() && crate::panel::just_said(text) {
            return Ok(());
        }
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
        crate::panel::hide();
        toast::stop();
    }
    fn notify(&mut self, card: &Notice) -> Result<(), String> {
        // Windows plays the notification sound, unless the person muted it.
        toast::show(card)?;
        let fresh = self.shown.insert(card.id);
        if fresh && card.speak {
            let _ = self
                .voice
                .say(&format!("{}. {}", card.kind.title(), card.text));
        }
        Ok(())
    }
    fn dismiss(&mut self, id: u64) {
        toast::dismiss(id);
    }
    fn replies(&mut self) -> Vec<(u64, Reply)> {
        toast::replies()
    }
    fn quiet(&mut self) -> Option<String> {
        toast::quiet().map(str::to_string)
    }
    fn lens(&mut self, lens: Option<&Lens>) -> Result<(), String> {
        self.magnifier.lens(lens.cloned())
    }
    fn panel(&mut self, panel: Option<&Panel>) -> Result<(), String> {
        match panel {
            Some(p) => crate::panel::show(p),
            None => {
                crate::panel::hide();
                Ok(())
            }
        }
    }
    fn panel_presses(&mut self) -> Vec<usize> {
        crate::panel::presses()
    }
    fn panel_rect(&mut self) -> Option<Rect> {
        crate::panel::rect()
    }
    fn questions(&mut self) -> Vec<Point> {
        toast::questions()
    }
    fn last_click(&mut self, since: Instant) -> Option<Point> {
        input::start();
        input::clicked_since(since.elapsed()).map(|p| (p.x, p.y))
    }
}
