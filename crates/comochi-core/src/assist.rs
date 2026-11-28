//! The language of `assist`: showing and telling the person things, without
//! touching any app. Same forms as `act`: strings like `"arrow 5 'Click here'"`
//! or arrays like `["arrow", 5, "Click here"]`.

use crate::present::{Chime, Colours};
use crate::steps::{
    literal, no_descriptors, place_with, ref_of, split_target, split_word, tokens, whole, At,
    Resolve,
};
use serde_json::{json, Value};
use std::cell::RefCell;

/// Longest one call waits for the person's click; within client timeouts, and
/// short enough not to hold up other callers. Waiting longer is another call.
pub const MAX_WAIT_SECONDS: u64 = 20;
pub const MAX_ZOOM: f64 = 8.0;
pub const MAX_ENLARGE: f64 = 6.0;

const OPS: &str =
    "ops: highlight arrow spotlight focus label explain clear zoom enlarge colors speak read beep point wait";
/// Most controls one `focus` keeps bright.
pub const MAX_FOCUS: usize = 8;

/// What a step is about: an element, a pixel of the last picture, or the whole
/// window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    At(At),
    Window,
}

impl Spot {
    pub fn reference(self) -> Option<u32> {
        match self {
            Spot::At(at) => at.reference(),
            Spot::Window => None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Help {
    Highlight {
        spot: Spot,
        caption: Option<String>,
    },
    Arrow {
        spot: Spot,
        caption: Option<String>,
    },
    Spotlight {
        spot: Spot,
        caption: Option<String>,
    },
    Label {
        spot: Spot,
        text: String,
    },
    /// Plain words laid over something hard to understand.
    Explain {
        spot: Spot,
        text: String,
    },
    /// Dims everything but these.
    Focus(Vec<Spot>),
    /// Shows a control enlarged beside itself, live; `None` follows keyboard
    /// focus. A factor of 1 or less removes it.
    Enlarge {
        spot: Option<Spot>,
        factor: f64,
    },
    Clear,
    Zoom {
        level: f64,
        spot: Option<Spot>,
    },
    Colours(Colours),
    Speak(String),
    /// Reads an element's text aloud.
    Read(u32),
    Beep(Chime),
    /// Moves the pointer there to show where.
    Point(Spot),
    /// Waits until the person clicks inside it.
    WaitClick {
        spot: Spot,
        seconds: u64,
    },
}

fn spot(value: Option<&Value>, resolve: &RefCell<Resolve<'_>>) -> Option<Result<Spot, String>> {
    match value? {
        Value::String(s) if matches!(s.trim(), "w" | "window") => Some(Ok(Spot::Window)),
        other => place_with(Some(other), resolve).map(|r| r.map(Spot::At)),
    }
}

impl Help {
    pub fn parse(value: &Value) -> Result<Help, String> {
        Help::parse_with(value, &mut no_descriptors)
    }

    /// Parses a step, turning descriptors into refs with `resolve`.
    pub fn parse_with(value: &Value, resolve: Resolve<'_>) -> Result<Help, String> {
        let resolve = RefCell::new(resolve);
        match value {
            Value::String(text) => Help::from_tuple(&tuple_from_text(text)?, &resolve),
            Value::Array(list) => Help::from_tuple(list, &resolve),
            _ => Err("each step is a string like \"arrow 5 'Click here'\" or an array".into()),
        }
    }

    fn from_tuple(list: &[Value], resolve: &RefCell<Resolve<'_>>) -> Result<Help, String> {
        let op = list.first().and_then(Value::as_str).ok_or("missing op")?;
        let arg = |i: usize| list.get(i).filter(|v| !v.is_null());
        let target =
            |i: usize| spot(arg(i), resolve).unwrap_or_else(|| Err(format!("{op} needs a target")));
        let text = |i: usize| match arg(i) {
            Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
            Some(Value::Number(n)) => Ok(n.to_string()),
            _ => Err(format!("{op} needs text")),
        };
        let caption = |i: usize| arg(i).map(|_| text(i)).transpose();
        let most = match op {
            "clear" => 1,
            "speak" | "read" | "beep" | "point" | "colors" | "colours" => 2,
            "highlight" | "arrow" | "spotlight" | "label" | "explain" | "zoom" | "enlarge" => 3,
            "focus" => MAX_FOCUS + 1,
            "wait" => 4,
            _ => return Err(OPS.into()),
        };
        if list.len() > most {
            return Err(format!("too many values for {op}"));
        }
        Ok(match op {
            "highlight" => Help::Highlight {
                spot: target(1)?,
                caption: caption(2)?,
            },
            "arrow" => Help::Arrow {
                spot: target(1)?,
                caption: caption(2)?,
            },
            "spotlight" => Help::Spotlight {
                spot: target(1)?,
                caption: caption(2)?,
            },
            "label" => Help::Label {
                spot: target(1)?,
                text: text(2)?,
            },
            "clear" => Help::Clear,
            "explain" => Help::Explain {
                spot: target(1)?,
                text: text(2)?,
            },
            "focus" => {
                if list.len() < 2 {
                    return Err("focus needs the controls to keep bright".into());
                }
                Help::Focus((1..list.len()).map(&target).collect::<Result<_, _>>()?)
            }
            "enlarge" => {
                let off = arg(1).and_then(Value::as_str) == Some("off");
                let follow = arg(1).and_then(Value::as_str) == Some("focus");
                Help::Enlarge {
                    spot: if off || follow {
                        None
                    } else {
                        Some(target(1)?)
                    },
                    factor: if off {
                        1.0
                    } else {
                        arg(2)
                            .and_then(crate::steps::real)
                            .unwrap_or(2.5)
                            .clamp(1.5, MAX_ENLARGE)
                    },
                }
            }
            "zoom" => Help::Zoom {
                level: arg(1)
                    .and_then(crate::steps::real)
                    .ok_or("zoom needs a level such as 2, or 1 for normal")?
                    .clamp(1.0, MAX_ZOOM),
                spot: spot(arg(2), resolve).transpose()?,
            },
            "colors" | "colours" => Help::Colours(
                Colours::parse(&text(1)?)
                    .ok_or("colors is normal, invert, grayscale or contrast")?,
            ),
            "speak" => Help::Speak(text(1)?),
            "read" => Help::Read(ref_of(
                arg(1).ok_or("read needs a ref or a name")?,
                resolve,
            )?),
            "beep" => Help::Beep(match arg(1) {
                None => Chime::Info,
                Some(_) => {
                    Chime::parse(&text(1)?).ok_or("beep is info, done, attention or problem")?
                }
            }),
            "point" => Help::Point(target(1)?),
            _ => {
                if arg(1).and_then(Value::as_str) != Some("click") {
                    return Err("wait is `wait click <target> [seconds]`".into());
                }
                Help::WaitClick {
                    spot: target(2)?,
                    seconds: arg(3)
                        .and_then(whole)
                        .unwrap_or(MAX_WAIT_SECONDS)
                        .clamp(1, MAX_WAIT_SECONDS),
                }
            }
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Help::Highlight { .. } => "highlight",
            Help::Arrow { .. } => "arrow",
            Help::Spotlight { .. } => "spotlight",
            Help::Label { .. } => "label",
            Help::Focus(_) => "focus",
            Help::Explain { .. } => "explain",
            Help::Enlarge { .. } => "enlarge",
            Help::Clear => "clear",
            Help::Zoom { .. } => "zoom",
            Help::Colours(_) => "colors",
            Help::Speak(_) => "speak",
            Help::Read(_) => "read",
            Help::Beep(_) => "beep",
            Help::Point(_) => "point",
            Help::WaitClick { .. } => "wait",
        }
    }

    /// The place this step is about, if any.
    pub fn spot(&self) -> Option<Spot> {
        match self {
            Help::Highlight { spot, .. }
            | Help::Arrow { spot, .. }
            | Help::Spotlight { spot, .. }
            | Help::Label { spot, .. }
            | Help::Explain { spot, .. }
            | Help::Point(spot)
            | Help::WaitClick { spot, .. } => Some(*spot),
            Help::Zoom { spot, .. } | Help::Enlarge { spot, .. } => *spot,
            Help::Focus(spots) => spots.first().copied(),
            Help::Read(r) => Some(Spot::At(At::Ref(*r))),
            _ => None,
        }
    }
}

/// `arrow 5 'Click here'` into its array form: text goes last, as written.
fn tuple_from_text(text: &str) -> Result<Vec<Value>, String> {
    let (op, rest) = split_word(text.trim());
    if op.is_empty() {
        return Err("empty step".into());
    }
    let op = op.to_ascii_lowercase();
    let mut tuple = vec![json!(op)];
    match op.as_str() {
        "speak" => {
            if !rest.is_empty() {
                tuple.push(json!(literal(rest)?));
            }
        }
        "highlight" | "arrow" | "spotlight" | "label" | "explain" => {
            let (first, after) = split_target(rest);
            if !first.is_empty() {
                tuple.push(json!(first));
            }
            if !after.is_empty() {
                // `['caption']` is how optional text is written in help.
                let after = after
                    .strip_prefix('[')
                    .and_then(|a| a.strip_suffix(']'))
                    .map_or(after, str::trim);
                tuple.push(json!(literal(after)?));
            }
        }
        _ => tuple.extend(tokens(rest).into_iter().map(|w| json!(w))),
    }
    Ok(tuple)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Help {
        Help::parse(&json!(text)).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn strings_and_arrays_mean_the_same() {
        for (text, array) in [
            ("arrow 5 'Click Send'", json!(["arrow", 5, "Click Send"])),
            ("arrow 5 Click Send", json!(["arrow", 5, "Click Send"])),
            (
                "highlight 2 ['Type here']",
                json!(["highlight", 2, "Type here"]),
            ),
            ("highlight @10,20", json!(["highlight", [10, 20]])),
            (
                "spotlight w 'This window'",
                json!(["spotlight", "w", "This window"]),
            ),
            (
                "label @5,5 'Your inbox'",
                json!(["label", [5, 5], "Your inbox"]),
            ),
            ("zoom 2 7", json!(["zoom", 2, 7])),
            ("zoom 1", json!(["zoom", 1])),
            ("colors invert", json!(["colors", "invert"])),
            (
                "speak 'Now press the blue button'",
                json!(["speak", "Now press the blue button"]),
            ),
            ("read 9", json!(["read", 9])),
            ("beep done", json!(["beep", "done"])),
            ("point 3", json!(["point", 3])),
            ("wait click 3 15", json!(["wait", "click", 3, 15])),
            ("clear", json!(["clear"])),
        ] {
            assert_eq!(parse(text), Help::parse(&array).unwrap(), "{text}");
        }
    }

    #[test]
    fn limits_and_mistakes() {
        assert_eq!(
            parse("zoom 50"),
            Help::Zoom {
                level: MAX_ZOOM,
                spot: None
            }
        );
        assert_eq!(
            parse("wait click 3 9999"),
            Help::WaitClick {
                spot: Spot::At(At::Ref(3)),
                seconds: MAX_WAIT_SECONDS
            }
        );
        assert_eq!(parse("beep"), Help::Beep(Chime::Info));
        for bad in [
            "",
            "explode 3",
            "arrow",
            "label 3",
            "speak",
            "zoom",
            "colors pink",
            "wait 3",
            "beep loudly",
            "clear 3",
        ] {
            assert!(Help::parse(&json!(bad)).is_err(), "{bad}");
        }
    }
}
