//! `page`: what is open, as a person would want it put to them: what it says,
//! what it asks, and what can be pressed, without the clutter. For the mochi,
//! which asks a form's questions one at a time.
//!
//! It knows no site and no app. It goes by what every control tells Windows
//! about itself, so what it can do is as good as the page's labels.
//!
//! One question at a time, and checking the answers before the end, follow the
//! GOV.UK Design System's question pages and check answers patterns.

use super::apps::short_app;
use super::{Call, Engine, Reply};
use crate::memory::Query;
use crate::model::{Flags, Role};
use crate::phrase;
use crate::policy::Tier;
use crate::render::{clean, Line};
use crate::steps::whole;
use serde_json::{json, Value};

const MOST_TEXTS: usize = 200;
const MOST_PRESSES: usize = 300;
const MOST_OPTIONS: usize = 200;
const LONGEST_TEXT: usize = 700;
const LONGEST_LABEL: usize = 160;
/// Buttons offered at the end of a form.
const MOST_ENDS: usize = 4;
/// A button this few lines after a box goes with it.
const CLOSE: usize = 12;

/// What the person types themselves: nothing here ever asks for it, and a
/// value already there is not passed on.
const OWN: [&str; 17] = [
    "password",
    "passcode",
    "passphrase",
    "pin",
    "cvv",
    "cvc",
    "csc",
    "otp",
    "card number",
    "credit card",
    "debit card",
    "security code",
    "verification code",
    "one time",
    "expiry",
    "expiration",
    "account number",
];
/// The checks that a program must not pass for a person.
const HUMAN: [&str; 5] = [
    "not a robot",
    "captcha",
    "verify you are human",
    "verify you are a human",
    "i am human",
];
/// The window's own buttons, not the page's.
/// Names of the button that ends a form, where others come after it.
const ENDING: [&str; 20] = [
    "submit",
    "save",
    "continue",
    "next",
    "send",
    "apply",
    "sign in",
    "log in",
    "register",
    "book",
    "order",
    "buy",
    "pay",
    "checkout",
    "confirm",
    "sign up",
    "subscribe",
    "join",
    "donate",
    "purchase",
];
const FRAME: [&str; 5] = ["Minimize", "Maximize", "Restore", "Close", "System"];

/// Lower case words with single spaces around them, to look for whole words.
fn spaced(text: &str) -> String {
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    format!(" {} ", words.join(" "))
}

fn says(text: &str, any: &[&str]) -> bool {
    let text = spaced(text);
    any.iter().any(|w| text.contains(&format!(" {w} ")))
}

/// A label without the marks that only mean "must be filled in".
fn label(name: &str) -> (String, bool) {
    let must = name.contains('*') || says(name, &["required"]);
    let name = name.replace('*', " ").replace("(required)", " ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (
        clean(name.trim_end_matches(':').trim(), LONGEST_LABEL),
        must,
    )
}

/// What a list shows before anything is chosen.
fn unchosen(value: &str) -> bool {
    let value = spaced(value);
    value.trim().is_empty()
        || [" choose ", " select ", " please "]
            .iter()
            .any(|w| value.starts_with(w))
}

/// The lines of the page itself when this is a browser, and of the whole
/// window otherwise; and whether it is a page.
fn content(lines: &[Line]) -> (Vec<&Line>, bool) {
    let inside = |at: usize| {
        let deep = lines[at].depth;
        lines[at + 1..]
            .iter()
            .take_while(move |l| l.depth > deep)
            .filter(|l| !l.hidden)
    };
    let page = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| l.node.role == Role::Document && !l.hidden && inside(*i).next().is_some())
        .max_by_key(|(_, l)| i64::from(l.node.rect.w) * i64::from(l.node.rect.h));
    match page {
        Some((at, _)) => (inside(at).collect(), true),
        None => {
            let mut skip = None;
            // What an app keeps out of view is often not meant to be there.
            let here = |l: &&Line| !l.hidden && !l.node.flags.has(Flags::OFFSCREEN);
            let kept = lines.iter().filter(here).filter(|l| {
                if skip.is_some_and(|d| l.depth > d) {
                    return false;
                }
                skip = matches!(l.node.role, Role::TitleBar | Role::ScrollBar).then_some(l.depth);
                skip.is_none()
                    && !(l.node.role == Role::Button && FRAME.contains(&l.node.name.as_str()))
            });
            (kept.collect(), false)
        }
    }
}

