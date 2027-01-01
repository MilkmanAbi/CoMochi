//! The mochi's tasks: real things on this PC, as steps for `guide`. The same
//! steps serve everyone; only how many of them CoMochi does itself differs.
//!
//! They name the controls of Windows 11's Settings in English. In another
//! language the guide says it cannot find them, and presses nothing.

use comochi_proto::method;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_SHOWNORMAL};

/// Presses of one key that one step may hold.
const KEYS: u32 = 50;
/// Settings can be slow to open the first time.
const OPENS: Duration = Duration::from_secs(10);
/// After this long without the way from the start, go straight to the page.
const SHORTCUT: Duration = Duration::from_secs(4);
/// Windows saves a setting a moment after it is changed.
const SAVES: Duration = Duration::from_secs(5);
/// The person may be asked whether the app may be used.
const ANSWERS: Duration = Duration::from_secs(90);

type Call<'a> = &'a dyn Fn(&str, Value) -> Result<String, String>;

struct Task {
    id: &'static str,
    name: &'static str,
    /// Words that mean this task when typed.
    words: &'static [&'static str],
    /// What each step did, for the list at the end.
    did: &'static [&'static str],
    end: &'static str,
    /// The button that puts it back.
    undo: Option<&'static str>,
}

const TASKS: [Task; 4] = [
    Task {
        id: "words",
        name: "Make the words bigger",
        words: &["word", "text", "font", "letter", "read"],
        did: &[
            "Opened Accessibility",
            "Opened Text size",
            "Moved the slider",
            "Pressed Apply",
        ],
        end: "The words are bigger now.",
        undo: Some("Put the words back as they were"),
    },
    Task {
        id: "pointer",
        name: "Make the mouse pointer bigger",
        words: &["mouse", "pointer", "cursor", "arrow"],
        did: &[
            "Opened Accessibility",
            "Opened Mouse pointer and touch",
            "Moved the size slider",
        ],
        end: "The pointer is bigger now.",
        undo: Some("Put the pointer back as it was"),
    },
    Task {
        id: "captions",
        name: "Show what people say as words",
        words: &["caption", "subtitle", "hear", "sound", "say"],
        did: &[
            "Opened Accessibility",
            "Opened Captions",
            "Turned on Live captions",
        ],
        end: "Live captions are on. The first time, Windows asks you a question before it starts.",
        undo: Some("Turn captions off"),
    },
    Task {
        id: "email",
        name: "Practise sending a photo",
        words: &["photo", "picture", "mail", "send", "practi"],
        did: &[
            "Pressed Reply",
            "Wrote a message",
            "Added a photo",
            "Pressed Send",
        ],
        end: "You sent the practice email. Nothing left your computer.",
        undo: None,
    },
];

fn task(id: &str) -> Result<&'static Task, String> {
    TASKS
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("no task is called {id}"))
}

/// What the page shows of them.
pub fn list() -> Value {
    TASKS
        .iter()
        .map(|t| json!({"id": t.id, "name": t.name, "words": t.words, "did": t.did, "end": t.end, "undo": t.undo}))
        .collect()
}

fn number(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    // SAFETY: the value is four bytes, as said.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    }
    .is_ok()
    .then_some(value)
}

/// How the setting a task changes is now, and the most it can be: text size in
/// percent, or the pointer's size from 1 to 15.
fn now(id: &str) -> Option<(u32, u32)> {
    match id {
        "words" => {
            let size = number(
                w!(r"Software\Microsoft\Accessibility"),
                w!("TextScaleFactor"),
            );
            Some((size.unwrap_or(100).clamp(100, 225), 225))
        }
        "pointer" => {
            let size = number(w!(r"Control Panel\Cursors"), w!("CursorBaseSize")).unwrap_or(32);
            Some((size.saturating_sub(16).div_euclid(16).clamp(1, 15), 15))
        }
        _ => None,
    }
}

fn captions_on() -> bool {
    // SAFETY: a question about windows by class.
    unsafe { FindWindowW(w!("LiveCaptionsDesktopWindow"), None) }.is_ok_and(|w| !w.is_invalid())
}

