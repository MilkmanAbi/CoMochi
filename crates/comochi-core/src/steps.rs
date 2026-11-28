//! The action language of `act`. A step is either a tuple such as
//! `["click", 3]` or a string such as `"click 3"`; both go through one parser,
//! so the command line and MCP accept exactly the same things.

use crate::platform::{Button, Direction};
use serde_json::{json, Value};

pub const MAX_WAIT_SECONDS: u64 = 20;

const OPS: &str = "ops: click type set key scroll invoke wait";

#[derive(Debug, PartialEq)]
pub enum At {
    Ref(u32),
    /// Pixels of the last screenshot.
    Pixel(f64, f64),
}

#[derive(Debug, PartialEq)]
pub enum Condition {
    Idle,
    Text(String),
    Gone(u32),
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Click {
        at: At,
        button: Button,
        count: u32,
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
    },
    Scroll {
        target: u32,
        direction: Direction,
        pages: u32,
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

fn real(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}

impl Step {
    pub fn parse(value: &Value) -> Result<Step, String> {
        match value {
            Value::String(text) => Step::from_tuple(&tuple_from_text(text)?),
            Value::Array(list) => Step::from_tuple(list),
            _ => Err("each step is a string like \"click 3\" or an array".into()),
        }
    }

    fn from_tuple(list: &[Value]) -> Result<Step, String> {
        let op = list.first().and_then(Value::as_str).ok_or("missing op")?;
        let arg = |i: usize| list.get(i).filter(|v| !v.is_null());
        let reference = |i: usize| {
            arg(i)
                .and_then(whole)
                .and_then(|r| u32::try_from(r).ok())
                .ok_or_else(|| format!("{op} needs a ref number"))
        };
        let text = |i: usize| match arg(i) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(Value::Number(n)) => Ok(n.to_string()),
            _ => Err(format!("{op} needs text")),
        };
        let most = match op {
            "click" | "scroll" | "wait" => 4,
            "type" | "set" | "invoke" => 3,
            "key" => 2,
            _ => return Err(OPS.into()),
        };
        if list.len() > most {
            return Err(format!("too many values for {op}"));
        }
        Ok(match op {
            "click" => {
                let at = match arg(1) {
                    Some(Value::Array(p)) => {
                        match (p.first().and_then(real), p.get(1).and_then(real)) {
                            (Some(x), Some(y)) => At::Pixel(x, y),
                            _ => return Err("a pixel target is [x,y]".into()),
                        }
                    }
                    Some(Value::String(s)) if s.starts_with('@') => pixel(s)?,
                    _ => At::Ref(reference(1)?),
                };
                let button = match arg(2).and_then(Value::as_str) {
                    None | Some("left") => Button::Left,
                    Some("right") => Button::Right,
                    Some(other) => return Err(format!("unknown button {other}")),
                };
                let count = arg(3).and_then(whole).unwrap_or(1).clamp(1, 3) as u32;
                Step::Click { at, button, count }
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
            "key" => Step::Key { combo: text(1)? },
            "scroll" => Step::Scroll {
                target: reference(1)?,
                direction: match arg(2).and_then(Value::as_str) {
                    Some("up") => Direction::Up,
                    None | Some("down") => Direction::Down,
                    Some("left") => Direction::Left,
                    Some("right") => Direction::Right,
                    Some(other) => return Err(format!("unknown direction {other}")),
                },
                pages: arg(3).and_then(whole).unwrap_or(1).clamp(1, 50) as u32,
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
                    _ => return Err("wait is idle, text or gone".into()),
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
            Step::Type { .. } => "type",
            Step::Set { .. } => "set",
            Step::Key { .. } => "key",
            Step::Scroll { .. } => "scroll",
            Step::Invoke { .. } => "invoke",
            Step::Wait { .. } => "wait",
        }
    }

    /// The ref this step needs, if any.
    pub fn target(&self) -> Option<u32> {
        match self {
            Step::Click { at: At::Ref(r), .. } => Some(*r),
            Step::Type { target, .. } => *target,
            Step::Set { target, .. }
            | Step::Scroll { target, .. }
            | Step::Invoke { target, .. } => Some(*target),
            Step::Wait {
                condition: Condition::Gone(r),
                ..
            } => Some(*r),
            _ => None,
        }
    }

    /// For failure messages, without repeating any typed text.
    pub fn describe(&self) -> String {
        match self.target() {
            Some(r) => format!("{} {r}", self.name()),
            None => self.name().to_string(),
        }
    }
}

fn pixel(text: &str) -> Result<At, String> {
    let bad = || "a pixel target is @x,y".to_string();
    let (x, y) = text
        .trim_start_matches('@')
        .split_once(',')
        .ok_or_else(bad)?;
    match (x.trim().parse::<f64>(), y.trim().parse::<f64>()) {
        (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() => Ok(At::Pixel(x, y)),
        _ => Err(bad()),
    }
}

/// The first word, and what follows it.
fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (text, ""),
    }
}

/// Free text exactly as written, so Windows paths and quotes inside it survive.
/// One pair of outer quotes is removed; there are no escapes. Line breaks and
/// tabs need the array form.
fn literal(text: &str) -> Result<&str, String> {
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
        tuple.extend(text.split_whitespace().map(|w| json!(w)));
    };
    match op.as_str() {
        // `type 4 text` has a target; `type text` goes to whatever has focus.
        "type" => {
            let (first, after) = split_word(rest);
            if !after.is_empty() && (first == "-" || first.parse::<u32>().is_ok()) {
                tuple.push(json!(first));
                tuple.push(json!(literal(after)?));
            } else if !rest.is_empty() {
                tuple.push(json!(literal(rest)?));
            }
        }
        "set" => {
            let (first, after) = split_word(rest);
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
        ] {
            assert!(Step::parse(&json!(bad)).is_err(), "{bad}");
        }
        assert!(Step::parse(&json!(7)).is_err());
        assert!(Step::parse(&json!(["click", 1, "left", 1, 2])).is_err());
    }
}