/// The words just before a control, or just after it: what the eye takes for
/// its name when the page gives it none.
fn beside(lines: &[&Line], at: usize, after: bool) -> String {
    let holds = lines[at].node.value.as_deref().unwrap_or_default();
    // Old pages put the words in a row of a table, not in a text.
    let near = |l: &&&Line| {
        let name = l.node.name.trim();
        matches!(
            l.node.role,
            Role::Text | Role::Row | Role::Cell | Role::Header
        ) && !name.is_empty()
            && name != holds.trim()
            && !unchosen(name)
    };
    let asks = |l: &&&Line| {
        !matches!(
            l.node.role,
            Role::Edit | Role::Combo | Role::Check | Role::Radio | Role::Button
        )
    };
    let text = if after {
        lines[at + 1..].iter().take(1).find(near)
    } else {
        lines[..at].iter().rev().take_while(asks).take(6).find(near)
    };
    let text = text.map_or("", |l| l.node.name.trim());
    if after {
        return label(text).0;
    }
    // The last sentence of what comes before.
    let start = text
        .trim_end_matches(['.', '?', '!', ':'])
        .rfind(['.', '?', '!'])
        .map_or(0, |i| i + 1);
    label(text[start..].trim()).0
}

/// Where it is on the screen: left, top, width, height.
fn place(line: &Line) -> Value {
    let r = line.node.rect;
    json!([r.x, r.y, r.w, r.h])
}

/// The smallest place that holds both.
fn around(a: &Value, b: &Value) -> Value {
    let n = |v: &Value, i: usize| v[i].as_i64().unwrap_or_default();
    let (x, y) = (n(a, 0).min(n(b, 0)), n(a, 1).min(n(b, 1)));
    let right = (n(a, 0) + n(a, 2)).max(n(b, 0) + n(b, 2));
    let bottom = (n(a, 1) + n(a, 3)).max(n(b, 1) + n(b, 3));
    json!([x, y, right - x, bottom - y])
}

/// A tick box or choice with the words beside it, which belong to it.
fn with_words(lines: &[&Line], i: usize) -> Value {
    let (line, at) = (lines[i], place(lines[i]));
    let (name, b) = (line.node.name.trim(), &line.node.rect);
    let beside = lines
        .iter()
        .enumerate()
        .skip(i.saturating_sub(2))
        .take(5)
        .filter(|(n, l)| *n != i && l.node.role == Role::Text && l.node.name.trim() == name)
        .filter(|(_, l)| !name.is_empty() && l.node.rect.y < b.y + b.h)
        .filter(|(_, l)| b.y < l.node.rect.y + l.node.rect.h)
        .map(|(_, l)| place(l))
        .reduce(|a, b| around(&a, &b));
    match beside {
        Some(words) => around(&at, &words),
        // Browsers often leave them out: then about as wide as they must be.
        None if !name.is_empty() && b.w < 2 * b.h => {
            let wide = b.h * (name.chars().count().min(60) as i32 * 6 + 5) / 10;
            json!([b.x, b.y, b.w + wide, b.h])
        }
        None => at,
    }
}

