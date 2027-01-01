//! Care around a batch: a press that cannot be taken back waits for the
//! person's yes, whichever tool it comes from, and what was done is written
//! down for them.

use super::super::apps::short_app;
use super::super::{Call, Engine};
use super::Batch;
use crate::approval::{Answer, Question};
use crate::config::{Approval, Config};
use crate::ledger::Entry;
use crate::model::{Actions, Flags, Role};
use crate::phrase;
use crate::platform::{Button, Point, Refusal, WindowInfo};
use crate::render::{clean, Line};
use crate::steps::{At, Step};
use comochi_proto::paths;
use std::collections::BTreeMap;
use std::time::Instant;

/// Letters of a name in a question or a receipt.
const NAME: usize = 60;
/// Ways to `invoke` that press nothing.
const HARMLESS: [&str; 4] = ["expand", "collapse", "show", "focus"];

/// Controls whose name says what they hold, not what pressing them does.
fn holds(role: Role) -> bool {
    matches!(
        role,
        Role::Edit
            | Role::Document
            | Role::Combo
            | Role::Slider
            | Role::Spinner
            | Role::Tab
            | Role::Window
            | Role::TitleBar
            | Role::Header
    )
}

fn usable(line: &Line) -> bool {
    Actions(line.node.actions.0 & !Actions::SCROLL.0).any()
}

/// A control's name, or for a nameless one the words inside it.
fn label(lines: &[Line], line: &Line) -> String {
    if !line.node.name.is_empty() {
        return line.node.name.clone();
    }
    let inside = |l: &&Line| {
        let mut up = l.parent;
        while let Some(r) = up {
            if r == line.r {
                return true;
            }
            up = lines.iter().find(|p| p.r == r).and_then(|p| p.parent);
        }
        false
    };
    let words: Vec<&str> = lines
        .iter()
        .filter(inside)
        .map(|l| l.node.name.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    words.join(" ")
}

fn risky(lines: &[Line], line: &Line) -> bool {
    let button = matches!(line.node.role, Role::Button | Role::SplitButton);
    let name = label(lines, line);
    !holds(line.node.role) && (phrase::is_risky(&name) || button && phrase::starts_risky(&name))
}

fn named(lines: &[Line], line: &Line) -> String {
    clean(&label(lines, line), NAME)
}

fn holds_point(line: &Line, (x, y): Point) -> bool {
    let r = &line.node.rect;
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

/// The innermost of these that can be pressed at a point.
fn innermost(lines: &[Line], at: Point, wanted: impl Fn(&Line) -> bool) -> Option<&Line> {
    lines
        .iter()
        .filter(|l| !l.hidden && usable(l) && holds_point(l, at) && wanted(l))
        .min_by_key(|l| i64::from(l.node.rect.w) * i64::from(l.node.rect.h))
}

/// The grave thing a pointer would press at a point, even under an icon or
/// words of its own.
fn grave_at(lines: &[Line], at: Point) -> Option<&Line> {
    innermost(lines, at, |l| risky(lines, l))
}

fn focused(lines: &[Line]) -> Option<&Line> {
    lines
        .iter()
        .find(|l| !l.hidden && l.node.flags.has(Flags::FOCUSED) && usable(l))
}

/// Whether Enter would press something grave: the focused control, or a
/// form's or message's own button, such as "Send". `waking` counts a button
/// that is still greyed out, since typing may wake it.
fn enter_presses<'a>(lines: &'a [Line], focus: Option<&Line>, waking: bool) -> Option<&'a Line> {
    let shown = || lines.iter().filter(|l| !l.hidden);
    let own_button = || {
        shown().find(|l| {
            matches!(l.node.role, Role::Button | Role::SplitButton)
                && (waking || !l.node.flags.has(Flags::DISABLED))
                && risky(lines, l)
        })
    };
    match focus {
        Some(f) if risky(lines, f) => shown().find(|l| l.r == f.r),
        // Enter presses the focused button and no other.
        Some(f) if matches!(f.node.role, Role::Button | Role::SplitButton | Role::Link) => None,
        _ => own_button(),
    }
}

