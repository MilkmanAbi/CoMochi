//! Plain words to actions: "click save", "type hello into the search box",
//! "open notepad then type hi". Small models, spoken commands, typed commands
//! and switch users all come through here, so they all mean the same thing.
//!
//! This only reads the sentence. What a name refers to on screen is decided by
//! [`pick`], against a window that has just been read.

use crate::find;
use crate::model::{Actions, Role};
use crate::render::Line;

/// One thing asked for. Names are as said; numbers are refs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    /// List the open windows.
    Windows,
    /// Say what the window holds, or only what matches.
    Screen(Option<String>),
    /// A control, a window or a program: whichever is called that.
    Open(String),
    Switch(String),
    /// A web address.
    Browse(String),
    /// A control of that name, or else a key.
    Press(String),
    Click(String),
    RightClick(String),
    DoubleClick(String),
    /// Text at the cursor, or into a named field.
    Type(String, Option<String>),
    /// Replaces what a field holds.
    Fill(String, String),
    Key(String),
    /// Direction and pages.
    Scroll(&'static str, u32),
    Show(String),
    Expand(String),
    /// Something to appear, and the most seconds to wait.
    WaitFor(String, u32),
    Pause,
}

/// The `action` words a structured `do` accepts.
pub const ACTIONS: [&str; 10] = [
    "click",
    "type",
    "fill",
    "press",
    "scroll",
    "open",
    "switch",
    "wait",
    "right_click",
    "double_click",
];

const POLITE: [&str; 14] = [
    "please ",
    "can you ",
    "could you ",
    "would you ",
    "will you ",
    "hey ",
    "okay ",
    "ok ",
    "computer ",
    "comochi ",
    "now ",
    "just ",
    "i want to ",
    "i want you to ",
];

const WAIT: u32 = 10;

/// Drops a leading word or phrase, whatever its case.
fn after<'a>(text: &'a str, lead: &str) -> Option<&'a str> {
    let head = text.get(..lead.len())?;
    let rest = &text[lead.len()..];
    (head.eq_ignore_ascii_case(lead) && (rest.is_empty() || rest.starts_with(' ')))
        .then(|| rest.trim())
}

fn after_any<'a>(text: &'a str, leads: &[&str]) -> Option<&'a str> {
    leads.iter().find_map(|lead| after(text, lead))
}

fn unquote(text: &str) -> &str {
    let t = text.trim();
    for (open, close) in [('"', '"'), ('\'', '\''), ('\u{201C}', '\u{201D}')] {
        if let Some(inner) = t.strip_prefix(open).and_then(|t| t.strip_suffix(close)) {
            return inner;
        }
    }
    t
}

/// A name without its article and quotes: `the "Save"` is `Save`.
fn name(text: &str) -> String {
    let t = text.trim();
    let t = after_any(t, &["on the", "the", "on", "a", "an", "my"]).unwrap_or(t);
    unquote(t).to_string()
}

/// Splits a sentence into its parts at "then" and ";", never inside quotes.
fn parts(text: &str) -> Vec<String> {
    let mut found = vec![String::new()];
    let mut quote = None;
    let mut previous = ' ';
    for (at, c) in text.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            // An apostrophe inside a word does not open a quotation.
            None if c == '"' || (c == '\'' && !previous.is_alphanumeric()) => quote = Some(c),
            None if c == ';' || c == '\n' => {
                found.push(String::new());
                previous = c;
                continue;
            }
            None if c == ' ' => {
                let rest = &text[at..];
                let word = [" and then ", " then "].iter().any(|w| {
                    rest.get(..w.len())
                        .is_some_and(|r| r.eq_ignore_ascii_case(w))
                });
                // "and then" is one break, not two.
                let joined = found.last().is_some_and(|p| p.trim() == "and");
                if word && !joined {
                    found.push(String::new());
                }
            }
            None => {}
        }
        if let Some(last) = found.last_mut() {
            last.push(c);
        }
        previous = c;
    }
    found
        .iter()
        .map(|p| {
            let p = p.trim().trim_end_matches(',').trim();
            let p = after_any(p, &["and then", "then"]).unwrap_or(p);
            p.to_string()
        })
        .filter(|p| !p.is_empty())
        .collect()
}

