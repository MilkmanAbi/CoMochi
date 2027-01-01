//! `guide`: walks the person through a procedure they do themselves. The
//! agent gives all the steps once; CoMochi shows each beside its control,
//! waits for the person to do it, moves on, and helps them back when they
//! lose track, without calling the agent at every step.

use super::{Call, Engine, Reply};
use crate::find::{self, Match};
use crate::guide::{Aim, Done, GuideStep, MAX_STEPS};
use crate::model::{Flags, Rect};
use crate::picture::Picture;
use crate::platform::{Point, WindowId};
use crate::policy::Tier;
use crate::present::{Overlay, Panel, Shape};
use crate::render::clean;
use crate::steps::whole;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// How often a running guide looks at what the person did.
pub(super) const FAST: Duration = Duration::from_millis(100);
/// How often the control's place is checked, so the marks follow it.
const FOLLOW: Duration = Duration::from_millis(500);
/// How often the window is read for steps done by typing or by a change.
const READ: Duration = Duration::from_secs(1);
/// The step is said again once after this long.
const REMIND: Duration = Duration::from_secs(30);
/// A step CoMochi does itself is shown this long first, so it can be followed
/// and stopped.
const SHOWS: Duration = Duration::from_millis(2500);
/// How often a step that is waiting for the person's yes is tried again.
const RETRY: Duration = Duration::from_secs(1);
/// A control CoMochi should press but cannot find is left to the person.
const GIVES_UP: Duration = Duration::from_secs(12);
/// The "all done" panel stays this long.
const LINGER: Duration = Duration::from_secs(8);
/// Longest one `guide` call waits for news.
const MAX_WAIT: u64 = 20;
/// The guide's marks, apart from any agent's.
const MARKS: &str = "comochi-guide";
const AROUND_PIXEL: i32 = 14;

#[derive(Clone, Debug, PartialEq)]
enum Status {
    Running,
    Done,
    Stopped(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Again,
    DoIt,
    Lost,
    Next,
    Stop,
    Close,
}

impl Button {
    fn label(self) -> &'static str {
        match self {
            Button::Again => "Show me again",
            Button::DoIt => "Do it for me",
            Button::Lost => "I'm lost",
            Button::Next => "Done, next",
            Button::Stop => "Stop",
            Button::Close => "Close",
        }
    }
}

pub(super) struct Guide {
    id: u64,
    call: Call,
    number: u64,
    window: WindowId,
    steps: Vec<GuideStep>,
    title: Option<String>,
    speak: bool,
    focus: bool,
    /// CoMochi does this many steps from the start itself; the person does the
    /// rest.
    auto: usize,
    /// No agent is there to be told that the person is lost.
    alone: bool,
    /// What to say at the end.
    end: String,
    index: usize,
    status: Status,
    /// CoMochi is doing this step, and when it tries next.
    doing: Option<Instant>,
    /// The person pressed "I'm lost" and the agent has not heard yet.
    lost: bool,
    wrong: u32,
    started: Instant,
    checked: Instant,
    followed: Instant,
    read: Instant,
    reminded: bool,
    away: bool,
    ended: Option<Instant>,
    /// The step's control: its ref, live handle and place.
    target: Option<u32>,
    handle: Option<u32>,
    rect: Option<Rect>,
    start_value: Option<String>,
    /// Its states when the step began.
    start_flags: Option<Flags>,
    password: bool,
    /// A word for the person shown instead of the step for a moment.
    note: Option<String>,
    buttons: Vec<Button>,
}

fn inside(r: Rect, (x, y): Point) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

impl Engine {
    /// Whether a guide needs the fast tick.
    pub fn guide_running(&self) -> bool {
        self.guide.as_ref().is_some_and(|g| {
            g.status == Status::Running || g.ended.is_some_and(|t| t.elapsed() < LINGER)
        })
    }

    /// Moves a running guide along. Call often while `guide_running`, and
    /// from anything that waits.
    pub fn drive_guide(&mut self) {
        let Some(mut g) = self.guide.take() else {
            return;
        };
        self.advance_guide(&mut g);
        self.guide = Some(g);
    }