/// The controls that ask for something, in the order they come.
fn questions(lines: &[&Line]) -> Vec<Value> {
    let mut asks: Vec<Value> = Vec::new();
    let mut groups: Vec<Option<u32>> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let (node, flags) = (&line.node, line.node.flags);
        if flags.has(Flags::DISABLED) || says(&node.name, &HUMAN) {
            continue;
        }
        let (mut name, must) = label(&node.name);
        let after = matches!(node.role, Role::Check | Role::Radio);
        if name.is_empty() && (after || matches!(node.role, Role::Edit | Role::Combo)) {
            name = beside(lines, i, after);
        }
        let value = node.value.as_deref().unwrap_or_default().trim();
        let here = flags.has(Flags::FOCUSED);
        match node.role {
            Role::Edit | Role::Spinner if !flags.has(Flags::READONLY) => {
                let own = flags.has(Flags::PASSWORD) || says(&name, &OWN);
                asks.push(json!({
                    "r": line.r, "kind": if own { "own" } else { "text" }, "label": name,
                    "must": must, "done": !value.is_empty(),
                    "value": if own { "" } else { value },
                    "at": place(line), "here": here,
                }));
            }
            Role::Check => asks.push(json!({
                "r": line.r, "kind": "yesno", "label": name, "must": must, "done": true,
                "value": if flags.has(Flags::CHECKED) { "Yes" } else { "No" },
                "at": with_words(lines, i), "here": here,
            })),
            Role::Combo => {
                let options: Vec<Value> = lines[i + 1..]
                    .iter()
                    .take_while(|l| l.depth > line.depth)
                    .filter(|l| l.node.role == Role::Item && !l.node.name.trim().is_empty())
                    .take(MOST_OPTIONS)
                    .map(|l| json!({"r": l.r, "name": clean(&l.node.name, LONGEST_LABEL)}))
                    .collect();
                asks.push(json!({
                    "r": line.r, "kind": "choice", "label": name, "must": must,
                    "done": !value.is_empty() && !unchosen(value),
                    "value": clean(value, LONGEST_LABEL),
                    "options": options, "open": flags.has(Flags::EXPANDED),
                    "at": place(line), "here": here,
                }));
            }
            Role::Radio => {
                let option = json!({"r": line.r, "name": name});
                let on = flags.has(Flags::SELECTED) || flags.has(Flags::CHECKED);
                // Those of one group are one question.
                if let Some(at) = groups.iter().position(|g| g.is_some() && *g == line.parent) {
                    if let Some(list) = asks[at]["options"].as_array_mut() {
                        list.push(option);
                    }
                    asks[at]["at"] = around(&asks[at]["at"], &with_words(lines, i));
                    if here {
                        asks[at]["here"] = json!(true);
                    }
                    if on {
                        asks[at]["value"] = json!(name);
                        asks[at]["done"] = json!(true);
                    }
                    continue;
                }
                let (title, must) = lines
                    .iter()
                    .find(|l| Some(l.r) == line.parent && l.node.role == Role::Group)
                    .map(|l| label(&l.node.name))
                    .unwrap_or_default();
                let title = match title {
                    t if !t.is_empty() => t,
                    _ => match beside(lines, i, false) {
                        t if !t.is_empty() => t,
                        _ => "Choose one".into(),
                    },
                };
                asks.push(json!({
                    "r": line.r, "kind": "pick", "must": must, "done": on,
                    "label": title,
                    "value": if on { name.as_str() } else { "" }, "options": [option],
                    "at": with_words(lines, i), "here": here,
                }));
                groups.resize(asks.len() - 1, None);
                groups.push(line.parent.or(Some(u32::MAX)));
                continue;
            }
            _ => continue,
        }
        groups.push(None);
    }
    // Choices nobody named cannot be told apart from here: the person is shown
    // where they are instead.
    for ask in &mut asks {
        let nameless = |o: &Value| o["name"].as_str().is_none_or(str::is_empty);
        if ask["kind"] == "pick"
            && ask["options"]
                .as_array()
                .is_some_and(|o| o.iter().any(nameless))
        {
            ask["kind"] = json!("nameless");
        }
    }
    asks
}

/// Its words in order. A link in the middle of a sentence stays in it.
fn words(lines: &[&Line]) -> Vec<String> {
    let text = |l: Option<&&Line>| l.is_some_and(|l| l.node.role == Role::Text);
    let asked: Vec<&str> = lines
        .iter()
        .filter(|l| {
            matches!(
                l.node.role,
                Role::Edit | Role::Check | Role::Combo | Role::Radio | Role::Spinner
            )
        })
        .map(|l| l.node.name.trim())
        .filter(|n| !n.is_empty())
        .collect();
    let mut said: Vec<String> = Vec::new();
    let mut joined = false;
    for (i, line) in lines.iter().enumerate() {
        let name = line.node.name.trim();
        let linked = line.node.role == Role::Link
            && i > 0
            && text(lines.get(i - 1))
            && text(lines.get(i + 1));
        // Nobody came to read about cookies.
        let wanted = linked || (line.node.role == Role::Text && !says(name, &["cookies"]));
        if name.is_empty() || !wanted {
            joined = false;
            continue;
        }
        // A question's label is said with the question.
        let mut name = name;
        for label in &asked {
            name = name.strip_suffix(label).unwrap_or(name).trim();
        }
        if name.is_empty() {
            joined = false;
            continue;
        }
        match said.last_mut().filter(|_| joined || linked) {
            Some(last) if last.len() < LONGEST_TEXT => {
                last.push(' ');
                last.push_str(&clean(name, LONGEST_TEXT));
            }
            _ => said.push(clean(name, LONGEST_TEXT)),
        }
        joined = linked;
        if said.len() >= MOST_TEXTS {
            break;
        }
    }
    said
}