/// What a sentence asks for, in order.
pub fn parse(text: &str) -> Result<Vec<Intent>, String> {
    let list = parts(text)
        .iter()
        .map(|p| one(p))
        .collect::<Result<Vec<_>, _>>()?;
    if list.is_empty() {
        return Err("nothing was asked for".into());
    }
    Ok(list)
}

fn one(text: &str) -> Result<Intent, String> {
    let mut t = text.trim();
    while let Some(rest) = POLITE.iter().find_map(|p| {
        t.get(..p.len())
            .filter(|h| h.eq_ignore_ascii_case(p))
            .map(|_| &t[p.len()..])
    }) {
        t = rest.trim_start();
    }
    // A full stop ends a sentence; one inside a name or address stays.
    let quoted = t.ends_with(['"', '\'']);
    let t = if quoted {
        t
    } else {
        t.trim_end_matches(['.', '!', '?']).trim()
    };
    let lower = t.to_ascii_lowercase();
    if let Some(done) = whole(&lower) {
        return Ok(done);
    }
    let needed = |rest: &str, what: &str| -> Result<String, String> {
        let n = name(rest);
        if n.is_empty() {
            Err(format!("say what to {what}"))
        } else {
            Ok(n)
        }
    };
    if let Some(r) = after_any(t, &["double click", "double-click", "double_click"]) {
        return Ok(Intent::DoubleClick(needed(r, "double click")?));
    }
    if let Some(r) = after_any(t, &["right click", "right-click", "right_click"]) {
        return Ok(Intent::RightClick(needed(r, "right click")?));
    }
    if let Some(r) = after_any(
        t,
        &[
            "click", "tap", "choose", "select", "pick", "tick", "check", "untick", "uncheck",
        ],
    ) {
        return Ok(Intent::Click(needed(r, "click")?));
    }
    if let Some(r) = after_any(t, &["press", "hit", "push"]) {
        return Ok(Intent::Press(needed(r, "press")?));
    }
    if let Some(r) = after_any(t, &["type", "write", "enter", "dictate"]) {
        return typed(r);
    }
    if let Some(r) = after_any(t, &["fill in", "fill"]) {
        return pair(r, &[" with "], "fill Name with Ada");
    }
    if let Some(r) = after_any(t, &["set", "change"]) {
        return pair(r, &[" to "], "set Name to Ada");
    }
    if let Some(r) = after_any(t, &["clear", "empty"]) {
        return Ok(Intent::Fill(needed(r, "clear")?, String::new()));
    }
    if let Some(r) = after(t, "scroll") {
        return scroll(r);
    }
    if let Some(r) = after_any(t, &["wait for", "wait until"]) {
        let (what, seconds) = seconds(r);
        return Ok(Intent::WaitFor(needed(what, "wait for")?, seconds));
    }
    if after(t, "wait").is_some() {
        return Ok(Intent::Pause);
    }
    if let Some(r) = after_any(t, &["switch to", "switch", "focus", "go back to"]) {
        return Ok(Intent::Switch(needed(r, "switch to")?));
    }
    if let Some(r) = after_any(t, &["browse to", "visit", "go to", "navigate to"]) {
        let n = needed(r, "go to")?;
        return Ok(if address(&n).is_some() {
            Intent::Browse(n)
        } else {
            Intent::Open(n)
        });
    }
    if let Some(r) = after_any(t, &["open", "start", "launch", "run"]) {
        let n = needed(r, "open")?;
        return Ok(if address(&n).is_some() {
            Intent::Browse(n)
        } else {
            Intent::Open(n)
        });
    }
    if let Some(r) = after(t, "expand") {
        return Ok(Intent::Expand(needed(r, "expand")?));
    }
    if let Some(r) = after_any(
        t,
        &["find", "read", "where is", "look for", "show me", "show"],
    ) {
        return Ok(Intent::Screen(Some(needed(r, "look for")?)));
    }
    Err(format!(
        "`{text}` is not something I can do. Try: click NAME, type TEXT into NAME, press KEY, \
         scroll down, open NAME, switch to NAME, wait for NAME"
    ))
}

