//! What the mochi says and does when it is called: it looks at the page the
//! person is on, offers help, and goes from box to box with them. They do the
//! typing and the pressing; it notices, and goes on by itself.
//!
//! It speaks up where people stop and wonder: what does this cost, is this
//! safe, did that work? It says only what it can see, and says so when it
//! cannot see it.

use super::talk::{self, Want};
use comochi_core::access::Assistant;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type At = [i32; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Act {
    /// Reading the page.
    #[default]
    Look,
    Hello,
    Help,
    /// Something went well.
    Cheer,
    /// Goes back to its own place.
    Bye,
}

/// What to show until the next one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cue {
    pub act: Act,
    pub title: String,
    pub note: String,
    pub picks: Vec<String>,
    /// How many of them, from the first, are switched on or off instead, and
    /// which are on.
    pub switches: Option<Vec<bool>>,
    /// The bubble has a box to write in, and this is in it.
    pub field: Option<String>,
    /// It waits for an answer here, not on the page.
    pub asks: bool,
    /// The microphone is open: it keeps quiet.
    pub listens: bool,
    /// To be read out to anyone, in place of its words.
    pub reads: Option<String>,
    /// How many are done, and how many there are.
    pub steps: Option<(usize, usize)>,
    /// What it is about, and what must stay in view.
    pub at: Option<At>,
    pub keep: Vec<At>,
    /// Where the page has words or buttons.
    pub taken: Vec<At>,
}

impl Cue {
    /// The same for the ear.
    pub fn aloud(&self) -> String {
        let end = |t: &str| {
            let t = t.trim();
            match t.chars().last() {
                None => String::new(),
                Some(c) if ".?!:\u{201D}".contains(c) => format!("{t} "),
                Some(_) => format!("{t}. "),
            }
        };
        format!("{}{}", end(&self.title), end(&self.note))
            .trim()
            .to_string()
    }
}

/// What the person did.
#[derive(Clone, Debug, PartialEq)]
pub enum Did {
    Picked(usize),
    /// Wrote this in the bubble's own box.
    Said(String),
    /// Would rather say it, with this in the box so far.
    Speak(String),
    /// Called it again.
    Called,
    Left,
}

pub const KEYS: &str = "Ctrl+Alt+M";
pub const TALK_KEYS: &str = "Ctrl+Alt+T";
pub const TALK: &str = "Talk to me";
pub const SETTINGS: &str = "Settings";
pub const YES: &str = "Yes, help me";
pub const TELL: &str = "What is this?";
pub const NO: &str = "No, thanks";
pub const SKIP: &str = "Skip this";
pub const STOP: &str = "Stop";
pub const SHOW: &str = "Show me";
pub const DONE: &str = "I'm done";
pub const DO: &str = "Do it for me";
pub const PUT: &str = "Put it in";
pub const MYSELF: &str = "I'll do it";
pub const SAY: &str = "Say it";
const SILENCE: &str = "Stop listening";
const ALL: &str = "Show the choices";
pub const MORE: &str = "More";
pub const PRESS: &str = "Press it for me";
pub const PRESS_IT: &str = "Yes, press it";
pub const NOT_YET: &str = "Not yet";
const IS: &str = "Yes";
const IS_NOT: &str = "No";
/// No more choices than this at a time.
const CHOICES: usize = 6;
/// A press that changed nothing is said after this long.
const NOTHING: Duration = Duration::from_secs(7);

/// How often it looks at what the person did.
const GLANCE: Duration = Duration::from_millis(350);
/// Nothing more typed for this long: the box is filled in.
const PAUSED: Duration = Duration::from_millis(2600);
/// Longer where the value is the person's own, and not seen here.
const PAUSED_OWN: Duration = Duration::from_secs(6);
/// After a press the page takes a moment to say what came of it.
const SETTLES: Duration = Duration::from_millis(900);
const LONGEST: usize = 110;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn list<'a>(page: &'a Value, key: &str) -> &'a [Value] {
    page[key].as_array().map_or(&[], Vec::as_slice)
}

fn place(v: &Value) -> Option<At> {
    let at = v["at"].as_array()?;
    let n = |i: usize| at.get(i)?.as_i64().map(|n| n as i32);
    let at = [n(0)?, n(1)?, n(2)?, n(3)?];
    (at[2] > 0 && at[3] > 0).then_some(at)
}

fn taken(page: &Value) -> Vec<At> {
    list(page, "taken")
        .iter()
        .filter_map(|at| place(&json!({ "at": at })))
        .collect()
}

fn picks(all: &[&str]) -> Vec<String> {
    all.iter().map(|p| (*p).to_string()).collect()
}

fn short(words: &str, most: usize) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= most {
        return words;
    }
    let cut: String = words.chars().take(most).collect();
    let whole = cut.rfind(' ').map_or(cut.as_str(), |at| &cut[..at]);
    format!("{}\u{2026}", whole.trim_end_matches([',', ';', ':']))
}

/// The page's own name, without the browser's.
pub fn name(title: &str) -> String {
    let title = title.split(" - Personal - ").next().unwrap_or(title);
    let title = [
        " - Google Chrome",
        " - Microsoft Edge",
        " - Microsoft\u{200b} Edge",
        " \u{2014} Mozilla Firefox",
        " - Brave",
        " - Guest",
        " - [Guest]",
        " - Opera",
    ]
    .iter()
    .fold(title, |t, end| t.strip_suffix(end).unwrap_or(t));
    short(title, 60)
}

/// What a sentence on the page says something costs. An amount alone is not
/// enough: "free over $30" is not a price.
pub fn price(page: &Value) -> Option<String> {
    const ABOUT: [&str; 7] = ["total", "price", "cost", "to pay", "amount", "fee", "due"];
    let amount = |t: &str| {
        t.char_indices().any(|(at, c)| {
            "$\u{a3}\u{20ac}\u{a5}\u{20b9}".contains(c)
                && t[at + c.len_utf8()..]
                    .trim_start()
                    .starts_with(|c: char| c.is_ascii_digit())
        })
    };
    let says = list(page, "says");
    says.iter().enumerate().find_map(|(i, one)| {
        let one = one.as_str()?;
        let words = one.to_lowercase();
        if !ABOUT.iter().any(|a| words.contains(a)) {
            return None;
        }
        if amount(one) {
            return Some(short(one, 60));
        }
        // "Total" in one place and "$24.50" in the next.
        let next = says.get(i + 1)?.as_str()?;
        (one.len() < 30 && next.len() < 30 && amount(next)).then(|| format!("{one} {next}"))
    })
}

fn about_paying(label: &str) -> bool {
    let label = label.to_lowercase();
    [
        "card",
        "cvv",
        "cvc",
        "expiry",
        "expiration",
        "account number",
        "iban",
    ]
    .iter()
    .any(|w| label.contains(w))
}

fn money(page: &Value) -> String {
    match price(page) {
        Some(price) => format!("The page says: \u{201C}{price}\u{201D}."),
        None => "I can't see what this costs, so check before you pay.".into(),
    }
}

fn open(q: &Value, seen: &HashSet<u64>) -> bool {
    !seen.contains(&q["r"].as_u64().unwrap_or_default())
        && (q["done"] != true || q["kind"] == "yesno")
}

pub fn hello(page: &Value) -> Cue {
    let left = list(page, "ask")
        .iter()
        .filter(|q| q["done"] != true)
        .count();
    let (note, picks) = match left {
        0 => (
            "There is nothing left to fill in here. Shall I tell you what this page is?".into(),
            picks(&[TELL, TALK, SETTINGS, NO]),
        ),
        1 => (
            "There is one box to fill in here. Shall I help you with it?".to_string(),
            picks(&[YES, TALK, SETTINGS, NO]),
        ),
        n => (
            format!("I can see {n} things to fill in here. Shall we do them together?"),
            picks(&[YES, TALK, SETTINGS, NO]),
        ),
    };
    Cue {
        act: Act::Hello,
        title: "Hi, I'm Mochi!".into(),
        note,
        picks,
        taken: taken(page),
        ..Cue::default()
    }
}

fn nothing_open() -> Cue {
    Cue {
        act: Act::Hello,
        title: "Hi, I'm Mochi!".into(),
        note: format!(
            "Open the page or program you want help with, then press {KEYS} or click me."
        ),
        picks: picks(&[TALK, SETTINGS, NO]),
        ..Cue::default()
    }
}

/// The page in a few words.
pub fn about(page: &Value) -> Cue {
    let asks = list(page, "ask");
    let left = asks.iter().filter(|q| q["done"] != true).count();
    let mut note = Vec::new();
    if let Some(first) = list(page, "says")
        .iter()
        .filter_map(Value::as_str)
        .find(|s| s.split_whitespace().count() > 3)
    {
        note.push(format!(
            "It says: \u{201C}{}\u{201D}",
            short(first, LONGEST)
        ));
    }
    match left {
        0 => {}
        1 => note.push("There is one box to fill in.".into()),
        n => note.push(format!("There are {n} things to fill in.")),
    }
    if asks.iter().any(|q| about_paying(text(q, "label"))) {
        note.push(format!("It asks for a bank card. {}", money(page)));
    }
    Cue {
        act: Act::Hello,
        title: name(text(page, "title")),
        note: note.join(" "),
        picks: if left > 0 {
            picks(&[YES, TALK, NO])
        } else {
            picks(&[TALK, NO])
        },
        taken: taken(page),
        ..Cue::default()
    }
}