    /// Takes down a departed session's guide.
    pub(super) fn drop_guide_of(&mut self, session: &str) {
        if let Some(mut g) = self.guide.take() {
            if g.call.session == session && g.status == Status::Running {
                self.end_guide(&mut g, Status::Stopped("the agent went away".into()));
            }
            self.guide = Some(g);
        }
    }

    fn locate(&mut self, g: &mut Guide) -> Result<Rect, String> {
        let step = &g.steps[g.index];
        let session = g.call.session.clone();
        g.target = None;
        g.handle = None;
        g.password = false;
        let rect = match &step.aim {
            Aim::Window => self
                .platform
                .window(g.window)
                .map(|w| w.rect)
                .ok_or("the window closed")?,
            Aim::Pixel(x, y) => {
                let (origin, scale) = self
                    .session(&session)
                    .views
                    .get(&g.number)
                    .and_then(|v| v.picture)
                    .ok_or("call look before pixel targets")?;
                let (sx, sy) = Picture::to_screen(origin, scale, *x, *y);
                Rect {
                    x: sx - AROUND_PIXEL,
                    y: sy - AROUND_PIXEL,
                    w: AROUND_PIXEL * 2,
                    h: AROUND_PIXEL * 2,
                }
            }
            aim => {
                self.refresh(&session, g.number, g.window)?;
                let memory = &self.session(&session).memory;
                let r = match aim {
                    Aim::Find(f) => find::resolve(memory.lines(g.number), f, Match::Whole)?,
                    Aim::Ref(r) => *r,
                    _ => unreachable!("handled above"),
                };
                let line = memory
                    .line(g.number, r)
                    .ok_or_else(|| format!("stale: ref {r} is not there"))?;
                g.target = Some(r);
                g.handle = line.node.handle;
                g.password = line.node.flags.has(Flags::PASSWORD);
                g.start_value = line.node.value.clone();
                g.start_flags.get_or_insert(line.node.flags);
                let fallback = line.node.rect;
                g.handle
                    .and_then(|h| {
                        self.session(&session)
                            .views
                            .get(&g.number)
                            .and_then(|v| v.elements.as_deref())
                            .and_then(|e| e.reveal(h))
                    })
                    .or(Some(fallback))
                    .filter(|r| !r.is_empty())
                    .ok_or("that control is not on screen")?
            }
        };
        g.rect = Some(rect);
        Ok(rect)
    }

    fn draw_guide(&mut self, g: &mut Guide, say_it: bool) {
        let Some(rect) = g.rect else {
            return;
        };
        let frame = self
            .platform
            .window(g.window)
            .map(|w| w.rect)
            .unwrap_or_default();
        let on = |shape| Overlay {
            shape,
            window: Some(g.window),
            frame,
        };
        let step = &g.steps[g.index];
        let mut marks = vec![on(Shape::Outline { rect })];
        if step.aim != Aim::Window {
            marks.push(on(Shape::Arrow { target: rect }));
        }
        if g.focus && step.aim != Aim::Window {
            marks.insert(0, on(Shape::Spotlight { rect }));
        }
        self.overlays.insert(MARKS.into(), marks);
        if let Err(e) = self.redraw() {
            eprintln!("comochi: could not draw the guide: {e}");
        }
        let mine = g.index < g.auto;
        g.buttons = match step.done {
            _ if mine => vec![],
            // Typing and the like, when the guide says how.
            Done::Next if !step.does.is_empty() => {
                vec![Button::Next, Button::Again, Button::DoIt, Button::Lost]
            }
            _ if !step.does.is_empty() => vec![Button::Again, Button::DoIt, Button::Lost],
            Done::Next => vec![Button::Next, Button::Again, Button::Lost],
            Done::Typed if g.password => vec![Button::Next, Button::Again, Button::Lost],
            Done::Typed => vec![Button::Again, Button::Lost],
            // Next, because not every press made with the keyboard shows.
            _ => vec![Button::Again, Button::DoIt, Button::Lost, Button::Next],
        };
        g.buttons.retain(|b| !(g.alone && *b == Button::Lost));
        g.buttons.push(Button::Stop);
        let heading = match &g.title {
            Some(t) => format!(
                "CoMochi \u{00B7} {t} \u{00B7} Step {} of {}",
                g.index + 1,
                g.steps.len()
            ),
            None => format!("CoMochi \u{00B7} Step {} of {}", g.index + 1, g.steps.len()),
        };
        let text = g.note.clone().unwrap_or_else(|| {
            if mine {
                format!("I am doing this one: {}", step.say)
            } else {
                step.say.clone()
            }
        });
        let panel = Panel {
            heading,
            text: text.clone(),
            buttons: g.buttons.iter().map(|b| b.label().to_string()).collect(),
            near: (step.aim != Aim::Window).then_some(rect),
        };
        if let Err(e) = self.presenter.panel(Some(&panel)) {
            eprintln!("comochi: could not show the guide: {e}");
        }
        if self.zoom.0 > 1.0 {
            let centre = rect.center();
            let _ = self.presenter.zoom(self.zoom.0, Some(centre));
        }
        if say_it && g.speak {
            let _ = self.presenter.speak(&text);
        }
    }