/// Sentences that mean one fixed thing.
fn whole(lower: &str) -> Option<Intent> {
    let key = |k: &str| Some(Intent::Key(k.into()));
    match lower {
        "windows"
        | "apps"
        | "list windows"
        | "what windows are open"
        | "what is open"
        | "what's open" => Some(Intent::Windows),
        "read"
        | "look"
        | "screen"
        | "read this"
        | "read the screen"
        | "read the window"
        | "what is on screen"
        | "what's on screen"
        | "what's on the screen"
        | "what is on the screen"
        | "what can i do"
        | "where am i" => Some(Intent::Screen(None)),
        "copy" => key("ctrl+c"),
        "cut" => key("ctrl+x"),
        "paste" => key("ctrl+v"),
        "undo" => key("ctrl+z"),
        "redo" => key("ctrl+y"),
        "save" | "save it" | "save this" => key("ctrl+s"),
        "select all" | "select everything" => key("ctrl+a"),
        "print" => key("ctrl+p"),
        "new tab" | "open a new tab" => key("ctrl+t"),
        "close tab" | "close the tab" | "close this tab" => key("ctrl+w"),
        "next tab" => key("ctrl+tab"),
        "previous tab" => key("ctrl+shift+tab"),
        "refresh" | "reload" => key("f5"),
        "go back" | "back" => key("alt+left"),
        "go forward" | "forward" => key("alt+right"),
        "next field" | "next control" => key("tab"),
        "previous field" | "previous control" => key("shift+tab"),
        "zoom in" => key("ctrl+="),
        "zoom out" => key("ctrl+-"),
        "new line" | "enter" => key("enter"),
        "close" | "close window" | "close the window" | "close this window" | "close this" => {
            key("alt+f4")
        }
        "wait" => Some(Intent::Pause),
        _ => None,
    }
}

const FIELD_WORDS: [&str; 7] = ["field", "box", "bar", "textbox", "input", "area", "cell"];

fn typed(rest: &str) -> Result<Intent, String> {
    if rest.is_empty() {
        return Err("say what to type".into());
    }
    let lower = rest.to_ascii_lowercase();
    // "into" always names a field. "in" often belongs to the text ("I live in
    // Rome"), so it counts only after a quotation or before a field word.
    let split = lower.rfind(" into ").map(|at| (at, 6)).or_else(|| {
        let at = lower.rfind(" in ")?;
        let quoted = rest[..at].trim_end().ends_with(['"', '\'']);
        let field = lower
            .split_whitespace()
            .last()
            .is_some_and(|w| FIELD_WORDS.contains(&w));
        (quoted || field).then_some((at, 4))
    });
    Ok(match split {
        Some((at, length)) if !unquote(&rest[..at]).is_empty() => Intent::Type(
            unquote(&rest[..at]).to_string(),
            Some(name(&rest[at + length..])),
        ),
        _ => Intent::Type(unquote(rest).to_string(), None),
    })
}

fn pair(rest: &str, between: &[&str], example: &str) -> Result<Intent, String> {
    let lower = rest.to_ascii_lowercase();
    between
        .iter()
        .find_map(|word| {
            let at = lower.find(word)?;
            Some(Intent::Fill(
                name(&rest[..at]),
                unquote(&rest[at + word.len()..]).to_string(),
            ))
        })
        .ok_or_else(|| format!("say it like: {example}"))
}

fn scroll(rest: &str) -> Result<Intent, String> {
    if let Some(target) = after_any(rest, &["to the", "to"]) {
        let t = target.to_ascii_lowercase();
        return Ok(match t.as_str() {
            "top" | "start" => Intent::Key("ctrl+home".into()),
            "bottom" | "end" => Intent::Key("ctrl+end".into()),
            _ => Intent::Show(name(target)),
        });
    }
    let mut direction = "down";
    let mut pages = 1;
    for word in rest.to_ascii_lowercase().split_whitespace() {
        match word {
            "up" => direction = "up",
            "down" => direction = "down",
            "left" => direction = "left",
            "right" => direction = "right",
            other => pages = number(other).unwrap_or(pages),
        }
    }
    Ok(Intent::Scroll(direction, pages.clamp(1, 20)))
}