/// A shortcut's held keys and its key, spelled one way, however it was sent.
fn spelled(combo: &str) -> (Vec<String>, String) {
    let mut parts: Vec<String> = combo
        .split('+')
        .map(|p| match p.trim().to_ascii_lowercase().as_str() {
            "return" => "enter".into(),
            "del" => "delete".into(),
            "control" => "ctrl".into(),
            other => other.to_string(),
        })
        .collect();
    let key = parts.pop().unwrap_or_default();
    (parts, key)
}

/// Whether a key can press or remove something at all.
pub(super) fn may_press(combo: &str) -> bool {
    let (held, key) = spelled(combo);
    matches!(key.as_str(), "enter" | "space" | "delete")
        || key == "s" && held.iter().any(|h| h == "alt")
}

/// What a key would do that needs a yes, in words.
pub(in crate::engine) fn key_presses(combo: &str, lines: &[Line]) -> Option<String> {
    if !may_press(combo) {
        return None;
    }
    let (held, key) = spelled(combo);
    let mut shown = held.clone();
    shown.push(key.clone());
    let shown = shown.join("+");
    let in_field = |roles: &[Role]| {
        lines
            .iter()
            .any(|l| l.node.flags.has(Flags::FOCUSED) && roles.contains(&l.node.role))
    };
    match key.as_str() {
        // In a document a plain Enter is only a new line.
        "enter" if held.iter().all(|h| h == "shift") && in_field(&[Role::Document]) => None,
        // With Ctrl or Alt it sends in most mail and chat programs, as Alt+S does.
        "enter" | "s" => enter_presses(lines, focused(lines), false).map(|l| {
            let name = if shown == "enter" { "Enter" } else { &shown };
            format!("press {name}, which may press \"{}\"", named(lines, l))
        }),
        "space" => focused(lines)
            .filter(|l| risky(lines, l))
            .map(|l| format!("press \"{}\"", named(lines, l))),
        // In a field it removes a letter; in a list, a file.
        _ => (!in_field(&[Role::Edit, Role::Document, Role::Combo]))
            .then(|| format!("press {shown}")),
    }
}

/// How many times, when more than once.
pub(in crate::engine) fn times(n: u32) -> String {
    if n > 1 {
        format!(" {n} times")
    } else {
        String::new()
    }
}

/// One yes must not stand for several presses.
fn one_at_a_time() -> Refusal {
    Refusal::new(
        "one_press",
        "that would press more than once something that cannot be taken back; \
         send each press on its own, so the person can be asked about it",
    )
}

/// What a window shows, to compare before and after: each text once, and each
/// control's value. No value is kept for a password field.
type Shown = BTreeMap<String, Option<String>>;

fn shown(lines: &[Line]) -> Shown {
    let mut all = Shown::new();
    for l in lines.iter().filter(|l| !l.hidden) {
        let node = &l.node;
        if node.name.trim().is_empty() {
            continue;
        }
        let value = if node.flags.has(Flags::PASSWORD) {
            None
        } else if node.flags.has(Flags::CHECKED) {
            Some("on".into())
        } else if node.flags.has(Flags::UNCHECKED) {
            Some("off".into())
        } else {
            Some(clean(node.value.as_deref().unwrap_or_default(), NAME))
        };
        let kept = all
            .entry(clean(&node.name, NAME))
            .or_insert_with(|| value.clone());
        if value.is_none() {
            *kept = None;
        }
    }
    all
}

fn differences(before: &Shown, after: &Shown) -> Vec<String> {
    let mut found = Vec::new();
    for (name, value) in after {
        // A field that was or is secret is never quoted, even once revealed.
        match (before.get(name), value) {
            (None, _) => found.push(format!("\"{name}\" appeared")),
            (Some(Some(old)), Some(value)) if old != value && value.is_empty() => {
                found.push(format!("\"{name}\" is now empty"));
            }
            (Some(Some(old)), Some(value)) if old != value => {
                found.push(format!("\"{name}\" is now \"{value}\""));
            }
            _ => {}
        }
    }
    found.extend(
        before
            .keys()
            .filter(|name| !after.contains_key(*name))
            .map(|name| format!("\"{name}\" went away")),
    );
    found
}

/// What a batch did, as it goes.
#[derive(Default)]
pub(super) struct Notes {
    before: Shown,
    did: Vec<String>,
    undo: Vec<String>,
    /// The window was read after the last step.
    pub(super) looked: bool,
}