/// Whether it can put the answer in. Passwords and cards are the person's own.
fn can_do(q: &Value) -> bool {
    matches!(text(q, "kind"), "text" | "choice" | "pick" | "yesno")
}

/// One thing to fill in.
pub fn step(page: &Value, q: &Value, steps: (usize, usize)) -> Cue {
    let label = text(q, "label");
    let first = steps.0 == 0;
    let mut note: Vec<String> = Vec::new();
    // Two of these in a row would look and sound as if nothing had happened.
    let asks = list(page, "ask");
    if let (true, Some(i)) = (label.is_empty(), asks.iter().position(|o| o["r"] == q["r"])) {
        note.push(format!("It is number {} of {}.", i + 1, asks.len()));
    }
    match text(q, "kind") {
        "own" if about_paying(label) => {
            note.push(money(page));
            note.push("Type it yourself. I don't read it.".into());
        }
        "own" => note.push("Only you should know this one. I don't read it.".into()),
        "yesno" => note.push("Tick it if you want it. If not, skip it.".into()),
        "choice" => note.push("Open the list and choose one.".into()),
        "pick" | "nameless" => note.push("Choose one.".into()),
        _ if first => note.push("Type it in the glowing box. I'll notice when you're done.".into()),
        _ => {}
    }
    // Only where the page says which ones it needs: others may find out later.
    let told = list(page, "ask").iter().any(|o| o["must"] == true);
    if told && q["must"] != true && text(q, "kind") != "yesno" {
        note.push("You may leave it empty.".into());
    }
    let after = list(page, "ask")
        .iter()
        .skip_while(|o| o["r"] != q["r"])
        .skip(1)
        .chain(list(page, "ends"))
        .filter_map(place)
        .collect();
    Cue {
        act: Act::Help,
        title: if label.is_empty() {
            "This one has no name on the page".into()
        } else {
            short(label, 70)
        },
        note: note.join(" "),
        picks: if can_do(q) {
            picks(&[DO, SKIP, STOP])
        } else {
            picks(&[SKIP, STOP])
        },
        steps: Some(steps),
        at: place(q),
        keep: after,
        taken: taken(page),
        ..Cue::default()
    }
}

/// The button that sends the page. Only one that says so: the first after the
/// boxes may well be Cancel.
fn sends(page: &Value) -> Option<&Value> {
    const NEVER: [&str; 11] = [
        "cancel", "back", "clear", "reset", "close", "delete", "remove", "previous", "exit",
        "discard", "without",
    ];
    const SENDS: [&str; 29] = [
        "track",
        "create",
        "submit",
        "send",
        "order",
        "pay",
        "buy",
        "purchase",
        "checkout",
        "check out",
        "book",
        "apply",
        "continue",
        "next",
        "save",
        "confirm",
        "register",
        "sign up",
        "sign in",
        "log in",
        "login",
        "join",
        "subscribe",
        "donate",
        "finish",
        "done",
        "search",
        "request",
        "reserve",
    ];
    let has = |name: &str, all: &[&str]| {
        let name: String = name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();
        let name = format!(
            " {} ",
            name.split_whitespace().collect::<Vec<_>>().join(" ")
        );
        all.iter().any(|w| name.contains(&format!(" {w} ")))
    };
    list(page, "ends").iter().find(|e| {
        let name = text(e, "name");
        // These are on many other buttons too, such as those of a picture show.
        let common = has(name, &["next", "continue", "done", "save", "search"]);
        has(name, &SENDS) && !has(name, &NEVER) && (!common || e["near"] != false)
    })
}

/// After the last one.
pub fn ending(page: &Value) -> Cue {
    let missing: Vec<&Value> = list(page, "ask")
        .iter()
        .filter(|q| q["must"] == true && q["done"] != true)
        .collect();
    let total = list(page, "ask").len();
    if let Some(one) = missing.first() {
        let label = short(text(one, "label"), 50);
        return Cue {
            act: Act::Help,
            title: "Nearly there!".into(),
            note: format!("The page still needs: {label}."),
            picks: picks(&[SHOW, STOP]),
            steps: Some((total - missing.len(), total)),
            at: place(one),
            taken: taken(page),
            ..Cue::default()
        };
    }
    let empty: Vec<&Value> = list(page, "ask")
        .iter()
        .filter(|q| q["done"] != true)
        .collect();
    let left = match empty.as_slice() {
        [] => String::new(),
        [one] if !text(one, "label").is_empty() => {
            format!("Still empty: {}. ", short(text(one, "label"), 50))
        }
        some => format!("Still empty: {} of {total}. ", some.len()),
    };
    let end = sends(page);
    let paying = list(page, "ask")
        .iter()
        .any(|q| about_paying(text(q, "label")) && q["done"] == true);
    let note = match end {
        Some(end) => {
            let button = short(text(end, "name"), 40);
            let cost = if paying {
                format!(" {}", money(page))
            } else {
                String::new()
            };
            format!("Look it over. \u{201C}{button}\u{201D} sends it, so press it only when you're ready.{cost}")
        }
        None => "Look it over before you go on.".into(),
    };
    Cue {
        act: Act::Cheer,
        title: if empty.is_empty() {
            "All filled in!".into()
        } else {
            "That was the last one!".into()
        },
        note: left + &note,
        picks: if end.is_some() {
            picks(&[PRESS, DONE])
        } else {
            picks(&[DONE])
        },
        steps: Some((total, total)),
        at: end.and_then(place),
        taken: taken(page),
        ..Cue::default()
    }
}

/// What was answered, to be looked over. What is the person's own is not read.
fn answers(page: &Value) -> Vec<String> {
    list(page, "ask")
        .iter()
        .filter(|q| q["done"] == true)
        .map(|q| {
            let label = short(text(q, "label"), 30);
            match text(q, "kind") {
                "own" => format!("{label}: filled in"),
                _ => format!("{label}: {}", short(text(q, "value"), 36)),
            }
        })
        .collect()
}

/// Before it presses what sends the page.
pub fn confirm(page: &Value, end: &Value) -> Cue {
    const MOST: usize = 9;
    let mut note = answers(page);
    if note.len() > MOST {
        let more = note.len() - MOST;
        note.truncate(MOST);
        note.push(format!("and {more} more on the page"));
    }
    let paying = list(page, "ask")
        .iter()
        .any(|q| about_paying(text(q, "label")));
    if paying || price(page).is_some() {
        note.push(money(page));
    }
    Cue {
        act: Act::Help,
        title: format!(
            "Shall I press \u{201C}{}\u{201D}?",
            short(text(end, "name"), 40)
        ),
        note: note.join("\n"),
        picks: picks(&[PRESS_IT, NOT_YET]),
        at: place(end),
        taken: taken(page),
        asks: true,
        ..Cue::default()
    }
}

/// What a page says now that it did not say before, if it is another page or
/// has something new to say.
pub fn news(before: &Value, now: &Value) -> Option<Cue> {
    let old: HashSet<&str> = list(before, "says")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let fresh = list(now, "says")
        .iter()
        .filter_map(Value::as_str)
        .find(|s| !old.contains(s) && s.split_whitespace().count() > 1);
    let gone = list(now, "ask").len() * 2 < list(before, "ask").len();
    let other = text(before, "title") != text(now, "title") && gone;
    if fresh.is_none() && !other {
        return None;
    }
    let says = fresh.map_or_else(|| name(text(now, "title")), |f| short(f, LONGEST));
    Some(Cue {
        act: if other { Act::Cheer } else { Act::Hello },
        title: if other {
            "That did something!".into()
        } else {
            "The page has something to say".into()
        },
        note: format!("It says: \u{201C}{says}\u{201D}"),
        picks: picks(&[DONE]),
        taken: taken(now),
        ..Cue::default()
    })
}

fn bye(words: &str) -> Cue {
    Cue {
        act: Act::Bye,
        title: words.into(),
        note: format!("Press {KEYS} or click me when you want me."),
        ..Cue::default()
    }
}

fn farewell(words: &str) -> Box<Cue> {
    Box::new(bye(words))
}

/// The person went on somewhere else.
pub fn gone() -> Cue {
    bye("Okay!")
}

/// Sent away before it had finished asking.
pub fn later() -> Cue {
    bye("Okay!")
}

/// Reads the page, or brings a part of it into view.
pub trait Eyes {
    fn page(&mut self) -> Result<Value, String>;
    fn bring(&mut self, r: &Value);
    /// Whether that place can be seen.
    fn seen(&self, at: At) -> bool;
    /// What can be chosen there.
    fn choices(&mut self, q: &Value) -> Vec<String>;
    /// Listens for one of these, or for anything if there are none, until it is
    /// told to stop.
    fn hear(&mut self, names: &[String], stop: Arc<AtomicBool>) -> Receiver<Heard>;
    /// Listens for a wish: one of these, or "open" and the like.
    fn wish(&mut self, known: &[String], stop: Arc<AtomicBool>) -> Receiver<Heard>;
    /// Does what plain words say, in the window it helps with.
    fn carry_out(&mut self, words: &str) -> Result<(), String>;
    /// The AI the person wants to answer questions, by name.
    fn ai(&self) -> Option<String>;
    fn ask_ai(&mut self, question: &str) -> Receiver<Result<String, String>>;
    fn stop_ai(&mut self);
    /// Puts an answer in. The page as it is then, if it kept the answer.
    fn put(&mut self, q: &Value, to: &str) -> Result<Value, String>;
    /// Puts the keyboard there.
    fn enter(&mut self, r: &Value);
    /// Presses it. Only ever after the person said yes to that.
    fn press(&mut self, r: &Value) -> Result<(), String>;
}