fn seconds(text: &str) -> (&str, u32) {
    let mut words = text.rsplitn(3, ' ');
    let (last, before, rest) = (words.next(), words.next(), words.next());
    if last.is_some_and(|w| matches!(w, "seconds" | "second" | "s")) {
        if let (Some(n), Some(rest)) = (before.and_then(number), rest) {
            let rest = rest.strip_suffix(" for").unwrap_or(rest);
            return (rest, n.clamp(1, 20));
        }
    }
    (text, WAIT)
}

/// Digits, or a spoken number up to twenty.
pub fn number(word: &str) -> Option<u32> {
    const WORDS: [&str; 21] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    let word = word.trim().trim_start_matches('[').trim_end_matches(']');
    word.parse().ok().or_else(|| {
        WORDS
            .iter()
            .position(|w| w.eq_ignore_ascii_case(word))
            .map(|n| n as u32)
    })
}

/// A web address, completed; `None` for anything else.
pub fn address(text: &str) -> Option<String> {
    let t = text.trim();
    if t.contains(char::is_whitespace) || t.contains(['"', '<', '>', '|']) {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(t.to_string());
    }
    if t.contains("://") || t.contains('\\') || t.contains('@') {
        return None;
    }
    let host = lower.split(['/', '?', '#']).next()?;
    let ending = host.rsplit_once('.')?.1;
    // File names look like addresses too.
    const FILES: [&str; 12] = [
        "exe", "txt", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pdf", "png", "jpg", "zip",
    ];
    (ending.len() >= 2
        && ending.chars().all(|c| c.is_ascii_alphabetic())
        && !FILES.contains(&ending))
    .then(|| format!("https://{t}"))
}

/// A key or shortcut as people say it: "control s", "page down", "Enter key".
pub fn combo(words: &str) -> Option<String> {
    let text = words.trim().to_ascii_lowercase();
    let text = text
        .strip_suffix(" key")
        .unwrap_or(&text)
        .replace("page up", "pageup")
        .replace("page down", "pagedown")
        .replace("back space", "backspace")
        .replace(" arrow", "")
        .replace(" plus ", "+");
    let keys: Vec<&str> = text
        .split(['+', ' '])
        .filter(|w| !w.is_empty() && *w != "and")
        .collect();
    let (last, held) = keys.split_last()?;
    let mut parts = Vec::new();
    for key in held {
        parts.push(match *key {
            "control" | "ctrl" => "ctrl",
            "shift" => "shift",
            "alt" => "alt",
            _ => return None,
        });
    }
    let named = matches!(
        *last,
        "enter"
            | "return"
            | "tab"
            | "escape"
            | "esc"
            | "space"
            | "backspace"
            | "delete"
            | "del"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "left"
            | "up"
            | "right"
            | "down"
    );
    let function = last
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    let one = last.chars().count() == 1 && (!held.is_empty() || last.parse::<u8>().is_err());
    if !(named || function || one) {
        return None;
    }
    parts.push(last);
    Some(parts.join("+"))
}

/// The program behind an everyday name.
pub fn program(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase();
    let n = n.strip_suffix(" app").unwrap_or(&n);
    match n {
        "calculator" => "calc",
        "paint" => "mspaint",
        "edge" | "microsoft edge" | "browser" | "web browser" | "internet" | "the internet" => {
            "msedge"
        }
        "google chrome" => "chrome",
        "word" | "microsoft word" => "winword",
        "microsoft excel" => "excel",
        "powerpoint" | "microsoft powerpoint" => "powerpnt",
        "file explorer" | "files" | "my files" | "folders" => "explorer",
        other => return other.to_string(),
    }
    .to_string()
}

/// Letters and digits only, in lower case: "Wi-Fi" and "wifi" are the same.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().replace('\u{2019}', "'"))
        .collect()
}

/// Words for presses that cannot be taken back.
const RISKY: [&str; 27] = [
    "send",
    "delete",
    "remove",
    "buy",
    "pay",
    "purchase",
    "order",
    "checkout",
    "submit",
    "post",
    "publish",
    "uninstall",
    "erase",
    "format",
    "transfer",
    "discard",
    "donate",
    "subscribe",
    "unsubscribe",
    "wipe",
    "reset",
    "restart",
    "shutdown",
    "overwrite",
    "trash",
    "confirm",
    "don't",
];

