//! `act`: run steps in order under the rules of the current mode, stop at the
//! first failure, and say what changed.

mod care;

pub(super) use care::{key_presses, times};

use super::{Call, Engine, Reply};
use crate::behaviour::{self, Behaviour};
use crate::find::{self, Find};
use crate::memory::Query;
use crate::picture::Picture;
use crate::platform::{
    Acted, Button, Control, Direction, Elements, Gesture, Point, Refusal, Settle, WindowId,
    WindowInfo,
};
use crate::policy::Tier;
use crate::render::clean;
use crate::steps::{At, Condition, Step};
use crate::Role;
use comochi_proto::{paths, Content};
use serde_json::Value;
use std::time::{Duration, Instant};

const MAX_STEPS: usize = 40;
/// Refs from here up stand for descriptors, resolved when their step runs.
const FIND_BASE: u32 = 4_000_000_000;
/// Mouse wheel notches for one page of scrolling at a point.
const NOTCHES_PER_PAGE: u32 = 5;
/// How long a batch may run unless the caller says otherwise: well inside
/// common client tool timeouts, since a client that gives up does not stop it.
const BATCH_LIMIT: Duration = Duration::from_secs(25);
/// The range a caller may choose with `limit`, in seconds.
const LIMIT_RANGE: (u64, u64) = (5, 600);
/// After typing, how long an app may take per character to show it, beyond a
/// fixed allowance. Editors built on web pages can take tens of seconds.
const CATCH_UP_BASE: Duration = Duration::from_millis(1000);
const CATCH_UP_PER_CHAR: Duration = Duration::from_millis(40);
const CATCH_UP_MAX: Duration = Duration::from_secs(90);
/// Pastes go through the clipboard and can land after the next key.
const PASTE_CATCH_UP: Duration = Duration::from_secs(4);
/// Routes that hand text over directly, so it is in place when they return.
const DIRECT_TEXT: [&str; 3] = ["postchar", "value", "value-append"];

/// Shortcuts that paste, whose text the app inserts later.
fn pastes(combo: &str) -> bool {
    let combo = combo.to_ascii_lowercase().replace(' ', "");
    matches!(
        combo.as_str(),
        "ctrl+v" | "control+v" | "shift+insert" | "ctrl+shift+v" | "control+shift+v"
    )
}

/// How long to wait for an app to show what was typed or pasted.
fn catch_up(step: &Step, rung: &str, left: Duration) -> Option<Settle> {
    // An app busy with a long text may not redraw for a moment after it
    // starts, so long texts are watched a little longer before calling it done.
    let (minimum, maximum) = match step {
        Step::Type { text, .. } if !DIRECT_TEXT.contains(&rung) => {
            let chars = text.chars().count() as u32;
            (
                (Duration::from_millis(120) + Duration::from_millis(2) * chars)
                    .min(Duration::from_millis(1500)),
                (CATCH_UP_BASE + CATCH_UP_PER_CHAR * chars).min(CATCH_UP_MAX),
            )
        }
        Step::Key { combo, .. } if pastes(combo) => (Duration::from_millis(200), PASTE_CATCH_UP),
        _ => return None,
    };
    Some(Settle {
        minimum: minimum.min(left),
        gap: Duration::from_millis(350),
        maximum: maximum.min(left),
    })
}

/// Between the steps of a batch a short gap is enough; the last step is followed
/// by the read the caller sees, so it waits longer.
const SETTLE_BETWEEN: Settle = Settle {
    minimum: Duration::from_millis(15),
    gap: Duration::from_millis(35),
    maximum: Duration::from_millis(1500),
};
const SETTLE_LAST: Settle = Settle {
    minimum: Duration::from_millis(30),
    gap: Duration::from_millis(90),
    maximum: Duration::from_millis(2000),
};

/// Between two `set` steps: a value is in place when the call returns, and
/// nothing in between depends on the app's reaction. The last `set` of a run
/// settles as usual, before anything reads or presses.
const SETTLE_SKIP: Settle = Settle {
    minimum: Duration::ZERO,
    gap: Duration::ZERO,
    maximum: Duration::ZERO,
};
/// Why an optional (`try`) step may be passed over: there was nothing to act
/// on. Anything else still stops the batch.
const SKIPPABLE: [&str; 3] = ["not_found", "disabled", "no_area"];

