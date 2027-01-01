//! What an operating system backend provides for showing and telling things to
//! the person: overlays, magnification, colour filters, speech and sounds.
//! None of it touches the apps.

use crate::model::Rect;
use crate::notify::{Notice, Reply};
use crate::platform::{Point, WindowId};
use std::time::Instant;

/// One thing drawn over the screen. Rectangles are in screen pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// An outline around something.
    Outline { rect: Rect },
    /// An arrow pointing at something, from wherever there is room.
    Arrow { target: Rect },
    /// Everything but this is dimmed.
    Spotlight { rect: Rect },
    /// Everything but these is dimmed: less to look at.
    Focus { rects: Vec<Rect> },
    /// Words next to something.
    Caption { near: Rect, text: String },
    /// Plain words laid over something hard to understand, such as an error.
    Explain { over: Rect, text: String },
    /// A letter or two on a control.
    Tag { near: Rect, text: String },
    /// An area in nine parts, each with its key.
    Grid { area: Rect },
    /// The pointer resting: how far along, from 0 to 1.
    Rest { at: Point, progress: f32 },
}

/// A shape, and the window it belongs to: it moves with that window and hides
/// while the window is minimised or gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub shape: Shape,
    pub window: Option<WindowId>,
    /// The window's frame when the shape was placed.
    pub frame: Rect,
}

/// Full-screen colour filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colours {
    Normal,
    Invert,
    Grayscale,
    /// Stronger contrast.
    Contrast,
}

impl Colours {
    pub fn parse(text: &str) -> Option<Colours> {
        Some(match text {
            "normal" | "off" | "none" => Colours::Normal,
            "invert" | "inverted" => Colours::Invert,
            "grayscale" | "greyscale" | "gray" | "grey" => Colours::Grayscale,
            "contrast" => Colours::Contrast,
            _ => return None,
        })
    }
}

/// Sounds, each recognisable without looking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    /// Something to know.
    Info,
    /// Finished.
    Done,
    /// The person is needed.
    Attention,
    /// Something went wrong.
    Problem,
}

impl Chime {
    pub fn parse(text: &str) -> Option<Chime> {
        Some(match text {
            "info" | "progress" => Chime::Info,
            "done" | "success" => Chime::Done,
            "attention" | "ask" | "stuck" => Chime::Attention,
            "problem" | "error" => Chime::Problem,
            _ => return None,
        })
    }
}

pub trait Presenter {
    /// Replaces everything drawn with these overlays. Empty clears.
    fn draw(&mut self, overlays: &[Overlay]) -> Result<(), String>;
    /// Magnifies the whole screen, centred on a point. 1 is normal.
    fn zoom(&mut self, level: f64, centre: Option<Point>) -> Result<(), String>;
    fn colours(&mut self, colours: Colours) -> Result<(), String>;
    /// Says the text aloud, or hands it to the person's screen reader.
    fn speak(&mut self, text: &str) -> Result<(), String>;
    fn chime(&mut self, chime: Chime);
    /// Whether the person clicked inside `rect` since `since`.
    fn clicked_inside(&mut self, rect: Rect, since: Instant) -> bool;
    /// Undoes zoom, colours and overlays.
    fn reset(&mut self);
    /// Shows a card, or updates the card with the same id.
    fn notify(&mut self, notice: &Notice) -> Result<(), String>;
    /// Takes a card away.
    fn dismiss(&mut self, id: u64);
    /// What the person did with notifications since the last call.
    fn replies(&mut self) -> Vec<(u64, Reply)>;
    /// Why notifications will not pop up now (do not disturb and the like);
    /// they still reach the notification centre.
    fn quiet(&mut self) -> Option<String> {
        None
    }
    /// Shows a lens, or takes it away with `None`.
    fn lens(&mut self, _lens: Option<&Lens>) -> Result<(), String> {
        Err("unsupported: enlarging is not available here".into())
    }
    /// Shows the guide panel, or hides it with `None`.
    fn panel(&mut self, _panel: Option<&Panel>) -> Result<(), String> {
        Ok(())
    }
    /// Panel buttons pressed since the last call, by index.
    fn panel_presses(&mut self) -> Vec<usize> {
        Vec::new()
    }
    /// Where the panel is, while it shows.
    fn panel_rect(&mut self) -> Option<Rect> {
        None
    }
    /// Points the person asked about ("what's this?") since the last call.
    fn questions(&mut self) -> Vec<Point> {
        Vec::new()
    }
    /// Where the person last clicked, if since `since`.
    fn last_click(&mut self, _since: Instant) -> Option<Point> {
        None
    }
}

/// A live, enlarged view of part of the screen, beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Lens {
    /// What to enlarge, on screen; `None` follows keyboard focus.
    pub source: Option<Rect>,
    /// The window it belongs to: the lens follows it.
    pub window: Option<WindowId>,
    pub frame: Rect,
    pub factor: f64,
}

/// A small window beside a control: what to do, in large text, with buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// A short line above, such as "Step 2 of 4".
    pub heading: String,
    pub text: String,
    pub buttons: Vec<String>,
    /// The control it is about, on screen; the panel goes beside it.
    pub near: Option<Rect>,
}

impl Panel {
    /// Whether a screen reader should be told, given the panel showing now.
    /// Following a control that moved is not news; showing the same words
    /// again in the same place is the person asking to hear them.
    pub fn is_news(&self, showing: Option<&Panel>) -> bool {
        showing.is_none_or(|old| {
            old.heading != self.heading || old.text != self.text || old.near == self.near
        })
    }
}

/// For engines with nothing to show on, such as tests that do not care.
#[derive(Default)]
pub struct Silent;

impl Presenter for Silent {
    fn draw(&mut self, _: &[Overlay]) -> Result<(), String> {
        Ok(())
    }
    fn zoom(&mut self, _: f64, _: Option<Point>) -> Result<(), String> {
        Ok(())
    }
    fn colours(&mut self, _: Colours) -> Result<(), String> {
        Ok(())
    }
    fn speak(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn chime(&mut self, _: Chime) {}
    fn clicked_inside(&mut self, _: Rect, _: Instant) -> bool {
        false
    }
    fn reset(&mut self) {}
    fn notify(&mut self, _: &Notice) -> Result<(), String> {
        Ok(())
    }
    fn dismiss(&mut self, _: u64) {}
    fn replies(&mut self) -> Vec<(u64, Reply)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_that_only_moved_is_not_said_again() {
        let panel = |text: &str, x| Panel {
            heading: "Step 1 of 2".into(),
            text: text.into(),
            buttons: Vec::new(),
            near: Some(Rect {
                x,
                y: 0,
                w: 10,
                h: 10,
            }),
        };
        let shown = panel("Press Save", 0);
        assert!(shown.is_news(None), "the first time");
        assert!(panel("Not that one.", 0).is_news(Some(&shown)), "a note");
        assert!(panel("Press Save", 0).is_news(Some(&shown)), "asked again");
        assert!(!panel("Press Save", 50).is_news(Some(&shown)), "it moved");
    }
}