/// The words of a name, without "order" where it is a list to look at.
fn commands(control: &str) -> Vec<String> {
    let all = words(control);
    all.iter()
        .enumerate()
        .filter(|(i, word)| {
            let next = all.get(i + 1).map_or("", String::as_str);
            *word != "order"
                || !(["history", "status", "details", "tracking"].contains(&next)
                    || *i > 0 && all[i - 1] == "sort")
        })
        .map(|(_, word)| word.clone())
        .collect()
}

/// Whether a name opens with such a word: a button's own name is a command
/// however long it is.
pub fn starts_risky(control: &str) -> bool {
    commands(control)
        .first()
        .is_some_and(|w| RISKY.contains(&w.as_str()))
}

/// Presses that cannot be taken back, or that reach other people.
pub fn is_risky(control: &str) -> bool {
    let words = commands(control);
    // Long names are sentences or messages, not commands.
    words.len() <= 8
        && (words.iter().any(|w| RISKY.contains(&w.as_str()))
            || [
                "shut down",
                "check out",
                "sign out",
                "log out",
                "empty recycle",
            ]
            .iter()
            .any(|p| words.join(" ").contains(p)))
}

/// What the named thing is for, to choose between controls of one name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Press,
    Text,
    See,
}

/// Why no single control could be chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Miss {
    /// Refs of the most similar controls, best first.
    None(Vec<u32>),
    Several(Vec<u32>),
}

fn ordinal(word: &str) -> Option<usize> {
    Some(match word {
        "first" | "1st" => 0,
        "second" | "2nd" => 1,
        "third" | "3rd" => 2,
        "fourth" | "4th" => 3,
        "fifth" | "5th" => 4,
        _ => return None,
    })
}

const KINDS: [(&str, &[Role]); 14] = [
    ("button", &[Role::Button, Role::SplitButton]),
    ("link", &[Role::Link]),
    ("checkbox", &[Role::Check]),
    ("check box", &[Role::Check]),
    ("tab", &[Role::Tab]),
    ("menu", &[Role::Menu, Role::MenuItem, Role::Button]),
    ("field", &[Role::Edit, Role::Combo, Role::Document]),
    ("box", &[Role::Edit, Role::Combo, Role::Document]),
    ("bar", &[Role::Edit, Role::Combo]),
    ("dropdown", &[Role::Combo]),
    ("list", &[Role::List, Role::Combo]),
    ("option", &[Role::Radio, Role::Item, Role::MenuItem]),
    ("item", &[Role::Item, Role::MenuItem, Role::Node, Role::Row]),
    ("slider", &[Role::Slider]),
];

fn acts(line: &Line) -> bool {
    Actions(line.node.actions.0 & !Actions::SCROLL.0).any()
}

/// The one element meant by `said`: a ref, a name, a name with its kind
/// ("save button"), or an ordinal with either ("second delete button").
pub fn pick(lines: &[Line], said: &str, purpose: Use) -> Result<u32, Miss> {
    let said = said.trim();
    let bare = after_any(said, &["number", "choice", "option", "ref"]).unwrap_or(said);
    if let Some(r) = number(bare) {
        // "9" can also be a button's name: a calculator's, say.
        let named = lines
            .iter()
            .any(|l| !l.hidden && l.node.name == bare && find::usable(l) && acts(l));
        if !named && lines.iter().any(|l| l.r == r && !l.hidden) {
            return Ok(r);
        }
    }
    let (nth, said) = match said.split_once(' ') {
        Some((first, rest)) => match ordinal(&first.to_ascii_lowercase()) {
            Some(n) => (Some(n), rest),
            None => (None, said),
        },
        None => (None, said),
    };
    let pool: Vec<&Line> = lines
        .iter()
        .filter(|l| !l.hidden && !l.node.name.is_empty())
        .filter(|l| purpose == Use::See || find::usable(l))
        .collect();
    let lower = said.to_ascii_lowercase();
    let kind = KINDS.iter().find_map(|(word, roles)| {
        let stem = lower.strip_suffix(word)?.strip_suffix(' ')?;
        Some((&said[..stem.len()], *roles))
    });
    let mut tries: Vec<(&str, Option<&[Role]>)> = vec![(said, None)];
    if let Some((stem, roles)) = kind {
        tries.push((stem, Some(roles)));
        tries.push((stem, None));
    }
    for exactly in [true, false] {
        for (text, roles) in &tries {
            let wanted = squash(text);
            let spoken = words(text);
            if wanted.is_empty() {
                continue;
            }
            let found: Vec<&Line> = pool
                .iter()
                .copied()
                .filter(|l| roles.is_none_or(|r| r.contains(&l.node.role)))
                .filter(|l| {
                    if exactly {
                        return squash(&l.node.name) == wanted;
                    }
                    // The start of a longer name will do, except where a
                    // wrong guess could cost something.
                    let name = words(&l.node.name);
                    name.len() > spoken.len()
                        && name.starts_with(&spoken)
                        && !is_risky(&l.node.name)
                })
                .collect();
            if let Some(r) = choose(&found, purpose, nth) {
                return r.map_err(Miss::Several);
            }
        }
    }
    Err(Miss::None(similar(&pool, said)))
}

