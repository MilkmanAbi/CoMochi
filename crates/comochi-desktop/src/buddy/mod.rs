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

mod brain;
mod canvas;
mod choices;
mod draw;
mod glow;
mod perch;
mod pose;
mod settings;
mod talk;
mod travel;
mod window;

use brain::Cue;
use canvas::Canvas;
use draw::{Artist, Bubble, Shown, BASE, BODY, BOTTOM, EDGE, LEFT, RIGHT, TAIL, TOP};
use pose::Mood;
use std::path::Path;

pub use brain::{into_view, window_called, At, Eyes, KEYS, TALK_KEYS};
pub use window::{assistants, call, hide, is_shown, resize, show, talk_to, welcome, width, SIZES};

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
/// `from`: where the bubble begins, from the middle of its feet.
fn arrange(k: f32, bubble: Option<(f32, f32, f32)>, room: (f32, f32), from: Option<f32>) -> Layout {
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
    let x = from.unwrap_or(-w / 2.0).min(room.1 - w).max(-room.0);
    // Its shadow, and opening a little too far, need room too.
    let edge = EDGE * scale;
    let (left, right) = (left.max(edge - x), right.max(x + w + edge));
    let above = above.max(head + h + edge);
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
        bubble: Option<(&Bubble, Shown)>,
    ) -> Result<&Canvas, String> {
        if self.canvas.as_ref().is_none_or(|c| c.size != layout.size) {
            self.canvas = Some(Canvas::new(layout.size).map_err(|e| e.message())?);
        }
        let canvas = self.canvas.as_ref().ok_or("no bitmap")?;
        let bubble = bubble
            .zip(layout.bubble)
            .map(|((b, shown), (x, y))| (b, x, y, shown));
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
        let layout = arrange(k, size, (600.0, 600.0), None);
        for frame in 0..(seconds * 10.0) as u32 {
            let t = from + frame as f32 / 10.0;
            let pose = pose::pose(mood, t, t, (0.0, 0.0), false);
            scene
                .paint(&pose, k, layout, bubble.as_ref().map(|b| (b, OPEN)))?
                .picture()
                .save(folder.join(format!("{name}-{frame:03}.png")))
                .map_err(|e| e.to_string())?;
        }
    }
    cards(&mut scene, folder)
}

const OPEN: Shown = Shown {
    size: 1.0,
    alpha: 1.0,
    hot: None,
    focus: None,
    down: false,
    beat: 0.0,
};

/// What it says while it helps.
fn cards(scene: &mut Scene, folder: &Path) -> Result<(), String> {
    let at = [400, 300, 200, 24];
    let (card, name) = (
        serde_json::json!({"r": 3, "kind": "own", "label": "Card number", "must": true, "at": at}),
        serde_json::json!({"r": 1, "kind": "text", "label": "Full name", "must": true, "at": at}),
    );
    let page = serde_json::json!({
        "title": "Garden Shop - Delivery", "says": ["We deliver in 3 to 5 days."],
        "ask": [name, card], "ends": [{"r": 9, "name": "Place order", "at": at}],
    });
    let mut full = page.clone();
    for n in 0..2 {
        full["ask"][n]["done"] = true.into();
    }
    // What it says first, to someone who has gone already.
    let (gone, did) = std::sync::mpsc::channel();
    drop(gone);
    let mut first = Cue::default();
    let some = brain::Ways {
        bigger: true,
        ..brain::Ways::default()
    };
    brain::meet(
        &mut |cue| first = cue,
        &did,
        some,
        &mut |_| {},
        &mut |_| {},
        &[],
        false,
    );
    let write = Cue {
        field: Some("Ann Tan".into()),
        picks: [brain::PUT, brain::SAY, brain::SKIP, brain::MYSELF]
            .map(String::from)
            .to_vec(),
        note: "Tell me here, and I'll put it in.".into(),
        ..brain::step(&page, &page["ask"][0], (0, 8))
    };
    full["ask"][0]["value"] = "Ann Tan".into();
    let shots: [(&str, Mood, Cue, f32); 8] = [
        ("meet", Mood::Hello, first, 0.6),
        ("write", Mood::Helping, write, 0.5),
        (
            "confirm",
            Mood::Helping,
            brain::confirm(&full, &full["ends"][0]),
            0.5,
        ),
        ("hello", Mood::Hello, brain::hello(&page), 0.6),
        ("about", Mood::Hello, brain::about(&page), 0.6),
        (
            "step",
            Mood::Helping,
            brain::step(&page, &page["ask"][0], (0, 8)),
            0.5,
        ),
        (
            "card",
            Mood::Helping,
            brain::step(&page, &page["ask"][1], (5, 8)),
            2.0,
        ),
        ("done", Mood::Cheering, brain::ending(&full), 0.7),
    ];
    for (name, mood, cue, t) in shots {
        let bubble = scene
            .artist
            .card(&cue, 1.5, 1.0, 1.0)
            .map_err(|e| e.message())?;
        let k = 180.0 / BODY;
        let layout = arrange(
            k,
            Some((bubble.width, bubble.height, 1.5)),
            (600.0, 600.0),
            None,
        );
        let focus = (name == "hello").then_some(0);
        let shown = Shown {
            focus,
            beat: t,
            ..OPEN
        };
        scene
            .paint(
                &pose::pose(mood, t, t, (0.0, 0.0), false),
                k,
                layout,
                Some((&bubble, shown)),
            )?
            .picture()
            .save(folder.join(format!("card-{name}.png")))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