/// Whether a point lies on any of these rectangles.
fn on(surfaces: &[crate::Rect], (x, y): Point) -> bool {
    surfaces
        .iter()
        .any(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
}

/// About how long the pen takes over these strokes.
fn pen_time(strokes: &[Vec<Point>]) -> Duration {
    let length: f64 = strokes
        .iter()
        .flat_map(|s| s.windows(2))
        .map(|pair| {
            let (dx, dy) = (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1);
            f64::from(dx).hypot(f64::from(dy))
        })
        .sum();
    // Each stroke also comes into range, lifts and pauses.
    Duration::from_secs_f64(
        length / crate::platform::PEN_PIXELS_PER_SECOND + 0.1 * strokes.len() as f64,
    )
}

/// A step for messages, naming descriptors as written.
fn describe(step: &Step, finds: &[Find]) -> String {
    let mut text = step.describe();
    for (i, find) in finds.iter().enumerate().rev() {
        text = text.replace(&(FIND_BASE + i as u32).to_string(), &find.text);
    }
    text
}

/// Roles whose live element may be reused to show something else.
fn recycled(role: Role) -> bool {
    matches!(
        role,
        Role::Item | Role::Row | Role::Node | Role::Cell | Role::Link
    )
}

/// The batch being run.
struct Batch<'a> {
    call: &'a Call,
    number: u64,
    info: WindowInfo,
    behaviour: Behaviour,
    control: Option<Box<dyn Control>>,
    start: Instant,
    /// How long the batch may run; no step starts after it.
    limit: Duration,
    /// The batch's descriptors, by `FIND_BASE + index`.
    finds: Vec<Find>,
    /// The latest read still describes the window: only values were set since.
    fresh: bool,
}

impl Batch<'_> {
    fn left(&self) -> Duration {
        self.limit.saturating_sub(self.start.elapsed())
    }
}

impl Engine {
    /// True if the person is looking at this window or one of its dialogs.
    fn users_window(&mut self, window: WindowId) -> bool {
        let front = self.platform.foreground();
        front != 0 && (front == window || self.platform.popups(window).contains(&front))
    }

    /// Whether the person has stepped in since the batch began.
    fn interrupted(&mut self, batch: &Batch<'_>) -> Option<String> {
        // Stop on a notification, or the stop shortcut, counts between steps.
        self.collect_replies();
        let config = crate::config::Config::load(&self.home.join(paths::CONFIG_FILE));
        if let Some(why) = config.ok().and_then(|c| self.off(&c).err()) {
            return Some(why);
        }
        if self.stopped {
            return Some(super::control::STOPPED.into());
        }
        if let Some(control) = &batch.control {
            if control.stop_requested() {
                self.stopped = true;
                return Some(super::control::STOPPED.into());
            }
            if batch.behaviour.pause_on_touch && control.touched() {
                return Some(super::control::PAUSED.into());
            }
        }
        if batch.behaviour.avoid_users_window && self.users_window(batch.info.id) {
            return Some(super::control::IN_USE.into());
        }
        None
    }

    /// Reads the window again if a dialog or menu has come or gone.
    fn follow_dialogs(&mut self, batch: &Batch<'_>) -> Result<(), Refusal> {
        let now = self.signature(batch.info.id);
        let session = &batch.call.session;
        let seen = self
            .session(session)
            .views
            .get(&batch.number)
            .filter(|v| v.elements.is_some())
            .map(|v| v.signature.clone());
        if seen != Some(now) {
            self.refresh(session, batch.number, batch.info.id)
                .map_err(|e| Refusal::new("gone", e))?;
        }
        Ok(())
    }

    /// The handle behind a ref, refusing anything that cannot be acted on.
    fn handle_of(&mut self, batch: &Batch<'_>, r: u32) -> Result<u32, Refusal> {
        let session = &batch.call.session;
        let Some(line) = self.session(session).memory.line(batch.number, r) else {
            let message = self.stale(session, batch.number, r);
            return Err(Refusal::new("ref", message));
        };
        if line.hidden {
            return Err(Refusal::new(
                "behind_modal",
                format!("ref {r} is behind a dialog or menu; deal with that first"),
            ));
        }
        line.node
            .handle
            .ok_or_else(|| Refusal::new("ref", format!("ref {r} has no live element")))
    }

    /// A ref's element, checked to still be what the caller saw. The window is
    /// read again only if that cheap check fails.
    fn target(&mut self, batch: &Batch<'_>, r: u32) -> Result<u32, Refusal> {
        self.follow_dialogs(batch)?;
        let handle = self.handle_of(batch, r)?;
        let session = &batch.call.session;
        let Some(line) = self.session(session).memory.line(batch.number, r) else {
            return Ok(handle);
        };
        let (shown, role) = (line.node.name.clone(), line.node.role);
        let live = self.elements(batch)?.name(handle);
        if live.is_some_and(|name| name == shown) {
            return Ok(handle);
        }
        self.refresh(session, batch.number, batch.info.id)
            .map_err(|e| Refusal::new("gone", e))?;
        let handle = self.handle_of(batch, r)?;
        match self.session(session).memory.line(batch.number, r) {
            Some(line) if recycled(role) && line.node.name != shown => Err(Refusal::new(
                "ref",
                format!(
                    "stale: ref {r} now shows \"{}\"; call state",
                    clean(&line.node.name, 60)
                ),
            )),
            _ => Ok(handle),
        }
    }