/// Narrows equal names: by purpose, then by what can be acted on.
fn choose(found: &[&Line], purpose: Use, nth: Option<usize>) -> Option<Result<u32, Vec<u32>>> {
    if found.is_empty() {
        return None;
    }
    let fields = |l: &&Line| matches!(l.node.role, Role::Edit | Role::Combo | Role::Document);
    let mut best: Vec<&Line> = found.to_vec();
    let mut narrow = |test: &dyn Fn(&&Line) -> bool| {
        let kept: Vec<&Line> = best.iter().copied().filter(|l| test(l)).collect();
        if !kept.is_empty() {
            best = kept;
        }
    };
    if purpose == Use::Text {
        narrow(&fields);
    }
    if purpose != Use::See {
        narrow(&|l| acts(l));
    }
    Some(match (nth, best.as_slice()) {
        (Some(n), list) => list.get(n).map(|l| l.r).ok_or_else(|| refs(list)),
        (None, [one]) => Ok(one.r),
        // Seeing any of them is seeing it.
        (None, [first, ..]) if purpose == Use::See => Ok(first.r),
        (None, list) => Err(refs(list)),
    })
}

fn refs(lines: &[&Line]) -> Vec<u32> {
    lines.iter().take(6).map(|l| l.r).collect()
}

/// Letters to change to turn one word into the other.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (corner + usize::from(x != *y))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