    fn show_guide_step(&mut self, g: &mut Guide) {
        g.started = Instant::now();
        g.checked = g.started;
        g.read = g.started;
        g.followed = g.started;
        g.reminded = false;
        g.wrong = 0;
        g.note = None;
        g.start_flags = None;
        g.doing = (g.index < g.auto).then(|| g.started + SHOWS);
        match self.locate(g) {
            Ok(_) => self.draw_guide(g, true),
            Err(why) => {
                // The control is not there (yet): say so, keep looking.
                g.rect = self.platform.window(g.window).map(|w| w.rect);
                g.note = Some(format!(
                    "{} (I can't find it on screen yet.)",
                    g.steps[g.index].say
                ));
                eprintln!("comochi: guide step {}: {why}", g.index + 1);
                self.draw_guide(g, true);
            }
        }
    }

    fn end_guide(&mut self, g: &mut Guide, status: Status) {
        g.status = status;
        g.ended = Some(Instant::now());
        self.overlays.remove(MARKS);
        let _ = self.redraw();
        if g.status == Status::Done {
            let panel = Panel {
                heading: "CoMochi".into(),
                text: g.end.clone(),
                buttons: vec![Button::Close.label().into()],
                near: None,
            };
            g.buttons = vec![Button::Close];
            let _ = self.presenter.panel(Some(&panel));
            if g.speak {
                let _ = self.presenter.speak(&g.end);
            }
        } else {
            let _ = self.presenter.panel(None);
        }
    }

    fn next_guide_step(&mut self, g: &mut Guide) {
        g.index += 1;
        if g.index >= g.steps.len() {
            g.index = g.steps.len() - 1;
            self.end_guide(g, Status::Done);
        } else {
            self.show_guide_step(g);
        }
    }