impl Engine {
    fn lines_of(&mut self, batch: &Batch<'_>) -> &[Line] {
        self.session(&batch.call.session).memory.lines(batch.number)
    }

    fn read_again(&mut self, batch: &Batch<'_>) -> Result<(), Refusal> {
        self.refresh(&batch.call.session, batch.number, batch.info.id)
            .map_err(|e| Refusal::new("gone", e))
    }

    /// The one grave control these strokes start or end on, in words. Where a
    /// finger or pen goes down and comes up is what gets pressed.
    fn stroked(
        &mut self,
        batch: &Batch<'_>,
        strokes: &[Vec<Point>],
    ) -> Result<Option<String>, Refusal> {
        self.read_again(batch)?;
        let lines = self.lines_of(batch);
        let mut hits = strokes.iter().filter_map(|stroke| {
            [stroke.first(), stroke.last()]
                .into_iter()
                .flatten()
                .find_map(|&at| grave_at(lines, at))
        });
        match (hits.next(), hits.next()) {
            (None, _) => Ok(None),
            (Some(l), None) => Ok(Some(format!("press \"{}\"", named(lines, l)))),
            _ => Err(one_at_a_time()),
        }
    }

    /// What this step would press that cannot be taken back, in words.
    fn grave(&mut self, batch: &Batch<'_>, step: &Step) -> Result<Option<String>, Refusal> {
        let press =
            |lines: &[Line], l: &Line, n: u32| format!("press \"{}\"{}", named(lines, l), times(n));
        // How often it presses, and whether by the pointer's place.
        let (count, pointer) = match step {
            Step::Click { count, with, .. } => (*count, *count > 1 || with.any()),
            Step::Tap { count, .. } => (*count, true),
            Step::Hold { .. } => (1, true),
            _ => (1, false),
        };
        match step {
            Step::Click {
                button: Button::Right,
                ..
            } => Ok(None),
            Step::Invoke { action, .. } if HARMLESS.contains(&action.as_str()) => Ok(None),
            Step::Click { at: At::Ref(r), .. }
            | Step::Tap { at: At::Ref(r), .. }
            | Step::Hold { at: At::Ref(r), .. }
            | Step::Invoke { target: r, .. } => {
                // Reads the window again if the control is not what it was.
                self.target(batch, *r)?;
                let lines = self.lines_of(batch);
                // The words inside a nameless one may have changed unseen.
                if lines.iter().any(|l| l.r == *r && l.node.name.is_empty()) {
                    self.read_again(batch)?;
                }
                let lines = self.lines_of(batch);
                let Some(line) = lines.iter().find(|l| l.r == *r) else {
                    return Ok(None);
                };
                if risky(lines, line) {
                    return Ok(Some(press(lines, line, count)));
                }
                // A nameless or plain thing, or a pointer, presses its middle.
                let inner = (pointer || line.node.name.is_empty() || !usable(line))
                    .then(|| grave_at(lines, line.node.rect.center()))
                    .flatten();
                Ok(inner.map(|l| press(lines, l, count)))
            }
            Step::Click {
                at: at @ At::Pixel(..),
                ..
            }
            | Step::Tap {
                at: at @ At::Pixel(..),
                ..
            }
            | Step::Hold {
                at: at @ At::Pixel(..),
                ..
            } => {
                let point = self.point(batch, *at)?;
                self.read_again(batch)?;
                let lines = self.lines_of(batch);
                Ok(grave_at(lines, point).map(|l| press(lines, l, count)))
            }
            // A right drag opens a menu, as a right click does.
            Step::Drag {
                from,
                to,
                button: Button::Left,
            } => {
                let ends = vec![self.point(batch, *from)?, self.point(batch, *to)?];
                self.stroked(batch, &[ends])
            }
            Step::Swipe {
                at,
                direction,
                percent,
                ..
            } => {
                let (x, y) = self.point(batch, *at)?;
                let (dx, dy) = self.swipe_by(batch.info.id, *direction, *percent);
                self.stroked(batch, &[vec![(x, y), (x + dx, y + dy)]])
            }
            Step::Draw { within, strokes } => {
                let strokes = self.pen_points(batch, *within, strokes)?;
                self.stroked(batch, &strokes)
            }
            // Only these can press something, so only they cost a read.
            Step::Key { combo, times } if may_press(combo) => {
                self.read_again(batch)?;
                match key_presses(combo, self.lines_of(batch)) {
                    Some(_) if *times > 1 => Err(one_at_a_time()),
                    what => Ok(what),
                }
            }
            // A new line is typed with Enter, which sends in chat programs; it
            // or a space typed at a button presses it.
            Step::Type { text, target } if text.contains(['\n', '\r', ' ']) => {
                self.read_again(batch)?;
                let lines = self.lines_of(batch);
                let at = match target {
                    Some(r) => lines.iter().find(|l| l.r == *r),
                    None => focused(lines),
                };
                if let Some(l) = at.filter(|l| usable(l) && risky(lines, l)) {
                    return Ok(Some(press(lines, l, 1)));
                }
                let page = at.is_some_and(|l| l.node.role == Role::Document);
                if page || !text.contains(['\n', '\r']) {
                    return Ok(None);
                }
                // A tab in the text moves the focus before the new line.
                let focus = focused(lines).filter(|_| !text.contains('\t'));
                Ok(enter_presses(lines, focus, true)
                    .map(|l| format!("press Enter, which may press \"{}\"", named(lines, l))))
            }
            _ => Ok(None),
        }
    }