/// The controls most like what was said, for "did you mean".
fn similar(pool: &[&Line], said: &str) -> Vec<u32> {
    let wanted = squash(said);
    let spoken = words(said);
    let mut scored: Vec<(usize, u32)> = pool
        .iter()
        .filter(|l| acts(l) && l.node.name.chars().count() <= 80)
        .filter_map(|l| {
            let name = squash(&l.node.name);
            let shared = words(&l.node.name).iter().any(|w| spoken.contains(w));
            let away = distance(&name, &wanted);
            let near = away * 3 <= wanted.chars().count().max(3);
            (shared || near).then_some((if shared { away.min(5) } else { away }, l.r))
        })
        .collect();
    scored.sort_unstable();
    scored.into_iter().take(4).map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Vec<Intent> {
        parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn everyday_sentences() {
        let s = String::from;
        for (text, intent) in [
            ("click save", Intent::Click(s("save"))),
            (
                "Please click on the \"Save as\" button.",
                Intent::Click(s("\"Save as\" button")),
            ),
            ("press ctrl+s", Intent::Press(s("ctrl+s"))),
            ("type hello world", Intent::Type(s("hello world"), None)),
            (
                "type hello into the search box",
                Intent::Type(s("hello"), Some(s("search box"))),
            ),
            (
                "type I live in Rome",
                Intent::Type(s("I live in Rome"), None),
            ),
            (
                "type 'a then b' in Name",
                Intent::Type(s("a then b"), Some(s("Name"))),
            ),
            ("enter", Intent::Key(s("enter"))),
            (
                "fill Name with Ada Lovelace",
                Intent::Fill(s("Name"), s("Ada Lovelace")),
            ),
            ("clear the name field", Intent::Fill(s("name field"), s(""))),
            ("scroll down three", Intent::Scroll("down", 3)),
            ("scroll to the bottom", Intent::Key(s("ctrl+end"))),
            ("scroll to Terms", Intent::Show(s("Terms"))),
            (
                "wait for Saved for 5 seconds",
                Intent::WaitFor(s("Saved"), 5),
            ),
            ("go to example.com/x", Intent::Browse(s("example.com/x"))),
            ("open notes.txt", Intent::Open(s("notes.txt"))),
            ("switch to Notepad", Intent::Switch(s("Notepad"))),
            ("what's on screen?", Intent::Screen(None)),
            ("find price", Intent::Screen(Some(s("price")))),
        ] {
            assert_eq!(parsed(text), vec![intent], "{text}");
        }
        assert_eq!(
            parsed("open notepad, then type don't stop and then press enter").len(),
            3
        );
        for bad in ["", "  ", "click", "set Name", "make me a sandwich"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_as_people_say_them() {
        for (said, key) in [
            ("ctrl+s", "ctrl+s"),
            ("control s", "ctrl+s"),
            ("control plus shift plus t", "ctrl+shift+t"),
            ("page down", "pagedown"),
            ("the", ""),
            ("Enter key", "enter"),
            ("down arrow", "down"),
            ("f5", "f5"),
            ("5", ""),
            ("windows r", ""),
            ("Apply", ""),
        ] {
            assert_eq!(combo(said).unwrap_or_default(), key, "{said}");
        }
    }

    #[test]
    fn addresses_are_told_from_names_and_files() {
        assert_eq!(
            address("example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(address("http://a.b/c").as_deref(), Some("http://a.b/c"));
        for no in [
            "notepad",
            "report.pdf",
            "a b.com",
            "file://x",
            "me@x.com",
            r"C:\a.com",
        ] {
            assert_eq!(address(no), None, "{no}");
        }
    }

    #[test]
    fn risky_controls_are_known_by_their_words() {
        for yes in [
            "Send",
            "Delete file",
            "Place order",
            "Don't save",
            "Shut down",
            "Pay $20",
        ] {
            assert!(is_risky(yes), "{yes}");
        }
        for no in ["Sender", "Save", "Next", "Sort by name", "Search"] {
            assert!(!is_risky(no), "{no}");
        }
    }

    fn line(r: u32, role: Role, name: &str) -> Line {
        let acts = role != Role::Text;
        Line {
            r,
            parent: None,
            depth: 0,
            body: String::new(),
            hidden: false,
            priority: 0,
            node: crate::Node {
                role,
                name: name.into(),
                actions: if acts {
                    Actions::INVOKE
                } else {
                    Actions::default()
                },
                rect: crate::Rect {
                    x: 0,
                    y: 0,
                    w: 9,
                    h: 9,
                },
                ..Default::default()
            },
        }
    }

    #[test]
    fn names_find_the_control_meant_and_never_a_costly_guess() {
        let lines = [
            line(1, Role::Text, "Name"),
            line(2, Role::Edit, "Name"),
            line(3, Role::Button, "Don't save"),
            line(4, Role::Button, "Wi-Fi"),
            line(5, Role::Button, "Settings and more"),
            line(6, Role::Button, "Edit"),
            line(7, Role::Button, "Edit"),
            line(8, Role::Button, "Send later"),
            line(9, Role::Button, "9"),
        ];
        let at = |said: &str| pick(&lines, said, Use::Press);
        assert_eq!(at("name"), Ok(2));
        assert_eq!(at("wifi"), Ok(4));
        assert_eq!(at("wi-fi button"), Ok(4));
        assert_eq!(at("settings"), Ok(5));
        assert_eq!(at("[4]"), Ok(4));
        assert_eq!(at("four"), Ok(4));
        assert_eq!(at("9"), Ok(9));
        assert_eq!(at("edit"), Err(Miss::Several(vec![6, 7])));
        assert_eq!(at("second edit button"), Ok(7));
        // Only offered, never pressed.
        assert_eq!(at("save"), Err(Miss::None(vec![3])));
        assert_eq!(at("send"), Err(Miss::None(vec![8])));
        assert_eq!(at("banana"), Err(Miss::None(vec![])));
    }
}