/// A slider put this many steps above its least, with the keys all of them
/// obey. Counting from the end, not from where it is: Windows saves a slider's
/// value a moment late, so where it is can be old news.
fn slide(name: &str, mut up: u32) -> Value {
    let mut steps = vec![json!(format!("tab slider:'{name}'")), json!("key home")];
    while up > 0 {
        let some = up.min(KEYS);
        steps.push(json!(format!("key right*{some}")));
        up -= some;
    }
    Value::Array(steps)
}

/// Whether the setting really is what the task was for, as Windows has it.
/// Nothing to check counts as so.
pub fn check(request: &Value) -> Result<String, String> {
    let id = request["task"].as_str().unwrap_or_default();
    let before = request["before"].as_u64().unwrap_or(0) as u32;
    let back = request["back"] == true;
    let right = || match now(id) {
        Some((value, _)) if back => value == before,
        Some((value, _)) => value > before,
        None if id == "captions" => captions_on() != back,
        None => true,
    };
    let begun = Instant::now();
    while !right() {
        if begun.elapsed() > SAVES {
            return Err("I did the steps, but Windows does not show the change. \
                        Please look before you rely on it."
                .into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(String::new())
}

/// The steps, and where to go if the way from the start is not found. `back` is
/// the earlier value to return to.
fn steps(id: &str, back: Option<u32>) -> Result<(Vec<Value>, &'static str), String> {
    let first = json!([
        "item:Accessibility",
        "Press Accessibility in the list on the left."
    ]);
    let goal = |up: u32| -> Result<u32, String> {
        let (value, most) = now(id).ok_or("nothing to change")?;
        match back {
            Some(before) => Ok(before.min(most)),
            None if value >= most => Err("That is already as big as Windows can make it.".into()),
            None => Ok((value + up).min(most)),
        }
    };
    Ok(match id {
        "words" => {
            let up = goal(25)?.saturating_sub(100);
            let say = if back.is_some() {
                "Move the slider back to the left. The Left arrow key works too."
            } else {
                "Make the words bigger: press the Right arrow key a few times, or drag the slider to the right."
            };
            (
                vec![
                    first,
                    json!(["item:'Text size'", "Press Text size."]),
                    json!([
                        "slider:'Text size'",
                        say,
                        "typed",
                        slide("Text size", up)
                    ]),
                    json!([
                        "button:Apply",
                        "When the words look right, press Apply. The screen goes plain for a moment."
                    ]),
                ],
                "ms-settings:easeofaccess-display",
            )
        }
        "pointer" => {
            let up = goal(2)?.saturating_sub(1);
            let say = if back.is_some() {
                "Move the slider back to the left."
            } else {
                "Move the slider to the right until the pointer is easy to see. The arrow keys work too."
            };
            (
                vec![
                    first,
                    json!([
                        "item:'Mouse pointer and touch'",
                        "Press Mouse pointer and touch."
                    ]),
                    json!(["slider:Size", say, "next", slide("Size", up)]),
                ],
                "ms-settings:easeofaccess-mousepointer",
            )
        }
        "captions" => {
            if captions_on() != back.is_some() {
                return Err(if back.is_some() {
                    "Captions are already off."
                } else {
                    "Captions are already on."
                }
                .into());
            }
            let say = if back.is_some() {
                "Press the Live captions switch to turn it off."
            } else {
                "Press the Live captions switch to turn it on."
            };
            (
                vec![
                    first,
                    json!(["item:Captions", "Press Captions."]),
                    json!(["button:'Live captions'", say]),
                ],
                "ms-settings:easeofaccess-closedcaptioning",
            )
        }
        "email" => (
            vec![
                json!(["button:Reply", "Priya asks for a photo. Press Reply."]),
                json!([
                    "document:Message",
                    "Type a short message, such as: Here it is!",
                    "typed",
                    ["type document:Message 'Here it is!'"]
                ]),
                json!(["button:'Add a photo'", "Press Add a photo."]),
                json!([
                    "button:Send",
                    "Look it over. When you are happy with it, press Send."
                ]),
            ],
            "",
        ),
        _ => return Err(format!("no task is called {id}")),
    })
}

fn open(what: &str) {
    // SAFETY: the strings live through the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(what),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// The number of an app's window in the list of windows.
fn window(apps: &str, app: &str) -> Option<String> {
    apps.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let number = words.next()?.strip_prefix('w')?;
        (words.next()? == app).then(|| number.to_string())
    })
}

/// Opens the right window and starts the guide in it. `auto` is how many steps
/// CoMochi does itself.
pub fn start(call: Call<'_>, practice: &str, request: &Value) -> Result<String, String> {
    let id = request["task"].as_str().unwrap_or_default();
    let task = task(id)?;
    let back = request["back"].as_u64().map(|n| n as u32);
    let (mut steps, page) = steps(id, back)?;
    let mut auto = request["auto"].as_u64().unwrap_or(0);
    let before = now(id).map_or(1, |(value, _)| value);
    let app = if page.is_empty() {
        open(practice);
        "comochi-practice"
    } else {
        open("ms-settings:home");
        "systemsettings"
    };
    let count = steps.len();
    let begun = Instant::now();
    let mut direct = page.is_empty();
    loop {
        std::thread::sleep(Duration::from_millis(400));
        let why = match window(&call(method::APPS, json!({}))?, app) {
            None => "its window did not open".to_string(),
            Some(number) => {
                let guide = json!({
                    "w": number, "steps": steps, "auto": auto, "alone": true, "title": task.name,
                    "speak": request["speak"] == true,
                    "end": if back.is_some() { "It is back as it was." } else { task.end },
                });
                match call(method::GUIDE, guide) {
                    Ok(said) => {
                        let guide: u64 = said
                            .strip_prefix('g')
                            .and_then(|s| s.split_whitespace().next())
                            .and_then(|s| s.parse().ok())
                            .ok_or("the guide gave no number")?;
                        return Ok(json!({
                            "guide": guide, "before": before, "skipped": count - steps.len(),
                        })
                        .to_string());
                    }
                    Err(why) => why,
                }
            }
        };
        let asked = why.contains("waiting: ");
        if begun.elapsed() > if asked { ANSWERS } else { OPENS } {
            return Err(format!("I could not find the right place. ({why})"));
        }
        if !direct && !asked && begun.elapsed() > SHORTCUT {
            // A narrow window hides the list on the left.
            direct = true;
            open(page);
            steps.drain(..2);
            auto = auto.saturating_sub(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use comochi_core::guide::GuideStep;

    #[test]
    fn every_task_is_steps_the_guide_understands() {
        for task in &TASKS {
            let back = task.undo.map(|_| 1);
            for back in [None, back] {
                // Refused when there is nothing to do, such as captions already on.
                let Ok((steps, _)) = steps(task.id, back) else {
                    continue;
                };
                assert_eq!(steps.len(), task.did.len(), "{}", task.id);
                for step in &steps {
                    let step = GuideStep::parse(step).unwrap_or_else(|e| panic!("{step}: {e}"));
                    for act in &step.does {
                        let text = act.as_str().unwrap();
                        assert!(!text.ends_with("*0"), "{text}");
                    }
                }
            }
        }
        assert!(steps("format the disk", None).is_err());
    }

    #[test]
    fn a_long_way_is_split_into_steps_that_are_allowed() {
        assert_eq!(
            slide("Size", 120),
            json!([
                "tab slider:'Size'",
                "key home",
                "key right*50",
                "key right*50",
                "key right*20"
            ])
        );
    }

    #[test]
    fn the_window_is_found_by_its_app_not_its_title() {
        let apps = "w1 chrome \"systemsettings\"\nw12 systemsettings \"Settings\" min";
        assert_eq!(window(apps, "systemsettings").as_deref(), Some("12"));
        assert_eq!(window(apps, "comochi-practice"), None);
    }
}
