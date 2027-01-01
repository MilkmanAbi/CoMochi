//! The language of `guide`: a procedure as steps the person does themselves.
//! Each step names a control and says what to do:
//!
//! `button:Save 'Press Save to keep your letter'`
//! `edit:"First name" 'Type your first name' done:typed`
//! `w 'Read the message, then press Next' done:next`
//!
//! A step is done when the person clicks the control (the default), types
//! into it, presses Next on the panel, when it goes away, or when some text
//! appears (`done:text:'Saved'`).
//!
//! As a list, a step may also say how CoMochi does it when asked to, as steps
//! for `act`: `["slider:Size", "Make it bigger", "typed", ["key right*5"]]`.
//! Without that, doing a step means clicking its control.

use crate::find::Find;
use crate::steps::{literal, pixel, split_target, tokens, whole, At};
use serde_json::Value;

/// Most steps in one guide.
pub const MAX_STEPS: usize = 30;
const MAX_SAY: usize = 200;

/// What a step is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Aim {
    Find(Find),
    Ref(u32),
    /// Pixels of the last picture.
    Pixel(f64, f64),
    /// The whole window.
    Window,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Click,
    Typed,
    Next,
    Gone,
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuideStep {
    pub aim: Aim,
    pub say: String,
    pub done: Done,
    /// Steps for `act` that do this one; empty for a click on the control.
    pub does: Vec<Value>,
}

fn aim(word: &str) -> Result<Aim, String> {
    let w = word.trim();
    if matches!(w, "w" | "window") {
        return Ok(Aim::Window);
    }
    if w.starts_with('@') {
        return match pixel(w)? {
            At::Pixel(x, y) => Ok(Aim::Pixel(x, y)),
            At::Ref(r) => Ok(Aim::Ref(r)),
        };
    }
    if let Some(r) = whole(&Value::String(w.into())) {
        return u32::try_from(r)
            .map(Aim::Ref)
            .map_err(|_| "no such ref".to_string());
    }
    Find::parse(w)
        .map(Aim::Find)
        .ok_or_else(|| "a step starts with what it is about: a name, a ref, @x,y or w".into())
}

fn done(word: &str) -> Result<Done, String> {
    let w = word.trim();
    Ok(match w {
        "click" => Done::Click,
        "typed" | "type" => Done::Typed,
        "next" => Done::Next,
        "gone" => Done::Gone,
        _ => match w.strip_prefix("text:") {
            Some(text) if !literal(text.trim())?.is_empty() => {
                Done::Text(literal(text.trim())?.to_string())
            }
            _ => return Err("done is click, typed, next, gone or text:'words'".into()),
        },
    })
}

impl GuideStep {
    pub fn parse(value: &Value) -> Result<GuideStep, String> {
        let does = match value.get(3) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(steps)) => steps.clone(),
            Some(_) => return Err("how to do a step is a list of steps for act".into()),
        };
        let (target, say, finish) = match value {
            Value::String(text) => {
                let (target, rest) = split_target(text.trim());
                let words = tokens(rest);
                let (say, finish) = match words.last() {
                    Some(last) if last.starts_with("done:") => {
                        let cut = rest.rfind(last.as_str()).unwrap_or(rest.len());
                        (rest[..cut].trim(), Some(last["done:".len()..].to_string()))
                    }
                    _ => (rest.trim(), None),
                };
                (target.to_string(), literal(say)?.to_string(), finish)
            }
            Value::Array(list) => {
                let text = |i: usize| list.get(i).and_then(Value::as_str);
                let target = match list.first() {
                    Some(Value::Number(n)) => n.to_string(),
                    _ => text(0)
                        .ok_or("a step starts with what it is about")?
                        .to_string(),
                };
                (
                    target,
                    text(1).unwrap_or_default().to_string(),
                    text(2).map(str::to_string),
                )
            }
            _ => return Err("each step is a string like \"button:Save 'Press Save'\"".into()),
        };
        let say = say.trim();
        if say.is_empty() {
            return Err("each step says what to do, in quotes".into());
        }
        if say.chars().count() > MAX_SAY {
            return Err(format!("say it in at most {MAX_SAY} characters"));
        }
        Ok(GuideStep {
            aim: aim(&target)?,
            say: say.to_string(),
            done: finish.as_deref().map_or(Ok(Done::Click), done)?,
            does,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(text: &str) -> GuideStep {
        GuideStep::parse(&json!(text)).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn steps_name_a_control_and_say_what_to_do() {
        let s = parse("button:Save 'Press Save to keep your letter'");
        assert_eq!(s.say, "Press Save to keep your letter");
        assert_eq!(s.done, Done::Click);
        assert!(matches!(s.aim, Aim::Find(ref f) if f.role == Some("button")));
        let s = parse("edit:\"First name\" 'Type your first name' done:typed");
        assert_eq!(s.done, Done::Typed);
        assert!(matches!(s.aim, Aim::Find(ref f) if f.name.as_deref() == Some("First name")));
        let s = parse("w 'Read this, then press Next' done:next");
        assert_eq!((s.aim, s.done), (Aim::Window, Done::Next));
        let s = parse("12 'Press here' done:text:'Saved'");
        assert_eq!((s.aim, s.done), (Aim::Ref(12), Done::Text("Saved".into())));
        assert_eq!(parse("@40,50 'Here'").aim, Aim::Pixel(40.0, 50.0));
        let array = GuideStep::parse(&json!(["Save", "Press Save", "click"])).unwrap();
        assert_eq!(array.say, "Press Save");
        assert!(array.does.is_empty());
        let slide = json!(["slider:Size", "Make it bigger", "typed", ["key right*5"]]);
        assert_eq!(
            GuideStep::parse(&slide).unwrap().does,
            [json!("key right*5")]
        );
        assert!(GuideStep::parse(&json!(["Save", "Press Save", "click", "x"])).is_err());
        for bad in ["", "Save", "Save 'x' done:later"] {
            assert!(GuideStep::parse(&json!(bad)).is_err(), "{bad}");
        }
    }
}