    /// Whether the person wants to be asked, as their settings are now.
    fn asks(&self, call: &Call) -> bool {
        let file = self.home.join(paths::CONFIG_FILE);
        call.config.confirm != Approval::Allow
            || !Config::load(&file).is_ok_and(|c| c.confirm == Approval::Allow)
    }

    fn title_of(&mut self, batch: &Batch<'_>) -> String {
        self.platform
            .window(batch.info.id)
            .map(|w| w.title)
            .unwrap_or_default()
    }

    /// Asks the person before a press that cannot be taken back. Nothing an
    /// agent sends can answer or skip this; only the person's settings can.
    pub(super) fn careful(&mut self, batch: &Batch<'_>, step: &Step) -> Result<(), String> {
        if !self.asks(batch.call) {
            return Ok(());
        }
        // A check that fails lets nothing through.
        let failed = |r: Refusal| match r.code {
            "ref" => r.detail,
            code => format!("{code}: {}", r.detail),
        };
        let Some(what) = self.grave(batch, step).map_err(failed)? else {
            return Ok(());
        };
        if self.vouched.as_ref() == Some(&what) {
            return Ok(());
        }
        let app = short_app(&batch.info.app).to_string();
        let title = self.title_of(batch);
        // A yes is for this step, in this window, showing this.
        let place = format!("{}\n{title}\n{step:?}", batch.info.id);
        self.agreed(batch.call, &app, &place, &what)?;
        // The screen may have moved on while they were answering.
        let now = self.grave(batch, step).map_err(failed)?;
        if now.is_some_and(|now| now != what) || self.title_of(batch) != title {
            return Err(format!(
                "changed: the screen changed while the person was asked whether to {what}; \
                 call state, then send the step again"
            ));
        }
        Ok(())
    }

    /// Before pressing a key again: the last press may have brought up
    /// something that the next one would press.
    pub(super) fn careful_again(&mut self, batch: &Batch<'_>, combo: &str) -> Result<(), Refusal> {
        if !may_press(combo) || !self.asks(batch.call) {
            return Ok(());
        }
        let once = Step::Key {
            combo: combo.to_string(),
            times: 1,
        };
        match self.grave(batch, &once)? {
            Some(_) => Err(one_at_a_time()),
            None => Ok(()),
        }
    }

    /// The person's answer to one such press.
    pub(in crate::engine) fn agreed(
        &mut self,
        call: &Call,
        app: &str,
        place: &str,
        what: &str,
    ) -> Result<(), String> {
        let question = Question::Risky {
            app: app.to_string(),
            what: what.to_string(),
        };
        let key = format!("risky\n{}\n{app}\n{place}\n{what}", call.session);
        match self.approvals.ask(&key, question) {
            None => Err(format!(
                "waiting: the person is being asked whether to {what}; send this step and any \
                 after it again in a moment"
            )),
            Some(Answer::Deny) => Err(format!("denied: the person said no to {what}")),
            Some(_) => Ok(()),
        }
    }