/// What was said, or none if nothing was understood.
pub type Heard = Result<Option<String>, String>;

enum Next {
    /// It was filled in, or the person went to another one.
    On(Value),
    Skip,
    /// The person wants it done for them, or would rather do it.
    Do,
    Show,
    End(Box<Cue>),
}

/// A page may still be moving after it was scrolled.
const STOPS: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 500 });
/// How long it waits for a page by itself, in looks.
const LOOKS: usize = 4;

/// The page, once there is one. None: sent away meanwhile.
fn loaded(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    mut page: Value,
) -> Option<Value> {
    const AGAIN: &str = "Look again";
    let mut looks = 0;
    while page["loading"] == true {
        let waits = looks < LOOKS;
        let cue = Cue {
            act: if waits { Act::Look } else { Act::Hello },
            title: "I can't see this page yet".into(),
            note: if waits {
                "It is still loading. I'll keep looking.".into()
            } else {
                "It takes long to load. I can look again, or you call me when it is there.".into()
            },
            picks: if waits {
                picks(&[NO])
            } else {
                picks(&[AGAIN, NO])
            },
            ..Cue::default()
        };
        if waits {
            if looks == 0 {
                show(cue);
            }
            match did.try_recv() {
                Ok(Did::Called) | Err(std::sync::mpsc::TryRecvError::Empty) => {}
                _ => return None,
            }
            looks += 1;
        } else if choose(show, did, &cue)? == 0 {
            looks = 0;
        } else {
            return None;
        }
        if let Ok(new) = eyes.page() {
            page = new;
        }
    }
    Some(page)
}

/// How a visit ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Left {
    Done,
    /// The person wants to change how it helps.
    Settings,
}

/// From being called to being sent away. `with_me`: the person would rather tell
/// it the answers than fill them in. `talk`: they called it to say something.
pub fn help(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    with_me: bool,
    talk: bool,
) -> Left {
    show(Cue::default());
    let page = eyes.page().unwrap_or_else(|why| {
        if !why.is_empty() {
            eprintln!("buddy: {why}");
        }
        Value::Null
    });
    let Some(page) = loaded(eyes, show, did, page) else {
        show(bye("Okay!"));
        return Left::Done;
    };
    let first = if page.is_null() {
        nothing_open()
    } else {
        hello(&page)
    };
    let mut cue = first.clone();
    let mut talking = talk;
    loop {
        let wanted = if std::mem::take(&mut talking) {
            match converse(eyes, show, did, &page) {
                Some(want) => want,
                None => {
                    show(bye("Okay!"));
                    return Left::Done;
                }
            }
        } else {
            show(cue.clone());
            match did.recv() {
                Ok(Did::Picked(n)) => match cue.picks.get(n).map(String::as_str) {
                    Some(TELL) => Want::About,
                    Some(YES) => Want::Help(None),
                    Some(SETTINGS) => Want::Settings,
                    Some(TALK) => {
                        talking = true;
                        continue;
                    }
                    _ => Want::Leave,
                },
                Ok(Did::Called) => continue,
                _ => Want::Leave,
            }
        };
        match wanted {
            Want::Help(how) if !page.is_null() => {
                let last = together(eyes, show, did, how.unwrap_or(with_me));
                show(last);
                return Left::Done;
            }
            Want::About if !page.is_null() => cue = about(&page),
            Want::Settings => return Left::Settings,
            Want::Help(_) | Want::About => cue = nothing_open(),
            _ => {
                show(bye("Okay!"));
                return Left::Done;
            }
        }
    }
}

fn say_cue(title: &str, note: String, all: &[&str], page: &Value) -> Cue {
    Cue {
        act: Act::Hello,
        title: title.into(),
        note,
        picks: picks(all),
        asks: true,
        taken: taken(page),
        ..Cue::default()
    }
}

/// Listens, or lets them type, and does what was asked. What is left for the
/// caller is help with the page, its settings, or to go. None: sent away.
fn converse(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    page: &Value,
) -> Option<Want> {
    const DO_IT: &str = "Yes, do it";
    const ASK_IT: &str = "Yes, ask";
    const TYPE: &str = "Type it";
    const TELL_ME: &str = "Ask";
    let names: Vec<String> = ["press", "ends"]
        .iter()
        .flat_map(|part| list(page, part))
        .map(|p| text(p, "name").to_string())
        .filter(|n| !n.is_empty())
        .collect();
    let mut known: Vec<String> = talk::sentences().collect();
    known.extend(names.iter().cloned());
    let base = say_cue("What can I do?", String::new(), &[], page);
    let hint = if eyes.ai().is_some() {
        "You can say \u{201C}help me with this\u{201D}, \u{201C}read this to me\u{201D} or \
         \u{201C}open\u{201D} and a name. For a question, start with \u{201C}ask\u{201D}."
    } else {
        "You can say \u{201C}help me with this\u{201D}, \u{201C}read this to me\u{201D} or \
         \u{201C}open\u{201D} and a name."
    };
    // Said, or typed when that is wanted instead.
    let mut typing = false;
    loop {
        let words = if typing {
            let mut note = "Type what you want.".to_string();
            loop {
                let cue = Cue {
                    note: note.clone(),
                    picks: picks(&[TELL_ME, TALK, NO]),
                    field: Some(String::new()),
                    ..base.clone()
                };
                show(cue.clone());
                match did.recv() {
                    Ok(Did::Said(words)) if !words.trim().is_empty() => break words,
                    Ok(Did::Said(_)) => note = "Write here first what you want.".into(),
                    Ok(Did::Picked(n)) if cue.picks.get(n).is_some_and(|p| p == TALK) => {
                        typing = false;
                        break String::new();
                    }
                    Ok(Did::Called | Did::Speak(_)) => {}
                    _ => return None,
                }
            }
        } else {
            let asked = Cue {
                note: format!("I'm listening. {hint}"),
                ..base.clone()
            };
            let heard = listen_as(eyes, show, did, asked, |eyes, stop| eyes.wish(&known, stop));
            match heard? {
                Ok(words) => words,
                Err(why) => {
                    let cue = say_cue(
                        "Shall we try again?",
                        format!("{why} {hint}"),
                        &[TALK, TYPE, NO],
                        page,
                    );
                    match choose(show, did, &cue)? {
                        0 => {}
                        1 => typing = true,
                        _ => return None,
                    }
                    continue;
                }
            }
        };
        if words.is_empty() {
            continue;
        }
        let more = match talk::want(&words, &names) {
            Want::Do { words, ask } => {
                if ask {
                    let note = format!("I heard \u{201C}{words}\u{201D}. Shall I do that?");
                    let cue = say_cue("Just to be sure", note, &[DO_IT, TALK, TYPE, NO], page);
                    match choose(show, did, &cue)? {
                        0 => {}
                        1 => continue,
                        2 => {
                            typing = true;
                            continue;
                        }
                        _ => return None,
                    }
                }
                let (title, note) = match eyes.carry_out(&words) {
                    Ok(()) => ("Done!", format!("I did this: {words}.")),
                    Err(why) => ("I couldn't do that", why),
                };
                say_cue(title, note, &[TALK, TYPE, DONE], page)
            }
            Want::Read => {
                let all = reading(page);
                if all.is_empty() {
                    let note = "I can't see any words to read here.".into();
                    say_cue("Nothing to read", note, &[TALK, TYPE, DONE], page)
                } else {
                    Cue {
                        reads: Some(all),
                        ..say_cue(
                            &name(text(page, "title")),
                            "I'm reading it to you.".into(),
                            &[STOP, TALK],
                            page,
                        )
                    }
                }
            }
            Want::Question(question) => {
                if let Some(ai) = eyes.ai() {
                    // Words are easily misheard, and these leave the computer.
                    if !typing {
                        let note = format!(
                            "I heard \u{201C}{}\u{201D}. Shall I ask {ai} that?",
                            short(&question, 120)
                        );
                        let all = [ASK_IT, TALK, TYPE, NO];
                        let cue = say_cue("Just to be sure", note, &all, page);
                        match choose(show, did, &cue)? {
                            0 => {}
                            1 => continue,
                            2 => {
                                typing = true;
                                continue;
                            }
                            _ => return None,
                        }
                    }
                    answer(eyes, show, did, &question, page, &ai)?
                } else {
                    let note = format!(
                        "I heard \u{201C}{}\u{201D}. I can't answer questions like that by \
                         myself. An AI can, if you turn it on in my settings. {hint}",
                        short(&question, 80)
                    );
                    say_cue("I don't know that one", note, &[TALK, SETTINGS, NO], page)
                }
            }
            other => return Some(other),
        };
        let pick = choose(show, did, &more)?;
        match more.picks[pick].as_str() {
            TALK => typing = false,
            TYPE => typing = true,
            SETTINGS => return Some(Want::Settings),
            _ => return None,
        }
    }
}

