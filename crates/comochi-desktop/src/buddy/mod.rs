//! The mochi that sits on the desktop, for people who want it. It shows what
//! CoMochi is doing, and a click brings up the tools that need no typing.
//!
//! | File | Its part |
//! |---|---|
//! | `pose.rs` | What it does at a moment: moods and movements |
//! | `draw.rs` | The drawing |
//! | `canvas.rs` | A see-through bitmap on a window |
//! | `window.rs` | The window: moving, clicking, and asking the daemon |
//! | `settings.rs` | What the person chose |

mod canvas;
mod draw;
mod pose;
mod settings;
mod window;

use canvas::Canvas;
use draw::{Artist, Bubble, BASE, BODY, BOTTOM, LEFT, RIGHT, TAIL, TOP};
use pose::Mood;
use std::path::Path;

pub use window::{assistants, hide, is_shown, resize, show, width, SIZES};

/// Whether the person has it on.
pub fn wanted(home: &Path) -> bool {
    settings::Settings::load(home).on
}

/// Everything needed for one picture.
struct Scene {
    canvas: Option<Canvas>,
    artist: Artist,
}

/// Where the parts go: the window's size, the mochi's base in it, and the
/// bubble's corner in it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    size: (i32, i32),
    base: (f32, f32),
    bubble: Option<(f32, f32)>,
}

/// `k` is pixels per unit of the artwork. `room` is how far the bubble may reach
/// left and right of the base before it leaves the screen.
fn arrange(k: f32, bubble: Option<(f32, f32, f32)>, room: (f32, f32)) -> Layout {
    let (left, right) = ((BASE.0 - LEFT) * k, (RIGHT - BASE.0) * k);
    let (above, below) = ((BASE.1 - TOP) * k, (BOTTOM - BASE.1) * k);
    let Some((w, h, scale)) = bubble else {
        return Layout {
            size: ((left + right).ceil() as i32, (above + below).ceil() as i32),
            base: (left, above),
            bubble: None,
        };
    };
    // Just over its head: hops go behind the bubble.
    let head = (BASE.1 - 300.0) * k + TAIL * scale;
    let x = (-w / 2.0).min(room.1 - w).max(-room.0);
    let (left, right) = (left.max(-x), right.max(x + w));
    let above = above.max(head + h);
    Layout {
        size: ((left + right).ceil() as i32, (above + below).ceil() as i32),
        base: (left, above),
        bubble: Some((left + x, above - head - h)),
    }
}

impl Scene {
    fn new() -> Result<Scene, String> {
        Ok(Scene {
            canvas: None,
            artist: Artist::new().map_err(|e| e.message())?,
        })
    }

    fn paint(
        &mut self,
        pose: &pose::Pose,
        k: f32,
        layout: Layout,
        bubble: Option<&Bubble>,
    ) -> Result<&Canvas, String> {
        if self.canvas.as_ref().is_none_or(|c| c.size != layout.size) {
            self.canvas = Some(Canvas::new(layout.size).map_err(|e| e.message())?);
        }
        let canvas = self.canvas.as_ref().ok_or("no bitmap")?;
        let bubble = bubble.zip(layout.bubble).map(|(b, (x, y))| (b, x, y));
        self.artist
            .paint(canvas.dc, layout.size, pose, layout.base, k, bubble)
            .map_err(|e| e.message())?;
        Ok(canvas)
    }
}

/// Every mood as pictures in a folder, for the documents and for looking at a
/// change: `comochi-desktop buddy --pictures <folder>`.
pub fn pictures(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut scene = Scene::new()?;
    let k = 300.0 / BODY;
    let shots: [(&str, Mood, f32, f32, Option<&str>); 10] = [
        ("idle", Mood::Idle, 0.0, 8.0, None),
        ("asleep", Mood::Asleep, 0.0, 5.0, None),
        ("happy", Mood::Happy, 0.0, 2.0, None),
        ("held", Mood::Held, 0.0, 2.0, None),
        (
            "working",
            Mood::Working,
            0.0,
            3.8,
            Some("An agent is working."),
        ),
        (
            "listening",
            Mood::Listening,
            0.0,
            2.0,
            Some("Listening\u{2026}"),
        ),
        (
            "thinking",
            Mood::Thinking,
            0.0,
            2.0,
            Some("Asking: what is this window for"),
        ),
        (
            "asking",
            Mood::Asking,
            0.0,
            1.8,
            Some("There is a question for you."),
        ),
        (
            "stopped",
            Mood::Stopped,
            0.0,
            3.4,
            Some("The agent has stopped. Click me to let it go on."),
        ),
        ("idle-acts", Mood::Idle, 14.0, 84.0, None),
    ];
    for (name, mood, from, seconds, words) in shots {
        let bubble = words
            .map(|w| scene.artist.bubble(w, 1.5, 1.0))
            .transpose()
            .map_err(|e| e.message())?;
        let size = bubble.as_ref().map(|b| (b.width, b.height, 1.5));
        let layout = arrange(k, size, (400.0, 400.0));
        for frame in 0..(seconds * 10.0) as u32 {
            let t = from + frame as f32 / 10.0;
            let pose = pose::pose(mood, t, t, (0.0, 0.0), false);
            scene
                .paint(&pose, k, layout, bubble.as_ref())?
                .picture()
                .save(folder.join(format!("{name}-{frame:03}.png")))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