    fn elements(&mut self, batch: &Batch<'_>) -> Result<&dyn Elements, Refusal> {
        self.session(&batch.call.session)
            .views
            .get(&batch.number)
            .and_then(|v| v.elements.as_deref())
            .ok_or_else(|| Refusal::new("gone", "the window has not been read; call state"))
    }

    pub(super) fn act(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let (number, info) = self.window(call, params, Tier::Full)?;
        let steps = params["steps"]
            .as_array()
            .filter(|s| !s.is_empty())
            .ok_or("steps must be a non-empty array like [\"click 3\"]")?;
        if steps.len() > MAX_STEPS {
            return Err(format!("at most {MAX_STEPS} steps"));
        }
        let mut observe = params["obs"].as_str().unwrap_or("delta");
        if !matches!(observe, "delta" | "state" | "none") {
            return Err("obs is delta, state or none".into());
        }
        let limit = match &params["limit"] {
            Value::Null => BATCH_LIMIT,
            value => {
                let seconds = value
                    .as_u64()
                    .filter(|s| (LIMIT_RANGE.0..=LIMIT_RANGE.1).contains(s))
                    .ok_or_else(|| {
                        format!(
                            "limit is whole seconds from {} to {}",
                            LIMIT_RANGE.0, LIMIT_RANGE.1
                        )
                    })?;
                Duration::from_secs(seconds)
            }
        };
        // Reject a malformed batch before any of it runs. Descriptors wait for
        // their step: what they name may appear only after earlier steps.
        let mut finds: Vec<Find> = Vec::new();
        let mut parsed = Vec::with_capacity(steps.len());
        let mut optional = Vec::with_capacity(steps.len());
        for (i, s) in steps.iter().enumerate() {
            let (may_skip, s) = crate::steps::optional(s);
            optional.push(may_skip);
            let mut hold = |f: &Find| {
                finds.push(f.clone());
                Ok(FIND_BASE + (finds.len() - 1) as u32)
            };
            parsed
                .push(Step::parse_with(&s, &mut hold).map_err(|e| format!("step {}: {e}", i + 1))?);
        }
        let baseline = self
            .session(&call.session)
            .memory
            .latest(number)
            .map(str::to_string);
        let mut plain_refs = false;
        for step in &parsed {
            let _ = step.map_refs(&mut |r| {
                plain_refs |= r < FIND_BASE;
                Ok(r)
            });
        }
        if baseline.is_none() {
            if plain_refs {
                return Err("call state first so refs exist".into());
            }
            // Acting by name alone: nothing has been shown, so nothing to compare.
            if params["obs"].is_null() {
                observe = "none";
            }
        }
        let behaviour = behaviour::of(self.mode());
        let only_waiting = parsed.iter().all(|s| matches!(s, Step::Wait { .. }));
        if !only_waiting {
            self.gate(&behaviour)?;
            if behaviour.avoid_users_window && self.users_window(info.id) {
                return Err(super::control::IN_USE.into());
            }
        }
        let follow = super::flag(&params["follow"]).unwrap_or(false);
        let windows_before: Vec<WindowId> = self.platform.windows().iter().map(|w| w.id).collect();

        // With a recent read, refs are verified one by one as they are used.
        if baseline.is_none() {
            self.refresh(&call.session, number, info.id)?;
        }

        let control = behaviour
            .control
            .as_ref()
            .filter(|_| !only_waiting)
            .map(|request| self.platform.control(request));
        let mut batch = Batch {
            call,
            number,
            info: info.clone(),
            behaviour,
            control,
            start: Instant::now(),
            limit,
            finds,
            fresh: baseline.is_none(),
        };
        let mut rungs: Vec<String> = Vec::new();
        let mut failure = None;
        // Why it stopped, where the reason given to the agent repeats its words.
        let mut told = None;
        let mut notes = self.begin_notes(&batch);
        for (i, step) in parsed.iter().enumerate() {
            let waiting = matches!(step, Step::Wait { .. });
            // Policy can change while a batch runs.
            if let Err(e) = self.allow(call, &info.app, info.pid, Tier::Full) {
                failure = Some((i, describe(step, &batch.finds), e));
                break;
            }
            if batch.left().is_zero() {
                failure = Some((
                    i,
                    describe(step, &batch.finds),
                    format!(
                        "timeout: not started, the batch used its {} s; steps {}-{} did not run, send them again",
                        batch.limit.as_secs(),
                        i + 1,
                        parsed.len()
                    ),
                ));
                break;
            }
            if !waiting {
                if let Some(why) = self.interrupted(&batch) {
                    failure = Some((i, describe(step, &batch.finds), why));
                    break;
                }
            }
            let value_only = matches!(step, Step::Set { .. });
            let settle = if i + 1 == parsed.len() {
                SETTLE_LAST
            } else if value_only && matches!(parsed[i + 1], Step::Set { .. }) {
                SETTLE_SKIP
            } else {
                SETTLE_BETWEEN
            };
            let found;
            let step = match self.resolve_finds(&mut batch, step) {
                Ok(Some(s)) => {
                    found = s;
                    &found
                }
                Ok(None) => step,
                Err(why) => {
                    // A thing to wait to be gone that is not there is gone.
                    if matches!(
                        step,
                        Step::Wait {
                            condition: Condition::Gone(_),
                            ..
                        }
                    ) && why.starts_with("not_found")
                    {
                        rungs.push("waited".into());
                        continue;
                    }
                    if optional[i] && SKIPPABLE.iter().any(|c| why.starts_with(c)) {
                        rungs.push("skipped".into());
                        continue;
                    }
                    told = Some("it could not find what it was looking for");
                    failure = Some((i, describe(step, &batch.finds), why));
                    break;
                }
            };
            if let Err(why) = self.careful(&batch, step) {
                self.log(call, &info.app, step.name(), step.target(), "asked", false);
                failure = Some((i, describe(step, &batch.finds), why));
                break;
            }
            let on = self.control_of(&batch, step);
            let result = self.step(&mut batch, step, settle);
            if result.is_ok() {
                self.note_step(&mut notes, step, on);
            }
            batch.fresh &= value_only;
            let (rung, ok) = match &result {
                Ok(rung) => (rung.as_str(), true),
                Err(r) => (r.code, false),
            };
            if !waiting {
                self.log(call, &info.app, step.name(), step.target(), rung, ok);
            }
            match result {
                Ok(rung) => rungs.push(rung),
                Err(r) if optional[i] && SKIPPABLE.contains(&r.code) => {
                    rungs.push("skipped".into());
                }
                Err(r) => {
                    told = match r.code {
                        "bad_key" => Some("that key is not known"),
                        "bad_action" | "unsupported" => Some("that could not be done there"),
                        _ => None,
                    };
                    // These already read as complete sentences.
                    let message = if matches!(r.code, "ref" | "stopped" | "paused") {
                        r.detail
                    } else {
                        format!("{}: {}", r.code, r.detail)
                    };
                    failure = Some((i, describe(step, &batch.finds), message));
                    break;
                }
            }
            // The window may be gone, for example after "close".
            if self.platform.window(info.id).is_none() {
                if i + 1 < parsed.len() {
                    failure = Some((
                        i + 1,
                        describe(&parsed[i + 1], &batch.finds),
                        "window closed".into(),
                    ));
                }
                break;
            }
        }
        // A stop pressed during the last step still counts.
        if batch.control.as_ref().is_some_and(|c| c.stop_requested()) {
            self.stopped = true;
        }
        drop(batch);

        let total = parsed.len();
        let mut text = match &failure {
            None => format!("ok {total}/{total} {}", rungs.join(",")),
            Some((i, what, why)) => format!("fail {}/{total} {what}: {why}", i + 1),
        };
        if self.stopped && failure.is_none() {
            text.push('\n');
            text.push_str(super::control::STOPPED);
        }
        match self.platform.window(info.id) {
            None => {
                self.forget(&call.session, number);
                text.push_str("\nwindow closed");
            }
            Some(now) if observe != "none" => {
                let query = Query {
                    since: baseline.filter(|_| observe == "delta"),
                    ..Default::default()
                };
                text.push('\n');
                text.push_str(&self.observe(&call.session, number, &now, &query)?);
            }
            Some(_) => {}
        }
        if !only_waiting {
            let opened = self.opened_since(call, &windows_before, follow);
            text.push_str(&opened);
            let stopped = failure.as_ref().map(|(.., why)| {
                let first = told.unwrap_or_else(|| why.lines().next().unwrap_or_default());
                crate::render::clean(first, 160)
            });
            // Values are in place when their step returns; anything pressed may
            // have changed the window, which the person's receipt has to show.
            let presses = !parsed
                .iter()
                .all(|s| matches!(s, Step::Set { .. } | Step::Wait { .. }));
            let mut looked = observe != "none";
            if !looked && presses && self.platform.window(info.id).is_some() {
                looked = self.refresh(&call.session, number, info.id).is_ok();
            }
            notes.looked = looked;
            self.end_notes(call, number, &info, notes, stopped, &opened);
        }
        Ok(Reply {
            ok: failure.is_none(),
            content: vec![Content::text(text)],
        })
    }

