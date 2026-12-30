//! The action language of `act`. A step is either a tuple such as
//! `["click", 3]` or a string such as `"click 3"`; both go through one parser,
//! so the command line and MCP accept exactly the same things.

use crate::find::Find;
use crate::platform::{Button, Direction, Modifiers};
use serde_json::{json, Value};
use std::cell::RefCell;

/// Turns a descriptor (`"Save"`, `button:Save`, `#id`) into a ref.
pub type Resolve<'a> = &'a mut dyn FnMut(&Find) -> Result<u32, String>;

/// For parsing without a window: descriptors are refused.
pub fn no_descriptors(find: &Find) -> Result<u32, String> {
    Err(format!("`{}` is not a ref", find.text))
}

pub const MAX_WAIT_SECONDS: u64 = 20;
/// Most presses of one key in one step.
pub const MAX_REPEAT: u32 = 50;

const OPS: &str = "ops: click type set key tab scroll select drag hover tap hold swipe pinch \
                   rotate draw invoke wait";
/// Most points in one `draw`.
pub const MAX_PEN_POINTS: usize = 120;

/// Where a step acts: an element, or a pixel of the last picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Ref(u32),
    /// Pixels of the last screenshot.
    Pixel(f64, f64),
}

impl At {
    pub fn reference(self) -> Option<u32> {
        match self {
            At::Ref(r) => Some(r),
            At::Pixel(..) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    Idle,
    Text(String),
    Gone(u32),
    /// A control is there and can be used. A descriptor stays unresolved
    /// until it appears, so `map_refs` leaves this one alone.
    For(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Click {
        at: At,
        button: Button,
        count: u32,
        /// Keys held during the click (`click 5 shift`).
        with: Modifiers,
    },
    /// Selects text from the start of `from` to the end of `to`.
    Select {
        from: u32,
        to: u32,
    },
    Type {
        target: Option<u32>,
        text: String,
    },
    Set {
        target: u32,
        value: String,
    },
    Key {
        combo: String,
        times: u32,
    },
    /// Moves keyboard focus to an element with Tab or Shift+Tab.
    Tab {
        target: u32,
    },
    Scroll {
        at: At,
        direction: Direction,
        /// 0 with an element: bring that element into view.
        pages: u32,
    },
    Drag {
        from: At,
        to: At,
        button: Button,
    },
    Hover {
        at: At,
        millis: u32,
    },
    /// Finger taps.
    Tap {
        at: At,
        count: u32,
    },
    /// Finger pressed and held: a right click on touch screens.
    Hold {
        at: At,
        millis: u32,
    },
    Swipe {
        at: At,
        direction: Direction,
        /// Of the window's size in that direction.
        percent: u32,
        fingers: u32,
    },
    /// Two fingers; above 1 spreads them (zooms in), below 1 closes them.
    Pinch {
        at: At,
        scale: f64,
    },
    Rotate {
        at: At,
        degrees: f64,
    },
    /// Pen strokes. Inside an element, points are percent of its box (0 to
    /// 100); otherwise they are pixels of the last picture.
    Draw {
        within: Option<u32>,
        strokes: Vec<Vec<(f64, f64)>>,
    },
    Invoke {
        target: u32,
        action: String,
    },
    Wait {
        condition: Condition,
        seconds: u64,
    },
}

/// A whole number, also accepted as a string: some agents quote numbers.
pub fn whole(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

pub(crate) fn real(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}

/// A ref, or a descriptor turned into one.
pub(crate) fn ref_of(value: &Value, resolve: &RefCell<Resolve<'_>>) -> Result<u32, String> {
    if let Some(r) = whole(value).and_then(|r| u32::try_from(r).ok()) {
        return Ok(r);
    }
    match value.as_str().and_then(Find::parse) {
        Some(find) => (resolve.borrow_mut())(&find),
        None => Err("a target is a ref number, a name such as \"Save\", or @x,y".into()),
    }
}

/// An element ref, a descriptor, `@x,y` or `[x,y]`.
pub(crate) fn place_with(
    value: Option<&Value>,
    resolve: &RefCell<Resolve<'_>>,
) -> Option<Result<At, String>> {
    Some(match value? {
        Value::Array(p) => match (p.first().and_then(real), p.get(1).and_then(real)) {
            (Some(x), Some(y)) => Ok(At::Pixel(x, y)),
            _ => Err("a pixel target is [x,y]".into()),
        },
        Value::String(s) if s.trim_start().starts_with('@') => pixel(s),
        other => ref_of(other, resolve).map(At::Ref),
    })
}

pub(crate) fn direction(value: Option<&Value>, default: Direction) -> Result<Direction, String> {
    match value.and_then(Value::as_str) {
        None => Ok(default),
        Some("up") => Ok(Direction::Up),
        Some("down") => Ok(Direction::Down),
        Some("left") => Ok(Direction::Left),
        Some("right") => Ok(Direction::Right),
        Some(other) => Err(format!("unknown direction {other}")),
    }
}

fn seconds_as_millis(value: Option<&Value>, default: f64, low: f64, high: f64) -> u32 {
    (value.and_then(real).unwrap_or(default).clamp(low, high) * 1000.0).round() as u32
}

impl Step {
    pub fn parse(value: &Value) -> Result<Step, String> {
        Step::parse_with(value, &mut no_descriptors)
    }

    /// Parses a step, turning descriptors into refs with `resolve`.
    pub fn parse_with(value: &Value, resolve: Resolve<'_>) -> Result<Step, String> {
        let resolve = RefCell::new(resolve);
        match value {
            Value::String(text) => Step::from_tuple(&tuple_from_text(text)?, &resolve),
            Value::Array(list) => Step::from_tuple(list, &resolve),
            _ => Err("each step is a string like \"click 3\" or an array".into()),
        }
    }

    fn from_tuple(list: &[Value], resolve: &RefCell<Resolve<'_>>) -> Result<Step, String> {
        let op = list.first().and_then(Value::as_str).ok_or("missing op")?;
        let arg = |i: usize| list.get(i).filter(|v| !v.is_null());
        let reference = |i: usize| match arg(i) {
            Some(v) => ref_of(v, resolve),
            None => Err(format!("{op} needs a ref number or a name")),
        };
        let target = |i: usize| {
            place_with(arg(i), resolve).unwrap_or_else(|| Err(format!("{op} needs a target")))
        };
        let text = |i: usize| match arg(i) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(Value::Number(n)) => Ok(n.to_string()),
            _ => Err(format!("{op} needs text")),
        };
        if op == "draw" {
            return draw(&list[1..], resolve);
        }
        if op == "click" {
            return click(list, resolve);
        }
        let most = match op {
            "swipe" => 5,
            "scroll" | "wait" | "drag" | "pinch" => 4,
            "type" | "set" | "invoke" | "hover" | "tap" | "hold" | "rotate" | "select" => 3,
            "key" | "tab" => 2,
            _ => return Err(OPS.into()),
        };
        if list.len() > most {
            return Err(format!("too many values for {op}"));
        }
        let button = |i: usize| match arg(i).and_then(Value::as_str) {
            None | Some("left") => Ok(Button::Left),
            Some("right") => Ok(Button::Right),
            Some(other) => Err(format!("unknown button {other}")),
        };
        Ok(match op {
            "select" => {
                let from = reference(1)?;
                Step::Select {
                    from,
                    to: match arg(2) {
                        Some(_) => reference(2)?,
                        None => from,
                    },
                }
            }
            "type" => {
                if list.len() == 2 {
                    Step::Type {
                        target: None,
                        text: text(1)?,
                    }
                } else {
                    let target = match arg(1) {
                        None => None,
                        Some(Value::String(s)) if s == "-" => None,
                        Some(_) => Some(reference(1)?),
                    };
                    Step::Type {
                        target,
                        text: text(2)?,
                    }
                }
            }
            "set" => Step::Set {
                target: reference(1)?,
                value: text(2)?,
            },
            "key" => {
                let combo = text(1)?;
                // `tab*5` presses Tab five times.
                match combo
                    .rsplit_once('*')
                    .map(|(k, n)| (k, n.trim().parse::<u32>()))
                {
                    Some((key, Ok(times))) if !key.is_empty() => Step::Key {
                        combo: key.trim().to_string(),
                        times: times.clamp(1, MAX_REPEAT),
                    },
                    _ => Step::Key { combo, times: 1 },
                }
            }
            "tab" => Step::Tab {
                target: reference(1)?,
            },
            "scroll" => {
                let at = target(1)?;
                // `scroll 7 0` (or `scroll 7 down 0`) brings 7 itself into view.
                let (direction_at, pages_at) = match arg(2).and_then(whole) {
                    Some(_) => (None, 2),
                    None => (arg(2), 3),
                };
                let pages = arg(pages_at).and_then(whole).unwrap_or(1).min(50) as u32;
                if pages == 0 && matches!(at, At::Pixel(..)) {
                    return Err("scroll 0 brings an element into view; give its ref".into());
                }
                Step::Scroll {
                    at,
                    direction: direction(direction_at, Direction::Down)?,
                    pages,
                }
            }
            "drag" => Step::Drag {
                from: target(1)?,
                to: target(2)?,
                button: button(3)?,
            },
            "hover" => Step::Hover {
                at: target(1)?,
                millis: seconds_as_millis(arg(2), 1.0, 0.2, 5.0),
            },
            "tap" => Step::Tap {
                at: target(1)?,
                count: arg(2).and_then(whole).unwrap_or(1).clamp(1, 3) as u32,
            },
            "hold" => Step::Hold {
                at: target(1)?,
                millis: seconds_as_millis(arg(2), 1.0, 0.3, 5.0),
            },
            "swipe" => Step::Swipe {
                at: target(1)?,
                direction: direction(arg(2), Direction::Left)?,
                percent: arg(3).and_then(whole).unwrap_or(40).clamp(5, 90) as u32,
                fingers: arg(4).and_then(whole).unwrap_or(1).clamp(1, 4) as u32,
            },
            "pinch" => {
                let factor = arg(3).and_then(real).unwrap_or(2.0).clamp(1.1, 5.0);
                let scale = match arg(2).and_then(Value::as_str) {
                    None | Some("out") => factor,
                    Some("in") => 1.0 / factor,
                    Some(other) => return Err(format!("pinch is in or out, not {other}")),
                };
                Step::Pinch {
                    at: target(1)?,
                    scale,
                }
            }
            "rotate" => Step::Rotate {
                at: target(1)?,
                degrees: arg(2)
                    .and_then(real)
                    .ok_or("rotate needs degrees")?
                    .clamp(-360.0, 360.0),
            },
            "invoke" => Step::Invoke {
                target: reference(1)?,
                action: text(2)?,
            },
            _ => {
                let kind = arg(1).and_then(Value::as_str).unwrap_or("idle");
                let (condition, seconds_at) = match kind {
                    "idle" => (Condition::Idle, 2),
                    "text" => (Condition::Text(text(2)?), 3),
                    "gone" => (Condition::Gone(reference(2)?), 3),
                    "for" => (Condition::For(reference(2)?), 3),
                    _ => return Err("wait is idle, text, gone or for".into()),
                };
                Step::Wait {
                    condition,
                    seconds: arg(seconds_at)
                        .and_then(whole)
                        .unwrap_or(5)
                        .clamp(1, MAX_WAIT_SECONDS),
                }
            }
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Step::Click { .. } => "click",
            Step::Select { .. } => "select",
            Step::Type { .. } => "type",
            Step::Set { .. } => "set",
            Step::Key { .. } => "key",
            Step::Tab { .. } => "tab",
            Step::Scroll { .. } => "scroll",
            Step::Drag { .. } => "drag",
            Step::Hover { .. } => "hover",
            Step::Tap { .. } => "tap",
            Step::Hold { .. } => "hold",
            Step::Swipe { .. } => "swipe",
            Step::Pinch { .. } => "pinch",
            Step::Rotate { .. } => "rotate",
            Step::Draw { .. } => "draw",
            Step::Invoke { .. } => "invoke",
            Step::Wait { .. } => "wait",
        }
    }

    /// The (first) ref this step needs, if any.
    pub fn target(&self) -> Option<u32> {
        match self {
            Step::Click { at, .. }
            | Step::Scroll { at, .. }
            | Step::Hover { at, .. }
            | Step::Tap { at, .. }
            | Step::Hold { at, .. }
            | Step::Swipe { at, .. }
            | Step::Pinch { at, .. }
            | Step::Rotate { at, .. } => at.reference(),
            Step::Drag { from, to, .. } => from.reference().or(to.reference()),
            Step::Select { from, .. } => Some(*from),
            Step::Type { target, .. } => *target,
            Step::Draw { within, .. } => *within,
            Step::Set { target, .. } | Step::Tab { target } | Step::Invoke { target, .. } => {
                Some(*target)
            }
            Step::Wait {
                condition: Condition::Gone(r),
                ..
            } => Some(*r),
            _ => None,
        }
    }

    /// Steps that need the real pointer or a finger, so the window in front.
    pub fn needs_real_input(&self) -> bool {
        matches!(
            self,
            Step::Drag { .. }
                | Step::Hover { .. }
                | Step::Tap { .. }
                | Step::Hold { .. }
                | Step::Swipe { .. }
                | Step::Pinch { .. }
                | Step::Rotate { .. }
                | Step::Draw { .. }
        )
    }

    /// The same step with every ref passed through `f`.
    pub fn map_refs(&self, f: &mut dyn FnMut(u32) -> Result<u32, String>) -> Result<Step, String> {
        fn at(a: &mut At, f: &mut dyn FnMut(u32) -> Result<u32, String>) -> Result<(), String> {
            if let At::Ref(r) = a {
                *r = f(*r)?;
            }
            Ok(())
        }
        let mut step = self.clone();
        match &mut step {
            Step::Click { at: a, .. }
            | Step::Scroll { at: a, .. }
            | Step::Hover { at: a, .. }
            | Step::Tap { at: a, .. }
            | Step::Hold { at: a, .. }
            | Step::Swipe { at: a, .. }
            | Step::Pinch { at: a, .. }
            | Step::Rotate { at: a, .. } => at(a, f)?,
            Step::Drag { from, to, .. } => {
                at(from, f)?;
                at(to, f)?;
            }
            Step::Select { from, to } => {
                *from = f(*from)?;
                *to = f(*to)?;
            }
            Step::Type {
                target: Some(r), ..
            }
            | Step::Draw {
                within: Some(r), ..
            }
            | Step::Set { target: r, .. }
            | Step::Tab { target: r }
            | Step::Invoke { target: r, .. }
            | Step::Wait {
                condition: Condition::Gone(r),
                ..
            } => *r = f(*r)?,
            _ => {}
        }
        Ok(step)
    }

    /// For failure messages, without repeating any typed text.
    pub fn describe(&self) -> String {
        match self.target() {
            Some(r) => format!("{} {r}", self.name()),
            None => self.name().to_string(),
        }
    }
}

/// `click 3`, `click @x,y right`, `click 3 left 2`, `click @x,y shift`: after
/// the target, in any order, a button, a count (2 double-clicks, 3 selects a
/// paragraph) and keys to hold.
fn click(list: &[Value], resolve: &RefCell<Resolve<'_>>) -> Result<Step, String> {
    let at = place_with(list.get(1).filter(|v| !v.is_null()), resolve)
        .unwrap_or_else(|| Err("click needs a target".into()))?;
    if list.len() > 6 {
        return Err("too many values for click".into());
    }
    let mut button = None;
    let mut count = None;
    let mut with = Modifiers::default();
    for value in &list[2..] {
        if let Some(n) = whole(value) {
            if count.replace(n.clamp(1, 3) as u32).is_some() {
                return Err("click takes one count".into());
            }
            continue;
        }
        match value.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("left") if button.is_none() => button = Some(Button::Left),
            Some("right") if button.is_none() => button = Some(Button::Right),
            Some("shift") => with.shift = true,
            Some("ctrl" | "control") => with.ctrl = true,
            Some(other) => {
                return Err(format!(
                    "click takes left or right, a count, shift and ctrl, not {other}"
                ))
            }
            None => return Err("click takes left or right, a count, shift and ctrl".into()),
        }
    }
    Ok(Step::Click {
        at,
        button: button.unwrap_or(Button::Left),
        count: count.unwrap_or(1),
        with,
    })
}

/// `draw 7 10,50 40,20 | 60,20 90,50`: strokes split by `|`; a leading ref
/// makes the points percent of that element's box.
fn draw(items: &[Value], resolve: &RefCell<Resolve<'_>>) -> Result<Step, String> {
    let usage =
        "draw is `draw <ref> x,y x,y ...` (percent of the element) or `draw @x,y @x,y ...` \
                 (picture pixels); `|` starts a new stroke";
    let mut items = items.iter().peekable();
    // The element: a ref, or a descriptor (a word that is not a point).
    let names_element = |v: &Value| match v {
        Value::Number(_) => true,
        Value::String(s) => {
            let s = s.trim();
            s != "|" && !s.starts_with('@') && (!s.contains(',') || Find::explicit(s))
        }
        _ => false,
    };
    let within = match items.peek() {
        Some(v) if names_element(v) => Some(ref_of(items.next().expect("peeked"), resolve)?),
        _ => None,
    };
    let mut strokes: Vec<Vec<(f64, f64)>> = vec![Vec::new()];
    for item in items {
        let point = match item {
            Value::String(s) if s.trim() == "|" => {
                if strokes.last().is_some_and(|s| !s.is_empty()) {
                    strokes.push(Vec::new());
                }
                continue;
            }
            Value::String(s) => match pixel(s) {
                Ok(At::Pixel(x, y)) => (x, y),
                _ => return Err(usage.into()),
            },
            Value::Array(p) => match (p.first().and_then(real), p.get(1).and_then(real)) {
                (Some(x), Some(y)) => (x, y),
                _ => return Err(usage.into()),
            },
            _ => return Err(usage.into()),
        };
        if within.is_some() && !(0.0..=100.0).contains(&point.0)
            || within.is_some() && !(0.0..=100.0).contains(&point.1)
        {
            return Err("points inside an element are percent, 0 to 100".into());
        }
        strokes.last_mut().expect("a stroke").push(point);
    }
    strokes.retain(|s| !s.is_empty());
    let points: usize = strokes.iter().map(Vec::len).sum();
    if points == 0 {
        return Err(usage.into());
    }
    if points > MAX_PEN_POINTS {
        return Err(format!("at most {MAX_PEN_POINTS} points in one draw"));
    }
    Ok(Step::Draw { within, strokes })
}

pub(crate) fn pixel(text: &str) -> Result<At, String> {
    let bad = || "a pixel target is @x,y".to_string();
    let (x, y) = text
        .trim()
        .trim_start_matches('@')
        .split_once(',')
        .ok_or_else(bad)?;
    match (x.trim().parse::<f64>(), y.trim().parse::<f64>()) {
        (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() => Ok(At::Pixel(x, y)),
        _ => Err(bad()),
    }
}
/// Words, keeping quoted parts together: `click "Save as"` has two.
pub(crate) fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(q) => {
                word.push(c);
                if c == q {
                    quote = None;
                }
            }
            None if c.is_whitespace() => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            None => {
                if c == '"' || (c == '\'' && (word.is_empty() || word.ends_with(':'))) {
                    quote = Some(c);
                }
                word.push(c);
            }
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// Whether a step is optional (`try click "Accept"`), and the step itself.
/// An optional step that finds nothing to act on is skipped, so one batch can
/// deal with a banner that may or may not be there.
pub fn optional(value: &Value) -> (bool, Value) {
    match value {
        Value::String(text) => {
            let (first, rest) = split_word(text);
            if first.eq_ignore_ascii_case("try") {
                return (true, json!(rest));
            }
        }
        Value::Array(list) if list.first().and_then(Value::as_str) == Some("try") => {
            return (true, Value::Array(list[1..].to_vec()));
        }
        _ => {}
    }
    (false, value.clone())
}

/// The first word, kept whole if quoted, and what follows it.
pub(crate) fn split_target(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let first = tokens(text).into_iter().next().unwrap_or_default();
    let end = first.len().min(text.len());
    (&text[..end], text[end..].trim_start())
}

/// The first word, and what follows it.
pub(crate) fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (text, ""),
    }
}

/// Free text exactly as written, so Windows paths and quotes inside it survive.
/// One pair of outer quotes is removed; there are no escapes. Line breaks and
/// tabs need the array form.
pub(crate) fn literal(text: &str) -> Result<&str, String> {
    match text.chars().next() {
        Some(quote @ ('\'' | '"')) => text[1..]
            .strip_suffix(quote)
            .ok_or_else(|| "a quote is not closed".into()),
        _ => Ok(text),
    }
}

/// `'Saved ok' 9` into the text and the seconds. Without quotes a trailing
/// number belongs to the text.
fn trailing_seconds(text: &str) -> (&str, Option<&str>) {
    if let Some(quote @ ('\'' | '"')) = text.chars().next() {
        if let Some(end) = text.rfind(quote).filter(|&end| end > 0) {
            let after = text[end + 1..].trim();
            if after.parse::<u64>().is_ok() {
                return (&text[..=end], Some(after));
            }
        }
    }
    (text, None)
}

/// `type 4 'hello world'` and friends into their array forms.
fn tuple_from_text(text: &str) -> Result<Vec<Value>, String> {
    let (op, rest) = split_word(text.trim());
    if op.is_empty() {
        return Err("empty step".into());
    }
    let op = op.to_ascii_lowercase();
    let mut tuple = vec![json!(op)];
    let words = |tuple: &mut Vec<Value>, text: &str| {
        tuple.extend(tokens(text).into_iter().map(|w| json!(w)));
    };
    match op.as_str() {
        // `type 4 text` has a target; `type text` goes to whatever has focus.
        "type" => {
            let (first, after) = split_target(rest);
            if !after.is_empty()
                && (first == "-" || first.parse::<u32>().is_ok() || Find::explicit(first))
            {
                tuple.push(json!(first));
                tuple.push(json!(literal(after)?));
            } else if !rest.is_empty() {
                tuple.push(json!(literal(rest)?));
            }
        }
        "set" => {
            let (first, after) = split_target(rest);
            words(&mut tuple, first);
            if !after.is_empty() {
                tuple.push(json!(literal(after)?));
            }
        }
        // `key ctrl + s` reads as `ctrl+s`.
        "key" if !rest.is_empty() => {
            tuple.push(json!(rest.split_whitespace().collect::<String>()));
        }
        "wait" => {
            let (kind, after) = split_word(rest);
            words(&mut tuple, kind);
            if kind == "text" && !after.is_empty() {
                let (body, seconds) = trailing_seconds(after);
                tuple.push(json!(literal(body)?));
                tuple.extend(seconds.map(|s| json!(s)));
            } else {
                words(&mut tuple, after);
            }
        }
        _ => words(&mut tuple, rest),
    }
    Ok(tuple)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Step {
        Step::parse(&json!(text)).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn strings_and_tuples_mean_the_same() {
        for (text, tuple) in [
            ("click 3", json!(["click", 3])),
            ("click 3 right", json!(["click", 3, "right"])),
            ("click @120,80", json!(["click", [120, 80]])),
            ("type 4 'hello world'", json!(["type", 4, "hello world"])),
            ("type 4 hello world", json!(["type", 4, "hello world"])),
            ("type 'hi'", json!(["type", "hi"])),
            ("type - 'hi'", json!(["type", null, "hi"])),
            ("set 4 'a \"b\" c'", json!(["set", 4, "a \"b\" c"])),
            ("key ctrl+s", json!(["key", "ctrl+s"])),
            ("key tab*5", json!(["key", "tab*5"])),
            ("tab 12", json!(["tab", 12])),
            (
                "scroll @300,200 up 3",
                json!(["scroll", [300, 200], "up", 3]),
            ),
            ("drag 3 @400,200", json!(["drag", 3, [400, 200]])),
            (
                "drag @1,2 @3,4 right",
                json!(["drag", [1, 2], [3, 4], "right"]),
            ),
            ("hover 7 2", json!(["hover", 7, 2])),
            ("tap @10,20 2", json!(["tap", [10, 20], 2])),
            ("hold 4 1.5", json!(["hold", 4, 1.5])),
            ("swipe 4 left 60 2", json!(["swipe", 4, "left", 60, 2])),
            ("pinch @50,50 in 3", json!(["pinch", [50, 50], "in", 3])),
            ("rotate 4 -90", json!(["rotate", 4, -90])),
            ("scroll 7 down 2", json!(["scroll", 7, "down", 2])),
            ("invoke 5 expand", json!(["invoke", 5, "expand"])),
            (
                "wait text 'Saved ok' 9",
                json!(["wait", "text", "Saved ok", 9]),
            ),
            ("wait gone 3", json!(["wait", "gone", 3])),
            ("wait", json!(["wait"])),
        ] {
            assert_eq!(parse(text), Step::parse(&tuple).unwrap(), "{text}");
        }
    }

    #[test]
    fn clicks_take_a_button_a_count_and_held_keys_in_any_order() {
        let click = |at, button, count, shift, ctrl| Step::Click {
            at,
            button,
            count,
            with: Modifiers { shift, ctrl },
        };
        assert_eq!(
            parse("click 3"),
            click(At::Ref(3), Button::Left, 1, false, false)
        );
        assert_eq!(
            parse("click 3 left 2"),
            click(At::Ref(3), Button::Left, 2, false, false)
        );
        assert_eq!(
            parse("click 3 2"),
            click(At::Ref(3), Button::Left, 2, false, false)
        );
        assert_eq!(
            parse("click @5,6 shift"),
            click(At::Pixel(5.0, 6.0), Button::Left, 1, true, false)
        );
        assert_eq!(
            parse("click 3 ctrl right"),
            click(At::Ref(3), Button::Right, 1, false, true)
        );
        assert_eq!(
            Step::parse(&json!(["click", 3, "shift", "ctrl", 3])).unwrap(),
            click(At::Ref(3), Button::Left, 3, true, true)
        );
        for bad in ["click 3 alt", "click 3 left right", "click 3 2 2", "click"] {
            assert!(Step::parse(&json!(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn select_and_scrolling_an_element_into_view() {
        assert_eq!(parse("select 4"), Step::Select { from: 4, to: 4 });
        assert_eq!(parse("select 4 9"), Step::Select { from: 4, to: 9 });
        let into_view = Step::Scroll {
            at: At::Ref(7),
            direction: Direction::Down,
            pages: 0,
        };
        assert_eq!(parse("scroll 7 0"), into_view);
        assert_eq!(parse("scroll 7 down 0"), into_view);
        assert_eq!(
            parse("scroll 7 3"),
            Step::Scroll {
                at: At::Ref(7),
                direction: Direction::Down,
                pages: 3,
            }
        );
        assert!(Step::parse(&json!("scroll @1,2 0")).is_err());
    }

    #[test]
    fn text_is_literal_so_paths_spaces_and_quotes_survive() {
        let typed = |text: &str| Step::Type {
            target: None,
            text: text.into(),
        };
        assert_eq!(parse("type '42'"), typed("42"));
        assert_eq!(parse("type 42"), typed("42"));
        assert_eq!(
            parse("type 'he said 'hi' twice'"),
            typed("he said 'hi' twice")
        );
        assert_eq!(parse("type don't stop"), typed("don't stop"));
        assert_eq!(parse("type '  two  spaces  '"), typed("  two  spaces  "));
        for path in [r"C:\temp\new\", r"\\host\share", r"a\'b"] {
            assert_eq!(
                parse(&format!("set 2 '{path}'")),
                Step::Set {
                    target: 2,
                    value: path.into()
                }
            );
        }
        // Control characters come through the array form.
        assert_eq!(
            Step::parse(&json!(["type", "a\nb"])).unwrap(),
            typed("a\nb")
        );
        // Without quotes a trailing number is part of the awaited text.
        assert_eq!(
            parse("wait text Page 2"),
            Step::Wait {
                condition: Condition::Text("Page 2".into()),
                seconds: 5
            }
        );
    }

    #[test]
    fn repeats_gestures_and_their_limits() {
        assert_eq!(
            parse("key tab*5"),
            Step::Key {
                combo: "tab".into(),
                times: 5
            }
        );
        assert_eq!(
            parse("key shift+tab * 500"),
            Step::Key {
                combo: "shift+tab".into(),
                times: MAX_REPEAT
            }
        );
        assert_eq!(
            parse("key *"),
            Step::Key {
                combo: "*".into(),
                times: 1
            }
        );
        assert_eq!(
            parse("pinch 3"),
            Step::Pinch {
                at: At::Ref(3),
                scale: 2.0
            }
        );
        assert_eq!(
            parse("pinch 3 in 4"),
            Step::Pinch {
                at: At::Ref(3),
                scale: 0.25
            }
        );
        assert_eq!(
            parse("hold 3 60"),
            Step::Hold {
                at: At::Ref(3),
                millis: 5000
            }
        );
        assert_eq!(parse("drag @1,2 9").target(), Some(9));
        assert!(parse("swipe 2").needs_real_input());
        assert!(!parse("scroll 2").needs_real_input());
    }

    #[test]
    fn quoted_numbers_from_agents_are_accepted() {
        assert_eq!(
            Step::parse(&json!(["click", "3"])).unwrap(),
            parse("click 3")
        );
    }

    #[test]
    fn mistakes_are_explained() {
        for bad in [
            "",
            "teleport 1",
            "click",
            "click banana",
            "click @1",
            "type 3 'unclosed",
            "wait soon",
            "click 1 middle",
            "drag 3",
            "tab @1,2",
            "pinch 3 sideways",
            "rotate 3",
            "swipe 3 diagonal",
        ] {
            assert!(Step::parse(&json!(bad)).is_err(), "{bad}");
        }
        assert!(Step::parse(&json!(7)).is_err());
        assert!(Step::parse(&json!(["click", 1, "left", 1, 2])).is_err());
    }

    #[test]
    fn pen_strokes_inside_an_element_or_on_the_picture() {
        assert_eq!(
            parse("draw 7 10,50 40,20 | 60,20 90,50"),
            Step::Draw {
                within: Some(7),
                strokes: vec![
                    vec![(10.0, 50.0), (40.0, 20.0)],
                    vec![(60.0, 20.0), (90.0, 50.0)]
                ],
            }
        );
        assert_eq!(
            Step::parse(&json!(["draw", [5, 6], [7, 8]])).unwrap(),
            Step::Draw {
                within: None,
                strokes: vec![vec![(5.0, 6.0), (7.0, 8.0)]],
            }
        );
        assert_eq!(
            parse("draw @5,6 @7,8"),
            Step::parse(&json!(["draw", [5, 6], [7, 8]])).unwrap()
        );
        assert!(parse("draw 3 50,50").needs_real_input());
        assert_eq!(parse("draw 3 50,50").target(), Some(3));
        for bad in [
            "draw",
            "draw 3",
            "draw 3 150,20",
            "draw 3 | |",
            "draw hello",
        ] {
            assert!(Step::parse(&json!(bad)).is_err(), "{bad}");
        }
    }
}