    /// "Do it for me": the step's click, under the same rules as `act`.
    fn do_guide_step(&mut self, g: &mut Guide) {
        g.doing = None;
        let does = g.steps[g.index].does.clone();
        match (&g.steps[g.index].done, g.target) {
            (Done::Next, _) if does.is_empty() => return self.next_guide_step(g),
            (Done::Typed, _) if does.is_empty() => {
                g.note = Some("This step needs you to type, so I can't do it for you.".into());
            }
            (_, None) if does.is_empty() => {
                g.note = Some("I can't press that one for you.".into());
            }
            (_, target) => {
                // By name when the step has one: acting by name needs no read
                // by the agent first.
                let target = match &g.steps[g.index].aim {
                    Aim::Find(f) => f.text.clone(),
                    _ => target.unwrap_or_default().to_string(),
                };
                let steps = if does.is_empty() {
                    vec![json!(format!("click {target}"))]
                } else {
                    does
                };
                let params = json!({"w": g.number, "steps": steps, "obs": "none"});
                // Stop and the rest go on working while a question is open.
                self.approvals.brief = true;
                let done = self.act(&g.call, &params);
                self.approvals.brief = false;
                let done = done.and_then(|reply| {
                    if reply.ok {
                        return Ok(());
                    }
                    Err(reply
                        .content
                        .iter()
                        .filter_map(|c| match c {
                            comochi_proto::Content::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect())
                });
                match done {
                    Ok(()) => return self.next_guide_step(g),
                    // The question is on screen; the press waits for the answer.
                    Err(why) if why.contains("waiting: ") => {
                        g.doing = Some(Instant::now() + RETRY);
                        let note = "Please answer the question on the screen first.";
                        if g.note.as_deref() == Some(note) {
                            return;
                        }
                        g.note = Some(note.into());
                    }
                    Err(why) if why.contains("denied: ") => {
                        return self.end_guide(g, Status::Stopped("the user said no".into()));
                    }
                    Err(why) => {
                        eprintln!("comochi: guide step {}: {}", g.index + 1, clean(&why, 200));
                        g.note =
                            Some("I couldn't do this one. You can do it, or press Stop.".into());
                    }
                }
            }
        }
        self.draw_guide(g, true);
    }

    /// Whether the step's control was pressed some other way than with the
    /// mouse: with the keyboard, a switch or a screen reader. Those leave no
    /// click, so this goes by what a press does to the control.
    fn pressed_without_mouse(&mut self, g: &mut Guide, now: Instant) -> bool {
        if now.duration_since(g.read) < READ {
            return false;
        }
        g.read = now;
        let Some(before) = g.start_flags else {
            return false;
        };
        // One who clicks is judged by the click.
        if self.presenter.last_click(g.started).is_some() {
            return false;
        }
        let session = g.call.session.clone();
        if self.refresh(&session, g.number, g.window).is_err() {
            return false;
        }
        let memory = &self.session(&session).memory;
        let find = |aim: &Aim| match aim {
            Aim::Find(f) => find::resolve(memory.lines(g.number), f, Match::Whole).ok(),
            Aim::Ref(r) => Some(*r),
            _ => None,
        };
        let line = find(&g.steps[g.index].aim).and_then(|r| memory.line(g.number, r));
        if let Some(line) = line {
            let now = line.node.flags;
            let turned = [
                Flags::SELECTED,
                Flags::CHECKED,
                Flags::UNCHECKED,
                Flags::EXPANDED,
                Flags::COLLAPSED,
            ];
            return turned.iter().any(|f| now.has(*f) != before.has(*f))
                || (now.has(Flags::DISABLED) && !before.has(Flags::DISABLED));
        }
        // It went: pressed, unless it was only scrolled away. Then the next
        // step's control would not be there either.
        g.steps.get(g.index + 1).is_none_or(|next| match &next.aim {
            aim @ Aim::Find(_) => find(aim).is_some(),
            _ => true,
        })
    }

    fn advance_guide(&mut self, g: &mut Guide) {
        if g.status != Status::Running {
            // The closing panel goes after a while, or on Close.
            let closing = g.ended.is_some()
                && (g.ended.is_some_and(|t| t.elapsed() >= LINGER)
                    || self.presenter.panel_presses().contains(&0));
            if closing {
                let _ = self.presenter.panel(None);
                g.ended = None;
            }
            return;
        }
        if self.stopped {
            return self.end_guide(g, Status::Stopped("the user stopped it".into()));
        }
        let Some(window) = self.platform.window(g.window) else {
            return self.end_guide(g, Status::Stopped("the window closed".into()));
        };
        for press in self.presenter.panel_presses() {
            match g.buttons.get(press) {
                Some(Button::Again) => {
                    g.note = None;
                    if self.locate(g).is_ok() {
                        self.draw_guide(g, true);
                    }
                }
                Some(Button::DoIt) => return self.do_guide_step(g),
                Some(Button::Next) => return self.next_guide_step(g),
                Some(Button::Stop) => {
                    let _ = self.presenter.speak("");
                    return self.end_guide(g, Status::Stopped("the user stopped it".into()));
                }
                Some(Button::Lost) => {
                    g.lost = true;
                    g.note = Some(format!(
                        "Your assistant has been told. Take your time. {}",
                        g.steps[g.index].say
                    ));
                    self.draw_guide(g, true);
                }
                _ => {}
            }
        }
        let now = Instant::now();
        if g.doing.is_some_and(|t| now >= t) {
            let there = g.target.is_some() || g.steps[g.index].aim == Aim::Window;
            if there || self.locate(g).is_ok() {
                self.do_guide_step(g);
                // Not done and not waiting for an answer: the person takes over.
                if g.status == Status::Running && g.doing.is_none() && g.note.is_some() {
                    g.auto = 0;
                    self.draw_guide(g, false);
                }
                return;
            }
            if g.started.elapsed() >= GIVES_UP {
                g.doing = None;
                g.auto = 0;
                self.draw_guide(g, false);
            }
        }
        let step = g.steps[g.index].clone();
        // Done yet?
        let done = match &step.done {
            Done::Click => {
                let hit = g
                    .rect
                    .is_some_and(|r| self.presenter.clicked_inside(r, g.started));
                if !hit {
                    // A click elsewhere in the window: a gentle word.
                    let panel = self.presenter.panel_rect();
                    if let Some(at) = self.presenter.last_click(g.checked) {
                        let mine = panel.is_some_and(|p| inside(p, at));
                        let target = g.rect.is_some_and(|r| inside(r, at));
                        if inside(window.rect, at) && !mine && !target {
                            g.wrong += 1;
                            g.note = Some(format!(
                                "Not that one. {} It has the arrow pointing to it.",
                                step.say
                            ));
                            self.draw_guide(g, true);
                        }
                    }
                }
                g.checked = now;
                hit || self.pressed_without_mouse(g, now)
            }
            Done::Next => false,
            _ if now.duration_since(g.read) < READ => false,
            Done::Typed => {
                g.read = now;
                let session = g.call.session.clone();
                self.refresh(&session, g.number, g.window).is_ok()
                    && g.target.is_some_and(|r| {
                        self.session(&session)
                            .memory
                            .line(g.number, r)
                            .and_then(|l| l.node.value.clone())
                            .is_some_and(|v| {
                                !v.trim().is_empty() && Some(&v) != g.start_value.as_ref()
                            })
                    })
            }
            Done::Text(text) => {
                g.read = now;
                let session = g.call.session.clone();
                self.refresh(&session, g.number, g.window).is_ok()
                    && self.session(&session).memory.contains_text(g.number, text)
            }
            Done::Gone => {
                g.read = now;
                let session = g.call.session.clone();
                self.refresh(&session, g.number, g.window).is_ok()
                    && match &step.aim {
                        Aim::Find(f) => find::resolve(
                            self.session(&session).memory.lines(g.number),
                            f,
                            Match::Whole,
                        )
                        .is_err(),
                        Aim::Ref(r) => self.session(&session).memory.line(g.number, *r).is_none(),
                        _ => false,
                    }
            }
        };
        if done {
            return self.next_guide_step(g);
        }
        // Follow the control as it moves.
        if now.duration_since(g.followed) >= FOLLOW {
            g.followed = now;
            let live = g.handle.and_then(|h| {
                self.session(&g.call.session)
                    .views
                    .get(&g.number)
                    .and_then(|v| v.elements.as_deref())
                    .and_then(|e| e.reveal(h))
            });
            match live {
                Some(r) if Some(r) != g.rect => {
                    g.rect = Some(r);
                    self.draw_guide(g, false);
                }
                None if g.target.is_some() || g.note.is_some() => {
                    // Gone from view, or not found yet: look again.
                    if self.locate(g).is_ok() {
                        if g.note
                            .as_deref()
                            .is_some_and(|n| n.ends_with("on screen yet.)"))
                        {
                            g.note = None;
                        }
                        self.draw_guide(g, false);
                    }
                }
                _ => {}
            }
        }
        // Lost track: the window was left, and now it is back.
        let front = self.platform.foreground();
        let here = front == g.window || self.platform.popups(g.window).contains(&front);
        if !here {
            g.away = true;
        } else if g.away {
            g.away = false;
            self.draw_guide(g, true);
        }
        if !g.reminded && g.started.elapsed() >= REMIND {
            g.reminded = true;
            if g.speak {
                let _ = self.presenter.speak(&step.say);
            }
        }
    }

    fn guide_status(&self, g: &Guide) -> String {
        let n = g.steps.len();
        match &g.status {
            Status::Running => {
                let mut text = format!(
                    "g{} step {}/{n} waiting: \"{}\"",
                    g.id,
                    g.index + 1,
                    clean(&g.steps[g.index].say, 60)
                );
                if g.lost {
                    text.push_str(" - the user pressed I'm lost: help them");
                }
                if g.wrong > 0 {
                    text.push_str(&format!(" ({} clicks elsewhere)", g.wrong));
                }
                text
            }
            Status::Done => format!("g{} done: the user finished all {n} steps", g.id),
            Status::Stopped(why) => format!("g{} stopped at step {}: {why}", g.id, g.index + 1),
        }
    }

    pub(super) fn guide(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        self.collect_replies();
        if self.mode() == comochi_proto::Mode::Separate {
            return Err(
                "guide works on the user's own desktop; it is not available in separate mode"
                    .into(),
            );
        }
        if let Some(steps) = params["steps"].as_array() {
            return self.start_guide(call, params, steps);
        }
        let Some(mut g) = self.guide.take() else {
            return Err("no guide; start one with steps".into());
        };
        if whole(&params["id"]).is_some_and(|id| id != g.id) {
            self.guide = Some(g);
            return Err("that guide has ended; a newer one is running".into());
        }
        if super::flag(&params["stop"]).unwrap_or(false) && g.status == Status::Running {
            self.end_guide(&mut g, Status::Stopped("you stopped it".into()));
        }
        // Wait for news: the next step, the end, or "I'm lost".
        let wait = Duration::from_secs(whole(&params["wait"]).unwrap_or(0).min(MAX_WAIT));
        let start = Instant::now();
        let before = (g.index, g.status.clone(), g.lost);
        while start.elapsed() < wait && (g.index, g.status.clone(), g.lost) == before {
            self.collect_replies();
            self.advance_guide(&mut g);
            self.platform.sleep(FAST);
        }
        let text = self.guide_status(&g);
        // The agent has now heard about "I'm lost".
        g.lost = false;
        self.guide = Some(g);
        Ok(Reply::text(text))
    }

    fn start_guide(
        &mut self,
        call: &Call,
        params: &Value,
        steps: &[Value],
    ) -> Result<Reply, String> {
        if self.stopped {
            return Err(super::control::STOPPED.into());
        }
        if steps.is_empty() || steps.len() > MAX_STEPS {
            return Err(format!("a guide has 1 to {MAX_STEPS} steps"));
        }
        let steps = steps
            .iter()
            .enumerate()
            .map(|(i, s)| GuideStep::parse(s).map_err(|e| format!("step {}: {e}", i + 1)))
            .collect::<Result<Vec<_>, _>>()?;
        let (number, info) = self.window(call, params, Tier::View)?;
        if let Some(mut old) = self.guide.take() {
            if old.status == Status::Running {
                self.end_guide(&mut old, Status::Stopped("a new guide replaced it".into()));
            }
        }
        self.next_guide += 1;
        let now = Instant::now();
        let mut g = Guide {
            id: self.next_guide,
            call: call.clone(),
            number,
            window: info.id,
            steps,
            title: params["title"]
                .as_str()
                .map(|t| clean(t, 40))
                .filter(|t| !t.is_empty()),
            speak: super::flag(&params["speak"]).unwrap_or(false),
            focus: super::flag(&params["focus"]).unwrap_or(false),
            auto: whole(&params["auto"]).map_or(0, |n| n as usize),
            alone: super::flag(&params["alone"]).unwrap_or(false),
            end: params["end"]
                .as_str()
                .map(|t| clean(t, 160))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "All done. Well done!".into()),
            index: 0,
            status: Status::Running,
            doing: None,
            lost: false,
            wrong: 0,
            started: now,
            checked: now,
            followed: now,
            read: now,
            reminded: false,
            away: false,
            ended: None,
            target: None,
            handle: None,
            rect: None,
            start_value: None,
            start_flags: None,
            password: false,
            note: None,
            buttons: Vec::new(),
        };
        // The first step must be there; later ones may appear on the way.
        self.locate(&mut g)
            .map_err(|why| format!("step 1: {why}"))?;
        self.show_guide_step(&mut g);
        let text = format!(
            "g{} started: step 1 of {}. It runs by itself; call guide with id {} and wait (up to {MAX_WAIT} s) to hear how it goes",
            g.id,
            g.steps.len(),
            g.id
        );
        self.guide = Some(g);
        Ok(Reply::text(text))
    }
}