    /// Windows that appeared while steps ran, so the caller need not list them
    /// again; with `follow`, also what is in the first of them.
    pub(super) fn opened_since(
        &mut self,
        call: &Call,
        before: &[WindowId],
        follow: bool,
    ) -> String {
        let new: Vec<WindowInfo> = self
            .platform
            .windows()
            .into_iter()
            .filter(|w| !before.contains(&w.id) && self.hidden(call, w).is_none())
            .take(4)
            .collect();
        let mut text = String::new();
        for (i, info) in new.iter().enumerate() {
            text.push_str(&format!("\nopened {}", self.describe(call, info)));
            if follow && i == 0 {
                text.push_str(&self.follow(call, info));
            }
        }
        text
    }

    /// What is in a window the caller has just been told about, on new lines.
    /// Reading it is subject to the same rules as `state`.
    pub(super) fn follow(&mut self, call: &Call, info: &WindowInfo) -> String {
        if self.allow(call, &info.app, info.pid, Tier::View).is_err() {
            return String::new();
        }
        let number = self.windows.number(info.id);
        // A new window often fills itself in a moment after it appears.
        self.platform
            .watch(info.pid)
            .settle(SETTLE_LAST, &mut || {});
        match self.observe(&call.session, number, info, &Query::default()) {
            Ok(state) => format!("\n{state}"),
            Err(_) => String::new(),
        }
    }