/// Which button was pressed. None: sent away.
fn choose(show: &mut dyn FnMut(Cue), did: &Receiver<Did>, cue: &Cue) -> Option<usize> {
    loop {
        show(cue.clone());
        match did.recv() {
            Ok(Did::Picked(n)) if n < cue.picks.len() => return Some(n),
            Ok(Did::Left) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// All the words of the page, for the ear.
fn reading(page: &Value) -> String {
    const MOST: usize = 6000;
    let mut all = String::new();
    for one in list(page, "says").iter().filter_map(Value::as_str) {
        if all.len() + one.len() > MOST {
            break;
        }
        all.push_str(one.trim());
        all.push_str(if one.trim_end().ends_with(['.', '!', '?', ':']) {
            " "
        } else {
            ". "
        });
    }
    all.trim().to_string()
}

/// What an AI says to a question.
fn answer(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    question: &str,
    page: &Value,
    ai: &str,
) -> Option<Cue> {
    const MOST_SAID: usize = 420;
    let note = format!("You asked: \u{201C}{}\u{201D}", short(question, 90));
    show(Cue {
        act: Act::Look,
        ..say_cue(&format!("Let me ask {ai}"), note, &[STOP], page)
    });
    let coming = eyes.ask_ai(question);
    let (title, note) = loop {
        match coming.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(said)) => break ("Here is the answer", short(&said, MOST_SAID)),
            Ok(Err(why)) => break ("No answer this time", short(&why, MOST_SAID)),
            Err(RecvTimeoutError::Disconnected) => {
                break ("No answer this time", "Something went wrong.".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        match did.try_recv() {
            Ok(Did::Picked(_) | Did::Left) => {
                eyes.stop_ai();
                return None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
            _ => {}
        }
    };
    Some(say_cue(title, note, &[TALK, "Type it", DONE], page))
}

/// Box by box. What it gives back is its goodbye.
fn together(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    mut doing: bool,
) -> Cue {
    let mut seen: HashSet<u64> = HashSet::new();
    let Ok(mut page) = eyes.page() else {
        return bye("That page has closed.");
    };
    loop {
        let asks = list(&page, "ask");
        let total = asks.len();
        // The one they are in, or else the first one left.
        let now = asks
            .iter()
            .find(|q| q["here"] == true && open(q, &seen))
            .or_else(|| asks.iter().find(|q| open(q, &seen)))
            .cloned();
        let Some(q) = now else {
            match finish(eyes, show, did, &page, &mut seen) {
                Next::On(new) => page = new,
                Next::End(cue) => return *cue,
                Next::Skip | Next::Do | Next::Show => {}
            }
            continue;
        };
        if place(&q).is_none_or(|at| !eyes.seen(at)) {
            eyes.bring(&q["r"]);
            if let Ok(new) = eyes.page() {
                page = new;
            }
            // Pages keep some for later, or for a window that is closed. What
            // cannot be seen cannot be filled in.
            let there = |eyes: &dyn Eyes, page: &Value| {
                let it = list(page, "ask").iter().find(|o| o["r"] == q["r"]);
                it.and_then(place).is_some_and(|at| eyes.seen(at))
            };
            if !there(eyes, &page) {
                std::thread::sleep(STOPS);
                if let Ok(new) = eyes.page() {
                    page = new;
                }
                if !there(eyes, &page) {
                    seen.insert(q["r"].as_u64().unwrap_or_default());
                    continue;
                }
            }
        }
        let done = list(&page, "ask")
            .iter()
            .filter(|q| !open(q, &seen))
            .count();
        let q = list(&page, "ask")
            .iter()
            .find(|o| o["r"] == q["r"])
            .unwrap_or(&q)
            .clone();
        let r = q["r"].as_u64().unwrap_or_default();
        let next = if doing && can_do(&q) {
            do_it(eyes, show, did, &page, &q, (done, total))
        } else {
            if doing {
                // Theirs to type, and ready for it.
                eyes.enter(&q["r"]);
            }
            show(step(&page, &q, (done, total)));
            wait_for(eyes, show, did, &q, &page, &seen, (done, total))
        };
        match next {
            Next::Do => doing = true,
            Next::Show => doing = false,
            Next::On(new) => {
                let filled = list(&new, "ask")
                    .iter()
                    .any(|o| o["r"] == q["r"] && (o["done"] == true));
                if filled {
                    seen.insert(r);
                }
                page = new;
            }
            Next::Skip => {
                seen.insert(r);
                if let Ok(new) = eyes.page() {
                    page = new;
                }
            }
            Next::End(cue) => return *cue,
        }
    }
}

/// Listens for one answer. `Err` says why there is none; none at all: it was
/// sent away.
fn listen(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    base: &Cue,
    all: &[String],
) -> Option<Result<String, String>> {
    let note = match all.len() {
        0 => "I'm listening. Say your answer.".into(),
        1..=CHOICES => format!("I'm listening. Say one of these: {}.", all.join(", ")),
        _ => "I'm listening. Say the one you want.".into(),
    };
    let cue = Cue {
        note,
        field: None,
        ..base.clone()
    };
    listen_as(eyes, show, did, cue, |eyes, stop| eyes.hear(all, stop))
}

fn listen_as(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    cue: Cue,
    begin: impl FnOnce(&mut dyn Eyes, Arc<AtomicBool>) -> Receiver<Heard>,
) -> Option<Result<String, String>> {
    const UNHEARD: &str = "I didn't catch that.";
    show(Cue {
        picks: picks(&[SILENCE]),
        listens: true,
        ..cue
    });
    let stop = Arc::new(AtomicBool::new(false));
    let heard = begin(eyes, Arc::clone(&stop));
    loop {
        match heard.recv_timeout(Duration::from_millis(60)) {
            Ok(Ok(Some(words))) => return Some(Ok(words)),
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => {
                return Some(Err(UNHEARD.into()));
            }
            Ok(Err(why)) => return Some(Err(why)),
            Err(RecvTimeoutError::Timeout) => {}
        }
        match did.try_recv() {
            Ok(Did::Picked(_)) => {
                stop.store(true, SeqCst);
                return Some(Err("Okay, I stopped listening.".into()));
            }
            Ok(Did::Left) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                stop.store(true, SeqCst);
                return None;
            }
            _ => {}
        }
    }
}

/// Asks for the answer and puts it in, or says why it could not.
fn do_it(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    page: &Value,
    q: &Value,
    steps: (usize, usize),
) -> Next {
    let kind = text(q, "kind");
    let mut all = match kind {
        "text" => Vec::new(),
        "yesno" => picks(&[IS, IS_NOT]),
        _ => eyes.choices(q),
    };
    all.retain(|c| !c.trim().is_empty());
    // A list that does not say what is in it can still be written in.
    let write = all.is_empty();
    let may = if q["must"] == true {
        ""
    } else {
        " You may skip it."
    };
    let base = Cue {
        asks: true,
        ..step(page, q, steps)
    };
    let (mut from, mut words) = (0, text(q, "value").to_string());
    let mut trouble: Option<String> = None;
    // The choice it heard, which may not be the one that was meant.
    let mut heard: Option<String> = None;
    loop {
        if let Some(choice) = heard.take() {
            let asked = Cue {
                note: format!("I heard \u{201C}{choice}\u{201D}. Shall I put that in?"),
                picks: picks(&[PUT, SAY, ALL]),
                ..base.clone()
            };
            show(asked.clone());
            let to = match did.recv() {
                Ok(Did::Picked(n)) => asked.picks.get(n).map(String::as_str),
                Ok(Did::Left) | Err(_) => return Next::End(farewell("Okay, I'll stop.")),
                Ok(_) => None,
            };
            match to {
                Some(PUT) => match eyes.put(q, &choice) {
                    Ok(page) => return Next::On(page),
                    Err(why) => trouble = Some(why),
                },
                Some(SAY) => match listen(eyes, show, did, &base, &all) {
                    Some(Ok(words)) => {
                        heard = Some(words);
                        continue;
                    }
                    Some(Err(why)) => trouble = Some(why),
                    None => return Next::End(farewell("Okay, I'll stop.")),
                },
                Some(ALL) => trouble = None,
                _ => {
                    heard = Some(choice);
                    continue;
                }
            }
        }
        let here: Vec<String> = all
            .iter()
            .skip(from)
            .take(CHOICES)
            .map(|c| short(c, 34))
            .collect();
        let count = here.len();
        let mut buttons = if write { picks(&[PUT]) } else { here };
        if all.len() > CHOICES {
            buttons.push(MORE.into());
        }
        buttons.push(SAY.into());
        if kind != "yesno" {
            buttons.push(SKIP.into());
        }
        buttons.push(MYSELF.into());
        let note = match (&trouble, write, kind) {
            (Some(why), ..) => why.clone(),
            (_, true, _) => format!("Tell me here, and I'll put it in.{may}"),
            (_, _, "yesno") => "Do you want this?".into(),
            _ => format!("Which one? I'll choose it on the page.{may}"),
        };
        show(Cue {
            note,
            picks: buttons.clone(),
            field: write.then(|| words.clone()),
            ..base.clone()
        });
        let to = match did.recv() {
            Ok(Did::Said(said)) if write => {
                words = said.trim().to_string();
                if words.is_empty() {
                    trouble = Some("Write your answer here first.".into());
                    continue;
                }
                words.clone()
            }
            Ok(Did::Speak(so_far)) => {
                words = so_far;
                match listen(eyes, show, did, &base, &[]) {
                    // To be looked over before it goes in.
                    Some(Ok(said)) => {
                        words = said;
                        trouble = Some("This is what I heard. Change it, or put it in.".into());
                    }
                    Some(Err(why)) => trouble = Some(why),
                    None => return Next::End(farewell("Okay, I'll stop.")),
                }
                continue;
            }
            Ok(Did::Picked(n)) if !write && n < count => all[from + n].clone(),
            Ok(Did::Picked(n)) => match buttons.get(n).map(String::as_str) {
                Some(MORE) => {
                    from = if from + CHOICES < all.len() {
                        from + CHOICES
                    } else {
                        0
                    };
                    continue;
                }
                // The box is always there to speak into, this is for the rest.
                Some(SAY) => match listen(eyes, show, did, &base, &all) {
                    Some(Ok(words)) => {
                        trouble = None;
                        heard = Some(words);
                        continue;
                    }
                    Some(Err(why)) => {
                        trouble = Some(why);
                        continue;
                    }
                    None => return Next::End(farewell("Okay, I'll stop.")),
                },
                Some(SKIP) => return Next::Skip,
                Some(MYSELF) => return Next::Show,
                _ => continue,
            },
            Ok(Did::Called | Did::Said(_)) => continue,
            Ok(Did::Left) | Err(_) => return Next::End(farewell("Okay, I'll stop.")),
        };
        match eyes.put(q, &to) {
            Ok(page) => return Next::On(page),
            Err(why) => trouble = Some(why),
        }
    }
}

/// Until this one is filled in.
fn wait_for(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    q: &Value,
    first: &Value,
    seen: &HashSet<u64>,
    steps: (usize, usize),
) -> Next {
    let buttons = step(first, q, steps).picks;
    let mut value = (q["value"].clone(), q["done"].clone());
    let mut since = Instant::now();
    let mut at = place(q);
    // Not every program says where the keyboard is; without that, only a pause
    // tells that they have finished.
    let mut typing = q["here"] == true;
    let mut lost = 0;
    loop {
        match did.recv_timeout(GLANCE) {
            Ok(Did::Picked(n)) if n < buttons.len() && buttons[n] == SKIP => return Next::Skip,
            Ok(Did::Picked(n)) if n < buttons.len() && buttons[n] == DO => return Next::Do,
            Ok(Did::Said(_) | Did::Speak(_)) => {}
            Ok(Did::Picked(_) | Did::Left) | Err(RecvTimeoutError::Disconnected) => {
                return Next::End(farewell("Okay, I'll stop."));
            }
            Ok(Did::Called) => show(step(first, q, steps)),
            Err(RecvTimeoutError::Timeout) => {}
        }
        let page = match eyes.page() {
            Ok(page) => page,
            Err(_) if lost < 6 => {
                lost += 1;
                continue;
            }
            Err(_) => return Next::End(farewell("That page has closed.")),
        };
        lost = 0;
        let asks = list(&page, "ask");
        let Some(now) = asks.iter().find(|o| o["r"] == q["r"]) else {
            // Sent early, or another page.
            return match news(first, &page) {
                Some(cue) => Next::End(Box::new(told(eyes, show, did, cue))),
                None => Next::On(page),
            };
        };
        let new = (now["value"].clone(), now["done"].clone());
        if new != value {
            value = new;
            since = Instant::now();
            // A list, a tick or a choice is done at once.
            if matches!(text(now, "kind"), "choice" | "pick" | "yesno") && now["done"] == true {
                return Next::On(page);
            }
        }
        let elsewhere = asks
            .iter()
            .any(|o| o["here"] == true && o["r"] != q["r"] && open(o, seen));
        let pause = if text(now, "kind") == "own" {
            PAUSED_OWN
        } else {
            PAUSED
        };
        let filled = now["done"] == true && now["kind"] != "yesno";
        let went = typing && now["here"] != true;
        typing |= now["here"] == true;
        if (filled && (went || since.elapsed() > pause)) || elsewhere {
            return Next::On(page);
        }
        // Scrolled, or the page moved: it goes along.
        let here = place(now);
        if here.is_some_and(|h| at.is_none_or(|a| moved(a, h)))
            && here.is_some_and(|h| eyes.seen(h))
        {
            at = here;
            show(step(&page, now, steps));
        }
    }
}

fn moved(a: At, b: At) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > 6)
}

/// All are filled in or skipped: until the person presses the page's own button.
fn finish(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    page: &Value,
    seen: &mut HashSet<u64>,
) -> Next {
    if let Some(end) = sends(page) {
        if place(end).is_none_or(|at| !eyes.seen(at)) {
            eyes.bring(&end["r"]);
        }
    }
    let page = eyes.page().unwrap_or_else(|_| page.clone());
    let cue = ending(&page);
    show(cue.clone());
    let missing = cue.picks.first().is_some_and(|p| p == SHOW);
    let mut pressed: Option<Instant> = None;
    let mut lost = 0;
    loop {
        match did.recv_timeout(GLANCE) {
            Ok(Did::Picked(0)) if missing => {
                for q in list(&page, "ask") {
                    if q["must"] == true && q["done"] != true {
                        seen.remove(&q["r"].as_u64().unwrap_or_default());
                    }
                }
                return Next::On(page);
            }
            Ok(Did::Called) => show(cue.clone()),
            Ok(Did::Picked(n)) if cue.picks.get(n).is_some_and(|p| p == PRESS) => {
                match press(eyes, show, did, &page) {
                    Ok(true) => pressed = Some(Instant::now()),
                    Ok(false) => show(cue.clone()),
                    Err(why) => show(Cue {
                        act: Act::Help,
                        title: "I didn't press it".into(),
                        note: why,
                        ..cue.clone()
                    }),
                }
            }
            Ok(_) | Err(RecvTimeoutError::Disconnected) => {
                return Next::End(farewell("Glad I could help!"));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = match eyes.page() {
            Ok(now) => now,
            Err(_) if lost < 6 => {
                lost += 1;
                continue;
            }
            Err(_) => return Next::End(farewell("That page has closed.")),
        };
        lost = 0;
        if news(&page, &now).is_some() {
            std::thread::sleep(SETTLES);
            let now = eyes.page().unwrap_or(now);
            if let Some(cue) = news(&page, &now) {
                return Next::End(Box::new(told(eyes, show, did, cue)));
            }
        }
        if pressed.is_some_and(|p| p.elapsed() > NOTHING) {
            pressed = None;
            show(Cue {
                act: Act::Help,
                title: "I pressed it".into(),
                note: "I can't see that anything changed. Look at the page before you press it \
                       again."
                    .into(),
                picks: picks(&[DONE]),
                ..cue.clone()
            });
        }
    }
}

/// Reads the answers back, and presses the button only on a yes to just those.
fn press(
    eyes: &mut dyn Eyes,
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    page: &Value,
) -> Result<bool, String> {
    const GONE: &str = "That button is not there any more.";
    let wanted = sends(page).ok_or(GONE)?.clone();
    loop {
        let now = eyes.page()?;
        let same = |p: &Value| {
            list(p, "ends")
                .iter()
                .find(|e| e["r"] == wanted["r"] && e["name"] == wanted["name"])
                .cloned()
        };
        let asked = confirm(&now, &same(&now).ok_or(GONE)?);
        show(asked.clone());
        match did.recv() {
            Ok(Did::Picked(n)) if asked.picks.get(n).is_some_and(|p| p == PRESS_IT) => {}
            Ok(Did::Called | Did::Said(_)) => continue,
            _ => return Ok(false),
        }
        // What was agreed to is what is sent: changed since, it asks again.
        let then = eyes.page()?;
        let end = same(&then).ok_or(GONE)?;
        if confirm(&then, &end).note != asked.note {
            continue;
        }
        // CoMochi asks by itself before such a press, and nobody can answer that
        // but the person. It should not come as a surprise.
        let careful = list(&then, "press")
            .iter()
            .any(|p| p["r"] == end["r"] && p["careful"] == true);
        show(Cue {
            act: Act::Help,
            title: if careful {
                "One last check".into()
            } else {
                "Pressing it now".into()
            },
            note: if careful {
                "This can't be undone, so a window asks you once more. Choose \u{201C}Yes, \
                 this once\u{201D} there."
                    .into()
            } else {
                String::new()
            },
            at: place(&end),
            taken: taken(&then),
            ..Cue::default()
        });
        return eyes.press(&end["r"]).map(|()| true);
    }
}

/// How the person wants to be helped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ways {
    pub aloud: bool,
    pub bigger: bool,
    pub easier: bool,
    /// It fills things in, and they tell it what.
    pub with_me: bool,
    /// It comes when its name is said.
    pub hears: bool,
    /// Who answers questions.
    pub ai: Assistant,
    /// It stays above other windows.
    pub on_top: bool,
}

pub const ALOUD: &str = "Read things to me";
pub const BIGGER: &str = "Bigger words for Mochi";
pub const EASIER: &str = "Bigger buttons for Mochi";
pub const NEXT: &str = "Next";
pub const SHOW_ME: &str = "Show me how";
pub const WITH_ME: &str = "Do it with me";
pub const LATER: &str = "Not now";
pub const HEARS: &str = "Come when I say \u{201C}Hey Mochi\u{201D}";
const NOBODY: &str = "Nobody";
const ANOTHER: &str = "Another AI";
const ON_TOP: &str = "Stay above windows";
const CHAT: &str = "Chat";
const ALL_SETTINGS: &str = "All settings";
const HIDE: &str = "Hide Mochi";
const BACK: &str = "Go back";

/// What its settings lead to, outside its bubble.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    /// The window where any AI can be set up.
    Ai,
    Chat,
    All,
    Hide,
}

/// What came of asking how it should help.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Met {
    Ways(Ways),
    Later,
    /// The person went to one of the other places.
    Gone,
}

/// The first time: says who it is, and asks what would help. `keep` is told of
/// every choice at once, so that the next question already comes that way.
/// `ais`: the ones that can be used at once. `again`: not the first time.
pub fn meet(
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    now: Ways,
    keep: &mut dyn FnMut(Ways),
    go: &mut dyn FnMut(Go),
    ais: &[(Assistant, String)],
    again: bool,
) -> Met {
    ask_all(show, did, now, keep, go, ais, again).unwrap_or(Met::Later)
}

fn ask_all(
    show: &mut dyn FnMut(Cue),
    did: &Receiver<Did>,
    now: Ways,
    keep: &mut dyn FnMut(Ways),
    go: &mut dyn FnMut(Go),
    ais: &[(Assistant, String)],
    again: bool,
) -> Option<Met> {
    let mut ways = now;
    let ask = |title: &str, note: &str, all: &[&str]| Cue {
        act: Act::Hello,
        title: title.into(),
        note: note.into(),
        picks: picks(all),
        asks: true,
        ..Cue::default()
    };
    loop {
        let all = [ALOUD, BIGGER, EASIER, NEXT, MORE];
        let cue = Cue {
            switches: Some(vec![ways.aloud, ways.bigger, ways.easier]),
            ..ask(
                "Hi, I'm Mochi!",
                "I help with pages and forms. What would make me easier to use? This changes \
                 me, not the page. Pick any, or just press Next.",
                &all[..if again { 5 } else { 4 }],
            )
        };
        match choose(show, did, &cue)? {
            0 => ways.aloud = !ways.aloud,
            1 => ways.bigger = !ways.bigger,
            2 => ways.easier = !ways.easier,
            3 => break,
            _ => loop {
                let cue = Cue {
                    switches: Some(vec![ways.on_top]),
                    ..ask(
                        "More",
                        "The rest is in a window of its own, for you or a helper.",
                        &[ON_TOP, CHAT, ALL_SETTINGS, HIDE, BACK],
                    )
                };
                let to = match choose(show, did, &cue)? {
                    0 => {
                        ways.on_top = !ways.on_top;
                        keep(ways);
                        continue;
                    }
                    1 => Go::Chat,
                    2 => Go::All,
                    3 => Go::Hide,
                    _ => break,
                };
                go(to);
                return Some(Met::Gone);
            },
        }
        keep(ways);
    }
    loop {
        let cue = Cue {
            switches: Some(vec![ways.hears]),
            ..ask(
                "When you need me",
                &format!(
                    "Click me, or press {KEYS}. To talk to me, press {TALK_KEYS}. I can also come \
                     when you say my name. For that the microphone stays on, but the sound stays \
                     on this computer."
                ),
                &[HEARS, NEXT],
            )
        };
        if choose(show, did, &cue)? == 1 {
            break;
        }
        ways.hears = !ways.hears;
        keep(ways);
    }
    loop {
        let mut all: Vec<&str> = ais.iter().map(|(_, name)| name.as_str()).collect();
        all.extend([NOBODY, ANOTHER, NEXT]);
        let mut on: Vec<bool> = ais.iter().map(|(which, _)| *which == ways.ai).collect();
        on.extend([
            ways.ai == Assistant::None,
            matches!(ways.ai, Assistant::Online | Assistant::Other),
        ]);
        let cue = Cue {
            switches: Some(on),
            ..ask(
                "Who should answer questions?",
                "For what I can't answer, you can choose an AI. Your question, and what it reads \
                 on your screen, go to the company behind it. An AI on this PC keeps them here.",
                &all,
            )
        };
        let n = choose(show, did, &cue)?;
        if let Some((which, _)) = ais.get(n) {
            ways.ai = *which;
        } else if n == ais.len() {
            ways.ai = Assistant::None;
        } else if n == ais.len() + 1 {
            go(Go::Ai);
            let cue = ask(
                "I opened a window for that",
                "There you can choose any other AI. When you are done there, press Next.",
                &[NEXT],
            );
            choose(show, did, &cue)?;
            break;
        } else {
            break;
        }
        keep(ways);
    }
    let how = ask(
        "When a page is confusing",
        "I can show you what to fill in, or you tell me the answers and I fill it in. You can \
         switch any time.",
        &[SHOW_ME, WITH_ME, LATER],
    );
    ways.with_me = match choose(show, did, &how)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    keep(ways);
    Some(Met::Ways(ways))
}

/// Right after that: helps with the page they are on, if there is something to
/// fill in there. Asked to show them how, it should not walk off.
pub fn begin(eyes: &mut dyn Eyes, show: &mut dyn FnMut(Cue), did: &Receiver<Did>, with_me: bool) {
    show(Cue::default());
    let left = eyes.page().map_or(0, |page| {
        let asks = list(&page, "ask");
        asks.iter().filter(|q| q["done"] != true).count()
    });
    // One box alone is most often a search.
    if left > 1 {
        let last = together(eyes, show, did, with_me);
        return show(last);
    }
    show(Cue {
        act: Act::Bye,
        title: "All set!".into(),
        note: format!(
            "On any page, press {KEYS} or click me, and I'll come. My settings are there too."
        ),
        ..Cue::default()
    });
}

/// Says what came of it, and waits to be let go.
fn told(_eyes: &mut dyn Eyes, show: &mut dyn FnMut(Cue), did: &Receiver<Did>, cue: Cue) -> Cue {
    show(cue);
    let _ = did.recv_timeout(Duration::from_secs(25));
    bye("Glad I could help!")
}

/// The window with this title, by the number the daemon gives it.
pub fn window_called(all: &Value, title: &str) -> Option<Value> {
    list(all, "windows")
        .iter()
        .find(|w| w["minimized"] != true && !title.is_empty() && text(w, "title") == title)
        .map(|w| w["w"].clone())
}

/// Brings something into view, as a step for `act`.
pub fn into_view(r: &Value) -> Value {
    json!([["scroll", r, "down", 0]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::mpsc::{channel, Sender};

    fn ask(r: u64, kind: &str, label: &str, must: bool, value: &str) -> Value {
        json!({"r": r, "kind": kind, "label": label, "must": must, "value": value,
            "done": !value.is_empty() || kind == "yesno", "here": false,
            "at": [100, 100 + 40 * r as i32, 200, 24]})
    }

    fn shop(name: &str, area: &str, card: bool) -> Value {
        let mut own = ask(3, "own", "Card number", true, "");
        own["done"] = json!(card);
        json!({"title": "Garden Shop - Delivery", "says": ["Delivery is free over $30."],
            "ask": [ask(1, "text", "Full name", true, name),
                ask(2, "choice", "Delivery area", false, area), own],
            "ends": [{"r": 9, "name": "Place order", "at": [100, 400, 90, 24]}]})
    }

    fn thanks() -> Value {
        json!({"title": "Garden Shop - Order placed", "says": ["Thank you, your order is placed"], "ask": [], "ends": []})
    }

    /// A page that goes from one state to the next each time it is read, and
    /// stays at the last one.
    /// What was put in, and what it will hear.
    struct Story(Vec<Value>, usize, Vec<String>, VecDeque<String>);
    impl Eyes for Story {
        fn page(&mut self) -> Result<Value, String> {
            let page = self.0[self.1.min(self.0.len() - 1)].clone();
            self.1 += 1;
            Ok(page)
        }
        fn bring(&mut self, _: &Value) {}
        fn seen(&self, _: At) -> bool {
            true
        }
        fn choices(&mut self, _: &Value) -> Vec<String> {
            ["North", "East"].map(String::from).to_vec()
        }
        fn put(&mut self, _: &Value, to: &str) -> Result<Value, String> {
            if to == "?" {
                return Err("The page did not keep that answer.".into());
            }
            self.2.push(to.into());
            self.page()
        }
        fn hear(&mut self, names: &[String], _: Arc<AtomicBool>) -> Receiver<Heard> {
            let (tell, heard) = channel();
            tell.send(Ok(Some(names.get(1).map_or("Ann", |n| n).to_string())))
                .unwrap();
            heard
        }
        fn wish(&mut self, _: &[String], _: Arc<AtomicBool>) -> Receiver<Heard> {
            let (tell, heard) = channel();
            tell.send(Ok(self.3.pop_front())).unwrap();
            heard
        }
        fn carry_out(&mut self, words: &str) -> Result<(), String> {
            self.2.push(words.into());
            Ok(())
        }
        fn ai(&self) -> Option<String> {
            None
        }
        fn ask_ai(&mut self, _: &str) -> Receiver<Result<String, String>> {
            unreachable!("there is none")
        }
        fn stop_ai(&mut self) {}
        fn enter(&mut self, _: &Value) {
            self.2.push("enter".into());
        }
        fn press(&mut self, _: &Value) -> Result<(), String> {
            self.2.push("PRESSED".into());
            Ok(())
        }
    }

    #[test]
    fn free_over_thirty_dollars_is_not_a_price() {
        let page = |says: &[&str]| json!({ "says": says });
        assert_eq!(price(&page(&["Delivery is free over $30."])), None);
        assert_eq!(price(&page(&["Save \u{a3}5 today"])), None);
        assert_eq!(price(&page(&["Your total is", "nothing"])), None);
        assert_eq!(
            price(&page(&["Hello", "Order total: S$24.50"])).as_deref(),
            Some("Order total: S$24.50")
        );
        assert_eq!(
            price(&page(&["Total", "$ 24.50"])).as_deref(),
            Some("Total $ 24.50")
        );
    }

    #[test]
    fn before_a_card_it_says_what_it_can_see_of_the_cost() {
        let mut page = shop("Ann", "East", false);
        let cue = step(&page, &page["ask"][2], (2, 3));
        assert!(cue.note.contains("can't see what this costs"), "{cue:?}");
        assert!(cue.note.contains("don't read it"));
        page["says"] = json!(["Total to pay: $12"]);
        let cue = step(&page, &page["ask"][2], (2, 3));
        assert!(cue.note.contains("Total to pay: $12"), "{cue:?}");
        // And the button that sends it is named for what it does.
        let end = ending(&shop("Ann", "East", true));
        assert!(end.note.contains("Place order") && end.note.contains("sends it"));
        assert_eq!(end.at, Some([100, 400, 90, 24]));
    }

    #[test]
    fn it_goes_through_a_form_by_itself() {
        let empty = shop("", "", false);
        let at = |mut page: Value, n: usize| {
            page["ask"][n]["here"] = json!(true);
            page
        };
        let story = vec![
            empty.clone(),                // called
            empty.clone(),                // yes
            at(empty, 0),                 // nothing yet
            at(shop("An", "", false), 0), // still typing
            shop("Ann", "", false),       // typed, and went on
            shop("Ann", "", false),
            shop("Ann", "East", false), // chosen
            at(shop("Ann", "East", false), 2),
            shop("Ann", "East", true), // the card
            shop("Ann", "East", true),
            shop("Ann", "East", true),
            thanks(), // pressed
            thanks(),
        ];
        let (tell, did) = channel();
        tell.send(Did::Picked(0)).unwrap();
        let mut shown = Vec::new();
        let last = tell.clone();
        help(
            &mut Story(story, 0, Vec::new(), VecDeque::new()),
            &mut |cue| {
                if cue.note.contains("your order is placed") {
                    last.send(Did::Picked(0)).unwrap();
                }
                shown.push(cue);
            },
            &did,
            false,
            false,
        );
        let titles: Vec<&str> = shown.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "",
                "Hi, I'm Mochi!",
                "Full name",
                "Delivery area",
                "Card number",
                "All filled in!",
                "That did something!",
                "Glad I could help!"
            ]
        );
        assert!(shown[1].note.contains("3 things"));
        assert_eq!(shown[3].steps, Some((1, 3)));
        assert_eq!(shown.last().unwrap().act, Act::Bye);
    }

    #[test]
    fn it_follows_the_person_to_the_box_they_choose() {
        let mut jumped = shop("", "", false);
        jumped["ask"][2]["here"] = json!(true);
        let story = vec![shop("", "", false), shop("", "", false), jumped];
        let (tell, did) = channel();
        tell.send(Did::Picked(0)).unwrap();
        let mut shown = Vec::new();
        help(
            &mut Story(story, 0, Vec::new(), VecDeque::new()),
            &mut |cue| {
                if cue.title == "Card number" {
                    tell.send(Did::Picked(1)).unwrap();
                }
                shown.push(cue.title);
            },
            &did,
            false,
            false,
        );
        assert_eq!(
            shown,
            [
                "",
                "Hi, I'm Mochi!",
                "Full name",
                "Card number",
                "Okay, I'll stop."
            ]
        );
    }

    #[test]
    fn what_was_skipped_but_is_needed_is_said_at_the_end() {
        let (tell, did) = channel();
        tell.send(Did::Picked(0)).unwrap();
        // Skip: after Do it for me, except where that is not offered.
        for n in [1, 1, 0] {
            tell.send(Did::Picked(n)).unwrap();
        }
        let mut shown = Vec::new();
        help(
            &mut Story(vec![shop("", "", false)], 0, Vec::new(), VecDeque::new()),
            &mut |cue| {
                if cue.title == "Nearly there!" {
                    tell.send(Did::Picked(1)).unwrap();
                }
                shown.push(cue);
            },
            &did,
            false,
            false,
        );
        let needs = shown.iter().find(|c| c.title == "Nearly there!").unwrap();
        assert!(needs.note.contains("Full name"), "{needs:?}");
    }

    #[test]
    fn a_page_is_called_by_its_own_name() {
        assert_eq!(
            name("Garden Shop - Delivery - Google Chrome"),
            "Garden Shop - Delivery"
        );
        assert!(name(&"long words ".repeat(20)).ends_with('\u{2026}'));
        assert_eq!(
            Cue {
                title: "Full name".into(),
                note: "Choose one.".into(),
                ..Cue::default()
            }
            .aloud(),
            "Full name. Choose one."
        );
    }

    /// Runs it with someone who answers each thing it says.
    fn with_someone(
        story: &mut Story,
        with_me: bool,
        mut answers: impl FnMut(&Cue) -> Option<Did>,
    ) -> Vec<Cue> {
        let (tell, did) = channel();
        let mut shown = Vec::new();
        help(
            story,
            &mut |cue| {
                if let Some(answer) = answers(&cue) {
                    tell.send(answer).unwrap();
                }
                shown.push(cue);
            },
            &did,
            with_me,
            false,
        );
        shown
    }

    fn pick(cue: &Cue, label: &str) -> Option<Did> {
        let at = cue.picks.iter().position(|p| p == label);
        Some(Did::Picked(
            at.unwrap_or_else(|| panic!("no {label} in {cue:?}")),
        ))
    }

    #[test]
    fn it_fills_in_what_it_is_told_and_presses_only_on_a_yes() {
        let mut story = Story(
            vec![
                shop("", "", false),
                shop("", "", false),
                shop("Ann", "", false),
                shop("Ann", "East", false),
                shop("Ann", "East", true),
            ],
            0,
            Vec::new(),
            VecDeque::new(),
        );
        let (mut tries, mut asked) = (0, 0);
        let shown = with_someone(&mut story, true, |cue| match cue.title.as_str() {
            "Hi, I'm Mochi!" => pick(cue, YES),
            "Full name" => {
                tries += 1;
                assert!(cue.field.is_some() && cue.asks);
                Some(Did::Said(["", "?", " Ann "][tries - 1].into()))
            }
            "Delivery area" => pick(cue, "East"),
            "All filled in!" if asked == 0 => pick(cue, PRESS),
            "All filled in!" => pick(cue, DONE),
            "Shall I press \u{201C}Place order\u{201D}?" => {
                asked += 1;
                assert!(cue.note.contains("Full name: Ann\nDelivery area: East"));
                assert!(cue.note.contains("Card number: filled in"));
                assert!(cue.note.contains("can't see what this costs"));
                pick(cue, NOT_YET)
            }
            _ => None,
        });
        assert_eq!(asked, 1);
        // Told nothing, it asks again; refused by the page, it says so.
        assert!(shown
            .iter()
            .any(|c| c.note.starts_with("Write your answer")));
        assert!(shown.iter().any(|c| c.note.contains("did not keep")));
        // The card is theirs: it only puts the keyboard there.
        assert_eq!(story.2, ["Ann", "East", "enter"]);
    }

    #[test]
    fn what_it_hears_is_looked_over_before_it_goes_in() {
        let mut story = Story(
            vec![
                shop("", "", false),
                shop("", "", false),
                shop("Ann", "", false),
                shop("Ann", "East", false),
            ],
            0,
            Vec::new(),
            VecDeque::new(),
        );
        let shown = with_someone(&mut story, true, |cue| match cue.title.as_str() {
            "Hi, I'm Mochi!" => pick(cue, YES),
            _ if cue.listens => None,
            "Full name" if cue.note.contains("what I heard") => {
                assert_eq!(cue.field.as_deref(), Some("Ann"));
                Some(Did::Said("Ann".into()))
            }
            "Full name" => Some(Did::Speak("A".into())),
            "Delivery area" if cue.note.contains("I heard") => {
                assert!(cue.note.contains("East"), "{cue:?}");
                pick(cue, PUT)
            }
            "Delivery area" => pick(cue, SAY),
            "Card number" => pick(cue, STOP),
            _ => None,
        });
        assert_eq!(story.2, ["Ann", "East", "enter"]);
        let listened: Vec<&Cue> = shown.iter().filter(|c| c.listens).collect();
        assert_eq!(listened.len(), 2);
        assert!(listened[1].note.contains("North, East"));
    }

    #[test]
    fn someone_can_tell_it_what_they_want() {
        type Someone = Box<dyn FnMut(&Cue) -> Option<Did>>;
        let hears = |said: &[&str], mut answers: Someone| {
            let said = said.iter().map(|s| (*s).to_string()).collect();
            let mut story = Story(vec![shop("", "", false)], 0, Vec::new(), said);
            let (tell, did) = channel();
            let mut shown = Vec::new();
            let left = help(
                &mut story,
                &mut |cue| {
                    if let Some(answer) = answers(&cue) {
                        tell.send(answer).unwrap();
                    }
                    shown.push(cue);
                },
                &did,
                false,
                true,
            );
            (left, story.2, shown)
        };
        // Opening something is checked first. After a no, nothing is done.
        let (_, done, _) = hears(
            &["open notepad"],
            Box::new(|cue| match cue.title.as_str() {
                "Just to be sure" => pick(cue, NO),
                _ => None,
            }),
        );
        assert!(done.is_empty());
        let (_, done, shown) = hears(
            &["open notepad", "scroll down"],
            Box::new({
                let mut times = 0;
                move |cue| match cue.title.as_str() {
                    "Just to be sure" => Some(Did::Picked(0)),
                    "Done!" => {
                        times += 1;
                        pick(cue, if times == 1 { TALK } else { DONE })
                    }
                    _ => None,
                }
            }),
        );
        assert_eq!(done, ["open notepad", "scroll down"]);
        assert!(shown.iter().filter(|c| c.listens).count() == 2);
        // Help begins with the first box, done the way that was asked for.
        let (_, _, shown) = hears(
            &["fill this in with me"],
            Box::new(|cue| cue.field.is_some().then_some(Did::Left)),
        );
        assert!(shown
            .iter()
            .any(|c| c.title == "Full name" && c.field.is_some()));
        let (left, ..) = hears(&["change settings"], Box::new(|_| None));
        assert_eq!(left, Left::Settings);
        // Not understood: it can be typed.
        let (_, _, shown) = hears(
            &[],
            Box::new(|cue| match cue.title.as_str() {
                "Shall we try again?" => pick(cue, "Type it"),
                _ if cue.field.is_some() => Some(Did::Said("read this to me".into())),
                _ if cue.reads.is_some() => pick(cue, STOP),
                _ => None,
            }),
        );
        let read = shown.iter().find_map(|c| c.reads.clone());
        assert_eq!(read.as_deref(), Some("Delivery is free over $30."));
    }

    #[test]
    fn boxes_without_a_name_are_told_apart() {
        let page = json!({"ask": [
            {"r": 1, "kind": "text", "label": "", "done": false, "at": [1, 1, 9, 9]},
            {"r": 2, "kind": "text", "label": "", "done": false, "at": [1, 20, 9, 9]},
        ]});
        let said = |i: usize| step(&page, &page["ask"][i], (i, 2)).note;
        assert!(said(0).contains("number 1 of 2"), "{}", said(0));
        assert!(said(1).contains("number 2 of 2"), "{}", said(1));
    }

    #[test]
    fn it_says_what_is_so_about_pages_that_load_and_boxes_left_empty() {
        let mut blank =
            json!({"title": "Shop", "says": [], "ask": [], "ends": [], "loading": true});
        let (tell, did) = channel();
        let run = |pages: Vec<Value>, tell: &Sender<Did>| {
            let mut said = Vec::new();
            help(
                &mut Story(pages, 0, Vec::new(), VecDeque::new()),
                &mut |cue| {
                    let next = match cue.title.as_str() {
                        "I can't see this page yet" if cue.act == Act::Hello => pick(&cue, NO),
                        "Hi, I'm Mochi!" => pick(&cue, YES),
                        "That was the last one!" => pick(&cue, DONE),
                        _ if cue.picks.iter().any(|p| p == SKIP) => pick(&cue, SKIP),
                        _ => None,
                    };
                    if let Some(next) = next {
                        tell.send(next).unwrap();
                    }
                    said.push(format!("{} {}", cue.title, cue.note));
                },
                &did,
                false,
                false,
            );
            said
        };
        // It waits, then helps.
        let mut area = shop("Ann", "", false);
        area["ask"].as_array_mut().unwrap().truncate(2);
        let said = run(vec![blank.clone(), blank.clone(), area], &tell);
        assert!(said[1].contains("still loading"), "{said:?}");
        assert!(said[2].starts_with("Hi, I'm Mochi!"), "{said:?}");
        // Skipped is not filled in.
        assert!(
            said.iter()
                .any(|s| s.contains("Still empty: Delivery area.")),
            "{said:?}"
        );
        assert!(!said.iter().any(|s| s.contains("All filled in")));
        // It never says there is nothing on a page it cannot see.
        let said = run(vec![blank.take()], &tell);
        assert!(said.iter().any(|s| s.contains("takes long")), "{said:?}");
        assert!(!said.iter().any(|s| s.contains("nothing left")), "{said:?}");
    }

    #[test]
    fn it_never_takes_cancel_for_the_button_that_sends() {
        let page = |names: &[&str]| {
            let ends: Vec<Value> = names
                .iter()
                .enumerate()
                .map(|(r, name)| json!({"r": r, "name": name}))
                .collect();
            json!({ "ends": ends })
        };
        let found = |names: &[&str]| sends(&page(names)).map(|e| text(e, "name").to_string());
        assert_eq!(
            found(&["Cancel", "Place order"]).as_deref(),
            Some("Place order")
        );
        assert_eq!(
            found(&["Save & continue"]).as_deref(),
            Some("Save & continue")
        );
        for names in [
            &["Cancel order"][..],
            &["Back", "Reset"],
            &["Show password"],
            &["Exit without saving", "Bookmarks"],
        ] {
            assert_eq!(found(names), None, "{names:?}");
        }
    }

    #[test]
    fn a_yes_is_only_for_the_answers_that_were_read_out() {
        let (ann, bob) = (shop("Ann", "East", true), shop("Bob", "East", true));
        // Read as Ann; by the time of the yes it says Bob.
        let mut story = Story(
            vec![ann.clone(), ann.clone(), ann.clone(), ann, bob, thanks()],
            0,
            Vec::new(),
            VecDeque::new(),
        );
        let (tell, did) = channel();
        for _ in 0..2 {
            tell.send(Did::Picked(0)).unwrap();
        }
        let page = story.0[0].clone();
        let mut read = Vec::new();
        story.1 = 3;
        story.0[5] = story.0[4].clone();
        let pressed = press(&mut story, &mut |cue| read.push(cue.note), &did, &page);
        assert_eq!(pressed, Ok(true));
        assert!(
            read[0].contains("Ann") && read[1].contains("Bob"),
            "{read:?}"
        );
        assert_eq!(story.2, ["PRESSED"]);
    }

    #[test]
    fn the_first_time_it_asks_what_would_help() {
        let claude = [(Assistant::Claude, "Claude Code".to_string())];
        let (tell, did) = channel();
        // Bigger words, next, by name, next, with me.
        for n in [1, 3, 0, 1, 0, 3, 1] {
            tell.send(Did::Picked(n)).unwrap();
        }
        let (mut shown, mut kept) = (Vec::new(), Vec::new());
        let ways = meet(
            &mut |cue| shown.push(cue),
            &did,
            Ways::default(),
            &mut |w| kept.push(w),
            &mut |_| {},
            &claude,
            false,
        );
        let wanted = Ways {
            bigger: true,
            with_me: true,
            hears: true,
            ai: Assistant::Claude,
            ..Ways::default()
        };
        assert_eq!(ways, Met::Ways(wanted));
        assert!(kept[0].bigger, "at once");
        assert_eq!(shown[1].switches, Some(vec![false, true, false]));
        tell.send(Did::Left).unwrap();
        assert_eq!(
            meet(
                &mut |_| {},
                &did,
                wanted,
                &mut |_| {},
                &mut |_| {},
                &[],
                true
            ),
            Met::Later
        );
        // Another AI is set up in a window. Next, next, that, next, not now.
        for n in [3, 1, 1, 0, 2] {
            tell.send(Did::Picked(n)).unwrap();
        }
        let mut went = Vec::new();
        let met = meet(
            &mut |_| {},
            &did,
            wanted,
            &mut |_| {},
            &mut |to| went.push(to),
            &[],
            true,
        );
        assert_eq!((met, went), (Met::Later, vec![Go::Ai]));
        // Everything else can be reached with a plain click.
        for n in [4, 1] {
            tell.send(Did::Picked(n)).unwrap();
        }
        let mut went = Vec::new();
        let met = meet(
            &mut |_| {},
            &did,
            wanted,
            &mut |_| {},
            &mut |to| went.push(to),
            &[],
            true,
        );
        assert_eq!((met, went), (Met::Gone, vec![Go::Chat]));
        // Next, next, next, not now.
        for n in [3, 1, 2, 2] {
            tell.send(Did::Picked(n)).unwrap();
        }
        assert_eq!(
            meet(
                &mut |_| {},
                &did,
                wanted,
                &mut |_| {},
                &mut |_| {},
                &[],
                true
            ),
            Met::Later
        );
        // It goes straight on with the page they are on, if that is a form.
        for (page, title) in [
            (shop("", "", false), "Full name"),
            (shop("Ann", "East", false), "All set!"),
            (thanks(), "All set!"),
        ] {
            tell.send(Did::Left).unwrap();
            let mut said = Vec::new();
            let mut story = Story(vec![page], 0, Vec::new(), VecDeque::new());
            begin(&mut story, &mut |cue| said.push(cue.title), &did, false);
            assert_eq!(said[1], title);
            while did.try_recv().is_ok() {}
        }
    }
}