/// The window put plainly.
pub(super) fn describe(lines: &[Line]) -> Value {
    let (lines, web) = content(lines);
    let mut ask = questions(&lines);
    // A search box is a way to find things, not a question.
    let search = ask
        .iter()
        .position(|q| {
            (q["kind"] == "text" || q["kind"] == "choice")
                && says(q["label"].as_str().unwrap_or(""), &["search"])
        })
        .map(|at| ask.remove(at)["r"].clone());
    let places: Vec<usize> = ask
        .iter()
        .filter_map(|q| {
            let r = q["options"]
                .as_array()
                .and_then(|o| o.last())
                .map_or(&q["r"], |o| &o["r"]);
            lines.iter().position(|l| json!(l.r) == *r)
        })
        .collect();
    let (first, last) = (places.iter().min().copied(), places.iter().max().copied());
    let pressable = |l: &&Line| {
        matches!(
            l.node.role,
            Role::Button | Role::SplitButton | Role::Link | Role::MenuItem | Role::Tab
        ) && !l.node.flags.has(Flags::DISABLED)
            && !l.node.name.trim().is_empty()
    };
    let press: Vec<Value> = lines
        .iter()
        .filter(|l| pressable(l))
        .take(MOST_PRESSES)
        .map(|l| {
            json!({
                "r": l.r, "name": clean(&l.node.name, LONGEST_LABEL),
                "kind": l.node.role.label(), "careful": phrase::is_risky(&l.node.name),
            })
        })
        .collect();
    let ends: Vec<Value> = first
        .zip(last)
        .map(|(first, last)| {
            lines
                .iter()
                .enumerate()
                .filter(|(i, l)| *i > last || (*i > first && says(&l.node.name, &ENDING)))
                .filter(|(_, l)| l.node.role == Role::Button && pressable(l))
                // With a search box on the page, that is what it is for.
                .filter(|(_, l)| search.is_none() || !says(&l.node.name, &["search"]))
                .take(MOST_ENDS)
                .map(|(i, l)| {
                    let before = places.iter().filter(|p| **p < i).max();
                    json!({
                        "r": l.r, "name": clean(&l.node.name, LONGEST_LABEL), "at": place(l),
                        "near": before.is_some_and(|p| i - p <= CLOSE),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "web": web, "says": words(&lines), "ask": ask, "search": search,
        "press": press, "ends": ends,
        "human": lines.iter().any(|l| says(&l.node.name, &HUMAN)),
    })
}

impl Engine {
    /// The open windows, or with `w` what that one holds.
    pub(super) fn page(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let Some(number) = whole(&params["w"]) else {
            let windows: Vec<Value> = self
                .listed(call)
                .into_iter()
                .map(|w| {
                    json!({
                        "w": self.windows.number(w.id), "app": short_app(&w.app),
                        "title": clean(&w.title, LONGEST_LABEL), "minimized": w.minimized,
                    })
                })
                .collect();
            return Ok(Reply::text(json!({ "windows": windows }).to_string()));
        };
        let info = self
            .windows
            .by_number
            .get(&number)
            .copied()
            .and_then(|id| self.platform.window(id))
            .ok_or("that window has closed")?;
        self.allow(call, &info.app, info.pid, Tier::View)?;
        // Seen, so it may be acted on; then all of it, not only what is scrolled
        // into view.
        self.observe(&call.session, number, &info, &Query::default())?;
        self.refresh(&call.session, number, info.id)?;
        let mut page = describe(self.session(&call.session).memory.lines(number));
        page["w"] = json!(number);
        let taken = self.session(&call.session).memory.taken(number);
        page["taken"] = taken.iter().map(|r| json!([r.x, r.y, r.w, r.h])).collect();
        page["app"] = json!(short_app(&info.app));
        page["title"] = json!(clean(&info.title, LONGEST_LABEL));
        Ok(Reply::text(page.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Node;

    fn line(r: u32, parent: u32, depth: usize, role: Role, name: &str) -> Line {
        Line {
            r,
            parent: Some(parent),
            depth,
            body: String::new(),
            hidden: false,
            priority: 0,
            node: Node::new(role, name),
        }
    }

    fn shop() -> Vec<Line> {
        let mut card = line(14, 4, 2, Role::Edit, "Card number *");
        card.node.value = Some("4111".into());
        let mut secret = line(15, 4, 2, Role::Edit, "Secret word");
        secret.node.flags = Flags::PASSWORD;
        let mut evening = line(12, 10, 3, Role::Radio, "Evening");
        evening.node.flags = Flags::SELECTED;
        vec![
            line(1, 0, 0, Role::Window, "Shop - Edge"),
            line(2, 1, 1, Role::Button, "Refresh"),
            line(3, 1, 1, Role::Edit, "Address and search bar"),
            line(4, 1, 1, Role::Document, "Shop"),
            line(5, 4, 2, Role::Edit, "Search plants"),
            line(6, 4, 2, Role::Text, "Free over $30. See"),
            line(7, 4, 2, Role::Link, "the terms"),
            line(8, 4, 2, Role::Text, "first. Full name *"),
            line(9, 4, 2, Role::Edit, "Full name *"),
            line(10, 4, 2, Role::Group, "Delivery time"),
            line(11, 10, 3, Role::Radio, "Morning"),
            evening,
            line(13, 4, 2, Role::Check, "I'm not a robot"),
            card,
            secret,
            line(16, 4, 2, Role::Button, "Place order"),
            line(17, 4, 2, Role::Link, "Careers"),
            line(18, 1, 1, Role::Button, "New Tab"),
        ]
    }

    #[test]
    fn a_page_becomes_its_words_its_questions_and_its_buttons() {
        let page = describe(&shop());
        assert_eq!(page["web"], true);
        // Nothing of the browser's own, and the sentence is whole.
        assert_eq!(page["says"], json!(["Free over $30. See the terms first."]));
        assert_eq!(page["search"], 5);
        let asked: Vec<(&str, &str)> = page["ask"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| (q["label"].as_str().unwrap(), q["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(
            asked,
            [
                ("Full name", "text"),
                ("Delivery time", "pick"),
                ("Card number", "own"),
                ("Secret word", "own"),
            ]
        );
        assert_eq!(page["ask"][0]["must"], true);
        assert_eq!(page["ask"][1]["value"], "Evening");
        assert_eq!(page["ask"][1]["options"].as_array().unwrap().len(), 2);
        assert_eq!(page["ends"][0]["name"], "Place order");
        assert_eq!(page["ends"].as_array().unwrap().len(), 1);
        assert_eq!(page["press"].as_array().unwrap().len(), 3);
        assert_eq!(page["human"], true);
    }

    #[test]
    fn each_question_says_where_it_is_and_which_has_the_keyboard() {
        let mut lines = shop();
        let at = |x, y, w, h| crate::model::Rect { x, y, w, h };
        lines[8].node.rect = at(100, 200, 180, 24);
        lines[8].node.flags = Flags::FOCUSED;
        lines[10].node.rect = at(100, 300, 20, 20);
        lines[11].node.rect = at(100, 340, 30, 20);
        let page = describe(&lines);
        assert_eq!(page["ask"][0]["at"], json!([100, 200, 180, 24]));
        assert_eq!(page["ask"][0]["here"], true);
        // A group is as large as all its choices.
        assert_eq!(page["ask"][1]["at"], json!([100, 300, 124, 60]));
        assert_eq!(page["ask"][1]["here"], false);
        // With the words beside each.
        let mut words = line(30, 10, 3, Role::Text, "Evening");
        words.node.rect = at(135, 340, 60, 20);
        lines.insert(12, words);
        assert_eq!(describe(&lines)["ask"][1]["at"], json!([100, 300, 114, 60]));
    }

    #[test]
    fn every_piece_of_text_keeps_its_place() {
        let node = |role, name: &str, y, children: Vec<Node>| {
            let mut n = Node::new(role, name);
            n.rect = crate::model::Rect {
                x: 10,
                y,
                w: 90,
                h: 20,
            };
            n.children = children;
            n
        };
        // Pieces side by side are joined when read; a heading repeats its text.
        let mut below = node(Role::Text, "Far down", 900, vec![]);
        below.flags = Flags::OFFSCREEN;
        let page = vec![
            node(Role::Text, "We deliver", 100, vec![]),
            node(Role::Text, "Full name", 140, vec![]),
            node(
                Role::Group,
                "Details",
                180,
                vec![node(Role::Text, "Details", 180, vec![])],
            ),
            below,
        ];
        let root = node(
            Role::Window,
            "Shop",
            0,
            vec![
                node(Role::Button, "Refresh", 5, vec![]),
                node(Role::Document, "Shop", 50, page),
            ],
        );
        let mut memory = crate::memory::Memory::new(1);
        memory.refresh(1, &root);
        let tops: Vec<i32> = memory.taken(1).iter().map(|r| r.y).collect();
        assert_eq!(tops, [100, 140, 180]);
    }

    #[test]
    fn what_is_the_persons_own_is_never_passed_on() {
        assert!(!describe(&shop()).to_string().contains("4111"));
        for name in ["PIN", "CVV/CVC", "One-time code", "Card Number"] {
            assert!(says(name, &OWN), "{name}");
        }
        // Not every word with those letters in it.
        assert!(!says("Shipping address", &OWN));
        assert!(!says("Opinion", &OWN));
        assert!(unchosen("Choose one") && unchosen("--") && !unchosen("East"));
    }

    #[test]
    fn a_control_without_a_name_goes_by_the_words_beside_it() {
        let lines = [
            line(1, 0, 0, Role::Document, "Survey"),
            line(2, 1, 1, Role::Text, "Welcome back. Your area:"),
            line(3, 1, 1, Role::Combo, ""),
            line(4, 1, 1, Role::Text, "Are parks a gain?"),
            line(5, 1, 1, Role::Radio, ""),
            line(6, 1, 1, Role::Text, "Yes"),
            line(7, 1, 1, Role::Radio, ""),
            line(8, 1, 1, Role::Text, "No"),
            line(9, 1, 1, Role::Button, "Submit"),
            line(10, 1, 1, Role::Edit, "Comments"),
        ];
        let page = describe(&lines);
        assert_eq!(page["ask"][0]["label"], "Your area");
        assert_eq!(page["ask"][1]["label"], "Are parks a gain?");
        assert_eq!(page["ask"][1]["options"][1]["name"], "No");
        // Its button, though another box comes after it.
        assert_eq!(page["ends"][0]["r"], 9);
        assert_eq!(page["ends"].as_array().unwrap().len(), 1);
        // In a table, and choices that say nothing.
        let mut city = line(3, 1, 1, Role::Combo, "");
        city.node.value = Some("select a city".into());
        let lines = [
            line(1, 0, 0, Role::Document, "Survey"),
            line(2, 1, 1, Role::Row, "Which city is greenest?"),
            line(4, 1, 1, Role::Row, "select a city"),
            city,
            line(5, 1, 1, Role::Radio, ""),
            line(6, 1, 1, Role::Radio, ""),
        ];
        let page = describe(&lines);
        assert_eq!(page["ask"][0]["label"], "Which city is greenest?");
        assert_eq!(page["ask"][1]["kind"], "nameless");
    }

    #[test]
    fn a_button_is_told_from_one_that_only_comes_later() {
        let mut lines = vec![
            line(1, 0, 0, Role::Document, "Post"),
            line(2, 1, 1, Role::Edit, "Search"),
            line(3, 1, 1, Role::Edit, "Tracking number"),
            line(4, 1, 1, Role::Button, "Submit search"),
            line(5, 1, 1, Role::Button, "Track"),
        ];
        lines.extend((6..30).map(|r| line(r, 1, 1, Role::Text, "News")));
        lines.push(line(30, 1, 1, Role::Button, "next"));
        let page = describe(&lines);
        let ends = page["ends"].as_array().unwrap();
        let told: Vec<_> = ends.iter().map(|e| (&e["name"], &e["near"])).collect();
        assert_eq!(
            told,
            [
                (&json!("Track"), &json!(true)),
                (&json!("next"), &json!(false))
            ]
        );
    }

    #[test]
    fn an_app_without_a_page_is_read_whole() {
        let lines = [
            line(1, 0, 0, Role::Window, "Form"),
            line(2, 1, 1, Role::TitleBar, "Form"),
            line(3, 2, 2, Role::Button, "Help"),
            line(4, 1, 1, Role::Edit, "Name"),
            line(5, 1, 1, Role::Button, "Close"),
            line(6, 1, 1, Role::Button, "Save"),
        ];
        let page = describe(&lines);
        assert_eq!(page["web"], false);
        assert_eq!(page["ends"][0]["name"], "Save");
        assert_eq!(page["press"].as_array().unwrap().len(), 1);
    }
}