    /// The step with its descriptors turned into refs, read from the window
    /// as it is now; `None` when it has none.
    fn resolve_finds(
        &mut self,
        batch: &mut Batch<'_>,
        step: &Step,
    ) -> Result<Option<Step>, String> {
        let mut any = false;
        let _ = step.map_refs(&mut |r| {
            any |= r >= FIND_BASE;
            Ok(r)
        });
        if !any {
            return Ok(None);
        }
        if batch.fresh {
            // Filling in a form: the controls are the ones just read. The step
            // itself still checks the one it uses is what it was.
            let known = self.signature(batch.info.id);
            let session = self.session(&batch.call.session);
            let same = session
                .views
                .get(&batch.number)
                .is_some_and(|v| v.signature == known);
            let lines = session.memory.lines(batch.number);
            let resolved = step.map_refs(&mut |r| match r.checked_sub(FIND_BASE) {
                Some(i) => find::resolve(lines, &batch.finds[i as usize], find::Match::Whole),
                None => Ok(r),
            });
            if let (true, Ok(step)) = (same, resolved) {
                return Ok(Some(step));
            }
        }
        self.refresh(&batch.call.session, batch.number, batch.info.id)?;
        batch.fresh = true;
        let lines = self.session(&batch.call.session).memory.lines(batch.number);
        step.map_refs(&mut |r| match r.checked_sub(FIND_BASE) {
            Some(i) => find::resolve(lines, &batch.finds[i as usize], find::Match::Whole),
            None => Ok(r),
        })
        .map(Some)
    }