    /// Starts notes on a batch from what the caller last saw.
    pub(super) fn begin_notes(&mut self, batch: &Batch<'_>) -> Notes {
        Notes {
            before: shown(self.lines_of(batch)),
            ..Default::default()
        }
    }

    /// Notes a step that was carried out. `name` is the control's, from before.
    pub(super) fn note_step(
        &mut self,
        notes: &mut Notes,
        step: &Step,
        on: Option<(String, Flags, Option<String>)>,
    ) {
        let (name, flags, old) = on.unwrap_or_default();
        let called = |verb: &str| {
            if name.is_empty() {
                format!("{verb} something without a name")
            } else {
                format!("{verb} \"{name}\"")
            }
        };
        let did = match step {
            Step::Click {
                button: Button::Right,
                ..
            } => called("opened the menu of"),
            Step::Hold { .. } => called("held a finger on"),
            Step::Click { .. } | Step::Tap { .. } | Step::Invoke { .. } => {
                if flags.has(Flags::CHECKED) || flags.has(Flags::UNCHECKED) {
                    notes.undo.push(format!("press \"{name}\" again"));
                }
                called("pressed")
            }
            Step::Set { .. } => {
                if flags.has(Flags::PASSWORD) {
                } else if let Some(old) = old.filter(|o| !o.is_empty()) {
                    notes
                        .undo
                        .push(format!("\"{name}\" was \"{}\"", clean(&old, NAME)));
                } else if !name.is_empty() {
                    notes.undo.push(format!("empty \"{name}\""));
                }
                called("filled in")
            }
            Step::Type { .. } => {
                notes.undo.push("press Ctrl+Z in that window".into());
                if name.is_empty() {
                    "typed some text".into()
                } else {
                    called("typed into")
                }
            }
            Step::Key { combo, times: n } => format!("pressed {combo}{}", times(*n)),
            Step::Drag { .. } => "dragged something".into(),
            Step::Draw { .. } => "drew with the pen".into(),
            // Looking and moving about change nothing.
            _ => return,
        };
        notes.undo.dedup();
        notes.did.push(did);
    }

    /// The control a step is about, as it is before the step.
    pub(super) fn control_of(
        &mut self,
        batch: &Batch<'_>,
        step: &Step,
    ) -> Option<(String, Flags, Option<String>)> {
        let place = match step {
            Step::Click { at, .. } | Step::Tap { at, .. } | Step::Hold { at, .. } => {
                matches!(at, At::Pixel(..)).then_some(*at)
            }
            _ => None,
        };
        let spot = place.and_then(|at| self.point(batch, at).ok());
        let r = match step {
            Step::Type { target, .. } => *target,
            Step::Click { at, .. } | Step::Tap { at, .. } | Step::Hold { at, .. } => at.reference(),
            Step::Set { target, .. } | Step::Invoke { target, .. } => Some(*target),
            _ => None,
        };
        let lines = self.lines_of(batch);
        let line = match (r, spot) {
            (Some(r), _) => lines.iter().find(|l| l.r == r),
            // A press by place is told by what was there.
            (None, Some(at)) => innermost(lines, at, |l| !label(lines, l).is_empty()),
            _ => None,
        }?;
        let secret = line.node.flags.has(Flags::PASSWORD);
        Some((
            named(lines, line),
            line.node.flags,
            line.node.value.clone().filter(|_| !secret),
        ))
    }

    /// Writes the batch down for the person.
    pub(super) fn end_notes(
        &mut self,
        call: &Call,
        number: u64,
        info: &WindowInfo,
        notes: Notes,
        stopped: Option<String>,
        opened: &str,
    ) {
        if notes.did.is_empty() && stopped.is_none() {
            return;
        }
        let mut saw = if self.platform.window(info.id).is_none() {
            vec!["the window closed".into()]
        } else if !notes.looked {
            Vec::new()
        } else {
            let after = shown(self.session(&call.session).memory.lines(number));
            differences(&notes.before, &after)
        };
        if !opened.is_empty() {
            saw.insert(0, "another window opened".into());
        }
        let entry = Entry {
            at: Instant::now(),
            person: self.person,
            app: short_app(&info.app).to_string(),
            window: clean(&info.title, NAME),
            did: notes.did,
            looked: notes.looked || !saw.is_empty(),
            saw,
            stopped,
            undo: notes.undo,
        };
        self.ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .add(entry);
    }
}