    /// A screen point for a step: the middle of an element (scrolled into
    /// view first) or a pixel of the last picture. Always inside the window.
    fn point(&mut self, batch: &Batch<'_>, at: At) -> Result<Point, Refusal> {
        let window = batch.info.id;
        let now = self
            .platform
            .window(window)
            .ok_or_else(|| Refusal::new("gone", "the window closed"))?;
        let (x, y) = match at {
            At::Ref(r) => {
                let handle = self.target(batch, r)?;
                let rect = self
                    .elements(batch)?
                    .reveal(handle)
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| Refusal::new("no_area", "element has no area on screen"))?;
                rect.center()
            }
            At::Pixel(x, y) => {
                let (origin, scale) = self
                    .session(&batch.call.session)
                    .views
                    .get(&batch.number)
                    .and_then(|v| v.picture)
                    .ok_or_else(|| Refusal::new("no_picture", "call look before pixel targets"))?;
                Picture::to_screen(origin, scale, x, y)
            }
        };
        if !on(&self.surfaces(window, &now), (x, y)) {
            return Err(Refusal::new("outside", "that point is not in the window"));
        }
        Ok((x, y))
    }

    /// How far a swipe goes: that share of the window.
    fn swipe_by(&mut self, window: WindowId, direction: Direction, percent: u32) -> (i32, i32) {
        let size = self
            .platform
            .window(window)
            .map_or((0, 0), |w| (w.rect.w, w.rect.h));
        let part = |length: i32| length * percent as i32 / 100;
        match direction {
            Direction::Left => (-part(size.0), 0),
            Direction::Right => (part(size.0), 0),
            Direction::Up => (0, -part(size.1)),
            Direction::Down => (0, part(size.1)),
        }
    }

    /// Whether a screen point is on one of the window's open dialogs.
    fn on_dialog(&mut self, window: WindowId, at: Point) -> bool {
        let popups = self.platform.popups(window);
        let rects: Vec<crate::Rect> = popups
            .into_iter()
            .filter_map(|p| self.platform.window(p))
            .map(|p| p.rect)
            .collect();
        on(&rects, at)
    }

    /// The window's frame and those of its open dialogs, which may reach past
    /// it: where a point may be.
    fn surfaces(&mut self, window: WindowId, info: &WindowInfo) -> Vec<crate::Rect> {
        let mut rects = vec![info.rect];
        let popups = self.platform.popups(window);
        rects.extend(
            popups
                .into_iter()
                .filter_map(|p| self.platform.window(p))
                .map(|p| p.rect),
        );
        rects
    }

    /// Screen points for pen strokes: percent of an element's box, or pixels
    /// of the last picture. All inside the window.
    fn pen_points(
        &mut self,
        batch: &Batch<'_>,
        within: Option<u32>,
        strokes: &[Vec<(f64, f64)>],
    ) -> Result<Vec<Vec<Point>>, Refusal> {
        let Some(r) = within else {
            return strokes
                .iter()
                .map(|s| {
                    s.iter()
                        .map(|&(x, y)| self.point(batch, At::Pixel(x, y)))
                        .collect()
                })
                .collect();
        };
        let handle = self.target(batch, r)?;
        let rect = self
            .elements(batch)?
            .reveal(handle)
            .filter(|r| !r.is_empty())
            .ok_or_else(|| Refusal::new("no_area", "element has no area on screen"))?;
        let now = self
            .platform
            .window(batch.info.id)
            .ok_or_else(|| Refusal::new("gone", "the window closed"))?;
        // Kept a pixel inside the box, so 100% stays on the element.
        let place = |(px, py): (f64, f64)| -> Point {
            (
                rect.x + ((rect.w - 1) as f64 * px / 100.0).round() as i32,
                rect.y + ((rect.h - 1) as f64 * py / 100.0).round() as i32,
            )
        };
        let points: Vec<Vec<Point>> = strokes
            .iter()
            .map(|s| s.iter().copied().map(place).collect())
            .collect();
        let surfaces = self.surfaces(batch.info.id, &now);
        if points.iter().flatten().any(|&at| !on(&surfaces, at)) {
            return Err(Refusal::new(
                "outside",
                "part of the element is outside the window; scroll it into view",
            ));
        }
        Ok(points)
    }

    /// Runs one step and waits for the UI to react. Returns the route used.
    fn step(
        &mut self,
        batch: &mut Batch<'_>,
        step: &Step,
        settle: Settle,
    ) -> Result<String, Refusal> {
        if let Step::Wait { condition, seconds } = step {
            return self.wait(batch, condition, *seconds).map(str::to_string);
        }
        let window = batch.info.id;
        let rules = batch.behaviour.input;
        if step.needs_real_input() && !rules.real_input {
            return Err(Refusal::new(
                "needs_foreground",
                "drags, hovering and touch gestures need the real pointer; use takeover, \
                 handsoff or separate mode",
            ));
        }
        // A dialog that blocks the window takes the keys and the front.
        let enabled = self.platform.window(window).is_some_and(|i| i.enabled);
        let front = if enabled {
            window
        } else {
            self.platform
                .popups(window)
                .first()
                .copied()
                .unwrap_or(window)
        };
        if batch.behaviour.bring_forward && !self.users_window(window) {
            // Best effort: many actions work without it.
            self.platform.bring_forward(front);
        }
        // Listens from before the action, so nothing it causes is missed.
        let watch = self.platform.watch(batch.info.pid);
        // Held until the UI has settled, so the person's window stays in front.
        let guard = batch
            .behaviour
            .protect_focus
            .then(|| self.platform.guard(window));
        // Steps whose effect is waited for afterwards: how busy the app is
        // before them, so the wait counts only what they cause.
        if matches!(step, Step::Type { .. })
            || matches!(step, Step::Key { combo, .. } if pastes(combo))
        {
            self.platform.note_baseline(front);
        }
        let done = match step {
            Step::Click { with, .. } if with.any() && !rules.real_input => {
                return Err(Refusal::new(
                    "needs_foreground",
                    "shift and ctrl clicks need the real pointer; use takeover, handsoff or \
                     separate mode",
                ));
            }
            Step::Click {
                at: At::Ref(r),
                button,
                count,
                with,
            } => {
                let handle = self.target(batch, *r)?;
                let elements = self.elements(batch)?;
                if *button == Button::Left && *count == 1 && !with.any() {
                    elements.press(handle, rules)
                } else {
                    elements.click(handle, *button, *count, *with, rules)
                }
            }
            Step::Click {
                at: at @ At::Pixel(..),
                button,
                count,
                with,
            } => {
                let (sx, sy) = self.point(batch, *at)?;
                if !enabled && !self.on_dialog(window, (sx, sy)) {
                    return Err(Refusal::new("behind_modal", "a dialog blocks this window"));
                }
                self.platform
                    .click_at(window, sx, sy, *button, *count, *with, rules)
            }
            Step::Select { from, to } => {
                let (from, to) = (self.target(batch, *from)?, self.target(batch, *to)?);
                self.elements(batch)?.select_text(from, to)
            }
            Step::Type { target, text } => {
                let handle = match target {
                    Some(r) => Some(self.target(batch, *r)?),
                    // With a dialog open, keys go to the field focused in it,
                    // as they would for a person.
                    None => {
                        self.follow_dialogs(batch)?;
                        None
                    }
                };
                self.elements(batch)?.type_text(handle, text, rules)
            }
            Step::Set { target, value } => {
                let handle = self.target(batch, *target)?;
                self.elements(batch)?.set_value(handle, value)
            }
            Step::Key { combo, times } => {
                let mut rung = "keys";
                for n in 0..*times {
                    if n > 0 {
                        self.careful_again(batch, combo)?;
                    }
                    rung = self.platform.key(front, combo, rules)?;
                }
                if *times > 1 {
                    return self.settled(watch, guard, settle, format!("{rung}x{times}"));
                }
                Ok(rung)
            }
            Step::Tab { target } => {
                // A fresh read, so the estimate starts from where focus is now.
                self.refresh(&batch.call.session, batch.number, window)
                    .map_err(|e| Refusal::new("gone", e))?;
                let handle = self.handle_of(batch, *target)?;
                let estimate = self
                    .session(&batch.call.session)
                    .memory
                    .tab_distance(batch.number, *target)
                    .unwrap_or(1);
                let used = self.elements(batch)?.tab_to(handle, estimate, rules)?;
                return self.settled(watch, guard, settle, format!("tab{used:+}"));
            }
            Step::Scroll {
                at: At::Ref(target),
                pages: 0,
                ..
            } => {
                let handle = self.target(batch, *target)?;
                self.elements(batch)?.show(handle, rules)
            }
            Step::Scroll {
                at: At::Ref(target),
                direction,
                pages,
            } => {
                self.target(batch, *target)?;
                let mut chain = Vec::new();
                let mut cursor = Some(*target);
                while let Some(r) = cursor {
                    let session = self.session(&batch.call.session);
                    let Some(line) = session.memory.line(batch.number, r) else {
                        break;
                    };
                    cursor = line.parent;
                    if let Ok(handle) = self.handle_of(batch, r) {
                        chain.push(handle);
                    }
                }
                self.elements(batch)?
                    .scroll(&chain, *direction, *pages, rules)
            }
            Step::Scroll {
                at: at @ At::Pixel(..),
                direction,
                pages,
            } => {
                let at = self.point(batch, *at)?;
                let gesture = Gesture::Wheel {
                    at,
                    direction: *direction,
                    notches: pages * NOTCHES_PER_PAGE,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Invoke { target, action } => {
                let handle = self.target(batch, *target)?;
                self.elements(batch)?.invoke(handle, action, rules)
            }
            Step::Drag { from, to, button } => {
                let gesture = Gesture::Drag {
                    from: self.point(batch, *from)?,
                    to: self.point(batch, *to)?,
                    button: *button,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Hover { at, millis } => {
                let gesture = Gesture::Hover {
                    at: self.point(batch, *at)?,
                    millis: *millis,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Tap { at, count } => {
                let gesture = Gesture::Tap {
                    at: self.point(batch, *at)?,
                    count: *count,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Hold { at, millis } => {
                let gesture = Gesture::Hold {
                    at: self.point(batch, *at)?,
                    millis: *millis,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Swipe {
                at,
                direction,
                percent,
                fingers,
            } => {
                let start = self.point(batch, *at)?;
                let by = self.swipe_by(window, *direction, *percent);
                let gesture = Gesture::Swipe {
                    at: start,
                    by,
                    fingers: *fingers,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Pinch { at, scale } => {
                let gesture = Gesture::Pinch {
                    at: self.point(batch, *at)?,
                    scale: *scale,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Rotate { at, degrees } => {
                let gesture = Gesture::Rotate {
                    at: self.point(batch, *at)?,
                    degrees: *degrees,
                };
                self.platform.gesture(window, &gesture, rules)
            }
            Step::Draw { within, strokes } => {
                let strokes = self.pen_points(batch, *within, strokes)?;
                let needed = pen_time(&strokes);
                if needed > batch.left() {
                    return Err(Refusal::new(
                        "too_long",
                        format!(
                            "not started: this drawing takes about {} s and the batch has {} s \
                             left; send it in a call of its own, split it, or raise limit",
                            needed.as_secs() + 1,
                            batch.left().as_secs()
                        ),
                    ));
                }
                self.platform
                    .gesture(window, &Gesture::Draw { strokes }, rules)
            }
            Step::Wait { .. } => unreachable!("handled above"),
        }?;
        // Typing and pasting return once the input is sent; the app may still
        // be working through it. Later steps that bypass the keyboard (invoke,
        // set, reads, pictures) would overtake it.
        if let Some(timing) = catch_up(step, done, batch.left()) {
            if !self.platform.wait_unchanged(front, timing) {
                return self.settled(watch, guard, settle, format!("{done}-busy"));
            }
        }
        self.settled(watch, guard, settle, done.to_string())
    }

    /// Waits for the UI to react, keeping the person's window in front.
    fn settled(
        &mut self,
        mut watch: Box<dyn crate::platform::Watch>,
        mut guard: Option<Box<dyn crate::platform::Guard>>,
        settle: Settle,
        rung: String,
    ) -> Result<String, Refusal> {
        if let Some(guard) = &mut guard {
            guard.check();
        }
        watch.settle(settle, &mut || {
            if let Some(guard) = &mut guard {
                guard.check();
            }
        });
        Ok(rung)
    }

    fn wait(&mut self, batch: &Batch<'_>, condition: &Condition, seconds: u64) -> Acted {
        let start = Instant::now();
        let limit = Duration::from_secs(seconds);
        let session = &batch.call.session;
        loop {
            let left = batch.left();
            let mut watch = self.platform.watch(batch.info.pid);
            if matches!(condition, Condition::Idle) {
                let quiet = watch.settle(
                    Settle {
                        minimum: Duration::from_millis(150),
                        gap: Duration::from_millis(300),
                        maximum: limit.min(left),
                    },
                    &mut || {},
                );
                self.refresh(session, batch.number, batch.info.id)
                    .map_err(|e| Refusal::new("gone", e))?;
                return if quiet {
                    Ok("idle")
                } else {
                    Err(Refusal::new("timeout", "still busy"))
                };
            }
            self.refresh(session, batch.number, batch.info.id)
                .map_err(|e| Refusal::new("gone", e))?;
            let memory = &self.session(session).memory;
            let met = match condition {
                Condition::Text(t) => memory.contains_text(batch.number, t),
                Condition::Gone(r) => memory.line(batch.number, *r).is_none_or(|l| l.hidden),
                Condition::For(r) => {
                    let r = match r.checked_sub(FIND_BASE) {
                        Some(i) => find::resolve(
                            memory.lines(batch.number),
                            &batch.finds[i as usize],
                            find::Match::Whole,
                        )
                        .ok(),
                        None => Some(*r),
                    };
                    r.and_then(|r| memory.line(batch.number, r))
                        .is_some_and(|l| !l.hidden && find::usable(l))
                }
                Condition::Idle => true,
            };
            if met {
                return Ok("waited");
            }
            if batch.control.as_ref().is_some_and(|c| c.stop_requested()) {
                self.stopped = true;
            }
            self.collect_replies();
            self.drive_guide();
            if self.stopped {
                return Err(Refusal::new("stopped", super::control::STOPPED));
            }
            if start.elapsed() >= limit || left.is_zero() {
                return Err(Refusal::new("timeout", "condition not met"));
            }
            watch.settle(
                Settle {
                    minimum: Duration::from_millis(100),
                    gap: Duration::from_millis(50),
                    maximum: Duration::from_millis(250),
                },
                &mut || {},
            );
        }
    }
}
