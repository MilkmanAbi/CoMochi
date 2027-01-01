//! Helping with whatever is open: the mochi reads a window with `page` and
//! answers its questions one at a time with `act`.
//!
//! An answer counts only when the window shows it afterwards. Some controls
//! say yes to a new value and keep the old one.

use comochi_core::access::Assistant;
use comochi_core::render::clean;
use comochi_proto::method;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SW_SHOWNORMAL};

type Call<'a> = &'a dyn Fn(&str, Value) -> Result<String, String>;

const BROWSERS: [&str; 7] = [
    "msedge", "chrome", "brave", "vivaldi", "firefox", "opera", "arc",
];
/// A browser describes its page only once it has been asked.
const WAKES: Duration = Duration::from_secs(4);
/// The person may be asked whether to press it.
const ANSWERS: Duration = Duration::from_secs(90);
/// A page begins to change soon after a press.
const CHANGES: Duration = Duration::from_millis(1200);
const PAUSE: Duration = Duration::from_millis(400);
/// As the list of windows cuts them.
const LONGEST_TITLE: usize = 160;
/// A guide takes no more.
const MOST_STEPS: usize = 30;

fn read(call: Call<'_>, window: &Value) -> Result<Value, String> {
    let text = call(method::PAGE, json!({ "w": window }))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn look(call: Call<'_>, window: &Value) -> Result<Value, String> {
    let begun = Instant::now();
    loop {
        let mut page = read(call, window)?;
        let browser = page["app"].as_str().is_some_and(|a| BROWSERS.contains(&a));
        let count = |part: &str| page[part].as_array().map_or(0, Vec::len);
        // Hardly anything there: still loading.
        let here = page["web"] == true && count("says") + count("ask") + count("press") > 3;
        if !browser || here || begun.elapsed() > WAKES {
            // Only the browser's own buttons, or an empty page: not there yet.
            let empty = count("says") + count("ask") + count("press") == 0;
            page["loading"] = json!(browser && (page["web"] != true || empty));
            return Ok(page);
        }
        std::thread::sleep(PAUSE);
    }
}

fn question<'a>(page: &'a Value, r: &Value) -> Option<&'a Value> {
    page["ask"].as_array()?.iter().find(|q| {
        q["r"] == *r
            || q["options"]
                .as_array()
                .is_some_and(|o| q["kind"] == "pick" && o.iter().any(|o| o["r"] == *r))
    })
}

fn act(call: Call<'_>, window: &Value, steps: Value) -> Result<(), String> {
    let begun = Instant::now();
    loop {
        match call(
            method::ACT,
            json!({"w": window, "steps": steps, "obs": "none"}),
        ) {
            Ok(_) => return Ok(()),
            Err(why) if why.contains("waiting: ") && begun.elapsed() < ANSWERS => {
                std::thread::sleep(PAUSE);
            }
            Err(why) if why.contains("denied: the person said no") => {
                return Err("You said no, so I did not press it.".into());
            }
            Err(why) if why.contains("waiting: ") => {
                return Err("Nobody answered the question, so I did not press it.".into());
            }
            Err(why) => {
                eprintln!("comochi: page: {why}");
                return Err("I could not do that on this page.".into());
            }
        }
    }
}

/// The window with this list open: only then does it tell what is in it. It
/// closes by itself when another window is used, the mochi's included.
fn opened(call: Call<'_>, window: &Value, r: &Value) -> Result<Value, String> {
    act(call, window, json!([["invoke", r, "expand"]]))?;
    let begun = Instant::now();
    loop {
        std::thread::sleep(PAUSE);
        let page = read(call, window)?;
        let full = question(&page, r)
            .and_then(|q| q["options"].as_array())
            .is_some_and(|o| !o.is_empty());
        if full || begun.elapsed() > WAKES {
            return Ok(page);
        }
    }
}

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn same(shown: &str, meant: &str) -> bool {
    plain(shown) == plain(meant)
}

/// Puts one answer in, and makes sure the window kept it.
fn answer(call: Call<'_>, request: &Value) -> Result<Value, String> {
    let (window, r) = (&request["w"], &request["r"]);
    let to = request["to"].as_str().unwrap_or_default();
    let page = read(call, window)?;
    let now = question(&page, r).ok_or("That question is not on the page any more.")?;
    let kind = now["kind"].as_str().unwrap_or_default().to_string();
    if kind == "own" || kind == "nameless" {
        return Err("Please fill that one in yourself.".into());
    }
    let kept = |page: &Value| {
        question(page, r).is_some_and(|q| same(q["value"].as_str().unwrap_or_default(), to))
    };
    if kept(&page) {
        return Ok(page);
    }
    let closed = kind == "choice" && now["options"].as_array().is_none_or(Vec::is_empty);
    let page = if closed {
        opened(call, window, r)?
    } else {
        page
    };
    let now = question(&page, r).ok_or("That question is not on the page any more.")?;
    // A list with nothing in it is one to type into.
    let typed =
        kind == "text" || (kind == "choice" && now["options"].as_array().is_none_or(Vec::is_empty));
    let tries: Vec<Value> = match kind.as_str() {
        _ if typed => vec![
            json!([["set", r, to]]),
            json!([["click", r], ["key", "ctrl+a"], ["type", null, to]]),
        ],
        "yesno" => vec![json!([["click", r]])],
        _ => {
            let option = now["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| same(o["name"].as_str().unwrap_or_default(), to))
                .ok_or("That choice is not there any more.")?;
            vec![json!([["click", option["r"]]])]
        }
    };
    for steps in tries {
        let done = act(call, window, steps);
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(250));
            let page = read(call, window)?;
            if kept(&page) {
                return Ok(page);
            }
        }
        if let Err(why) = done {
            eprintln!("comochi: page: {why}");
        }
    }
    Err(
        "The page did not keep that answer. Try writing it another way, or ask me to show you \
         where it is."
            .into(),
    )
}

/// What is still to be filled in, as steps of a guide: the person stays on the
/// page and does it there, with a panel beside each box.
fn walk(page: &Value) -> Vec<Value> {
    let list = |part: &str| page[part].as_array().cloned().unwrap_or_default();
    let mut steps: Vec<Value> = list("ask")
        .iter()
        // A tick box is never empty, so it is always shown.
        .filter(|q| q["done"] != true || q["kind"] == "yesno")
        .map(|q| {
            let name = match q["label"].as_str().unwrap_or_default() {
                "" => "this one; the page gives it no name",
                name => name,
            };
            let say = match q["kind"].as_str().unwrap_or_default() {
                "text" => format!("Type here: {name}"),
                "own" => format!("Type this yourself: {name}. I don't look at it"),
                "yesno" => format!("Tick this if you want it: {name}"),
                _ => format!("Choose one: {name}"),
            };
            let must = if q["must"] == true {
                " The page needs this one."
            } else {
                ""
            };
            // Not "typed": that could not be skipped.
            json!([q["r"], format!("{say}.{must}"), "next"])
        })
        .take(MOST_STEPS - 1)
        .collect();
    if let (false, Some(end)) = (steps.is_empty(), list("ends").first()) {
        let name = end["name"].as_str().unwrap_or_default();
        steps.push(json!([
            end["r"],
            format!("Check your answers. If they are right, press {name}."),
            "click"
        ]));
    }
    steps
}

/// Starts that guide. Its reply begins with the guide's number.
pub fn guide(call: Call<'_>, window: &Value, speak: bool) -> Result<String, String> {
    let steps = walk(&look(call, window)?);
    if steps.is_empty() {
        return Err("There is nothing left to fill in here.".into());
    }
    call(
        method::GUIDE,
        json!({
            "w": window, "alone": true, "title": "On this page", "speak": speak,
            "end": "That was the last one.", "steps": steps,
        }),
    )
}

/// CoMochi may ask by itself before a press. The person has just said yes to the
/// mochi, so the keyboard goes along to that question.
fn to_front_soon() {
    std::thread::spawn(|| {
        let begun = Instant::now();
        while begun.elapsed() < WAKES && !comochi_win::ask::to_front() {
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}

/// Asks the daemon.
type Ask = Box<dyn Fn(&str, Value) -> Result<String, String> + Send>;

/// The window the mochi on the desktop is helping with.
pub struct Window {
    call: Ask,
    home: PathBuf,
    title: String,
    number: Option<Value>,
    handle: isize,
    web: bool,
}

impl Window {
    pub fn new(call: Ask, home: PathBuf, title: &str, handle: isize) -> Window {
        Window {
            call,
            home,
            // Browsers put characters in their titles that cannot be seen.
            title: clean(title, LONGEST_TITLE),
            number: None,
            handle,
            web: false,
        }
    }
}

impl crate::buddy::Eyes for Window {
    fn page(&mut self) -> Result<Value, String> {
        if let Some(number) = &self.number {
            return read(&*self.call, number);
        }
        let all: Value = serde_json::from_str(&(self.call)(method::PAGE, json!({}))?)
            .map_err(|e| e.to_string())?;
        let number =
            crate::buddy::window_called(&all, &self.title).ok_or("no window to help with")?;
        let page = look(&*self.call, &number)?;
        // Until it is there, each look waits for it.
        if page["loading"] != true {
            self.number = Some(number);
        }
        self.web = page["web"] == true;
        Ok(page)
    }

    fn bring(&mut self, r: &Value) {
        if let Some(number) = &self.number {
            if let Err(why) = act(&*self.call, number, crate::buddy::into_view(r)) {
                eprintln!("comochi: page: {why}");
            }
            std::thread::sleep(PAUSE);
        }
    }

    fn choices(&mut self, q: &Value) -> Vec<String> {
        let names = |q: &Value| -> Vec<String> {
            q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o["name"].as_str())
                // "Choose one" is not an answer.
                .filter(|n| q["kind"] == "pick" || *n != q["value"] || q["done"] == true)
                .map(str::to_string)
                .collect()
        };
        let (known, Some(number)) = (names(q), &self.number) else {
            return Vec::new();
        };
        if !known.is_empty() || q["kind"] != "choice" {
            return known;
        }
        let page = opened(&*self.call, number, &q["r"]);
        let _ = act(&*self.call, number, json!([["invoke", q["r"], "collapse"]]));
        page.ok()
            .and_then(|p| question(&p, &q["r"]).map(names))
            .unwrap_or_default()
    }

    fn put(&mut self, q: &Value, to: &str) -> Result<Value, String> {
        let number = self.number.as_ref().ok_or("That page has closed.")?;
        answer(&*self.call, &json!({"w": number, "r": q["r"], "to": to}))
    }

    fn hear(
        &mut self,
        names: &[String],
        stop: Arc<AtomicBool>,
    ) -> Receiver<Result<Option<String>, String>> {
        let (tell, heard) = channel();
        let names = names.to_vec();
        std::thread::spawn(move || {
            let _ = tell.send(comochi_win::access::answer::hear(&names, &stop));
        });
        heard
    }

    fn wish(
        &mut self,
        known: &[String],
        stop: Arc<AtomicBool>,
    ) -> Receiver<Result<Option<String>, String>> {
        let (tell, heard) = channel();
        let known = known.to_vec();
        std::thread::spawn(move || {
            let _ = tell.send(comochi_win::access::answer::wish(&known, &stop));
        });
        heard
    }

    fn carry_out(&mut self, words: &str) -> Result<(), String> {
        let mut params = json!({ "text": words });
        if let Some(number) = &self.number {
            params["w"] = number.clone();
        }
        to_front_soon();
        let begun = Instant::now();
        let done = loop {
            match (self.call)(method::DO, params.clone()) {
                // The person is being asked.
                Err(why) if why.contains("waiting: ") && begun.elapsed() < ANSWERS => {
                    std::thread::sleep(PAUSE);
                }
                done => break done,
            }
        };
        done.map(drop).map_err(|why| {
            eprintln!("comochi: {words}: {why}");
            if why.contains("the person said no") {
                "You said no, so I left it.".into()
            } else {
                "I can't find that, or it can't be done from here. Try its full name.".into()
            }
        })
    }

    fn ai(&self) -> Option<String> {
        let which = comochi_win::ai::chosen(&self.home);
        (which != Assistant::None).then(|| comochi_win::ai::name(&self.home, which))
    }

    fn ask_ai(&mut self, question: &str) -> Receiver<Result<String, String>> {
        let (tell, coming) = channel();
        let (home, question) = (self.home.clone(), question.to_string());
        std::thread::spawn(move || {
            let _ = tell.send(super::requests::chat(&home, &question));
        });
        coming
    }

    fn stop_ai(&mut self) {
        super::requests::stop_chat(&self.home);
    }

    fn enter(&mut self, r: &Value) {
        if let Some(number) = &self.number {
            let _ = act(&*self.call, number, json!([["invoke", r, "focus"]]));
        }
    }

    fn press(&mut self, r: &Value) -> Result<(), String> {
        let number = self.number.as_ref().ok_or("That page has closed.")?;
        to_front_soon();
        act(&*self.call, number, json!([["click", r]]))
    }

    fn seen(&self, at: crate::buddy::At) -> bool {
        let mut r = RECT::default();
        // SAFETY: asks about a window that may even have gone.
        if unsafe { GetWindowRect(HWND(self.handle as *mut _), &mut r) }.is_err() {
            return true;
        }
        // A browser's own bars lie over the top of its page.
        let top = r.top + if self.web { 90 } else { 0 };
        at[1] >= top
            && at[1] + at[3].min(200) <= r.bottom
            && at[0] + at[2] > r.left
            && at[0] < r.right
            && at[2] > 1
            && at[3] > 1
    }
}

/// What to open for these words: an address as it is, or a search.
fn address(text: &str) -> String {
    let text = text.trim();
    let bare = !text.contains(char::is_whitespace) && text.contains('.') && !text.contains(':');
    if text.starts_with("https://") || text.starts_with("http://") {
        return text.to_string();
    }
    if bare && !text.starts_with('.') && !text.ends_with('.') {
        return format!("https://{text}");
    }
    let mut query = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            query.push(byte as char);
        } else {
            query.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("https://www.google.com/search?q={query}")
}

pub fn perform(call: Call<'_>, request: &Value) -> Result<String, String> {
    let window = &request["w"];
    let page = match request["do"].as_str().unwrap_or_default() {
        "page-windows" => return call(method::PAGE, json!({})),
        "page-look" => look(call, window)?,
        "page-open" => {
            let page = opened(call, window, &request["r"])?;
            let _ = act(call, window, json!([["invoke", request["r"], "collapse"]]));
            page
        }
        "page-answer" => answer(call, request)?,
        "page-press" => {
            act(call, window, json!([["click", request["r"]]]))?;
            std::thread::sleep(CHANGES);
            look(call, window)?
        }
        "page-back" => {
            act(call, window, json!([["key", "alt+left"]]))?;
            std::thread::sleep(CHANGES);
            look(call, window)?
        }
        "page-search" => {
            let steps = json!([
                ["set", request["r"], request["to"]],
                ["click", request["r"]],
                ["key", "enter"]
            ]);
            act(call, window, steps)?;
            std::thread::sleep(CHANGES);
            look(call, window)?
        }
        "page-walk" => return guide(call, window, request["speak"] == true),
        "page-show" => {
            return call(
                method::GUIDE,
                json!({
                    "w": window, "alone": true, "title": "Your turn", "speak": request["speak"] == true,
                    "end": "Thank you.",
                    "steps": [[request["r"], request["say"], "next"]],
                }),
            );
        }
        "page-web" => {
            let to = address(request["to"].as_str().unwrap_or_default());
            // SAFETY: the strings live through the call.
            unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    &HSTRING::from(to),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
            return Ok(String::new());
        }
        other => return Err(format!("unknown: {other}")),
    };
    Ok(page.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A window with one field. `keeps` is from which try on it keeps a value.
    fn window(kind: &str, keeps: usize) -> impl Fn(&str, Value) -> Result<String, String> + '_ {
        let (tries, value) = (RefCell::new(0), RefCell::new(String::new()));
        move |name, params| {
            if name == method::ACT {
                *tries.borrow_mut() += 1;
                if *tries.borrow() >= keeps {
                    let last = params["steps"].as_array().unwrap().last().unwrap().clone();
                    *value.borrow_mut() = last[2].as_str().unwrap_or("East").into();
                }
                return Ok("ok".into());
            }
            Ok(
                json!({"ask": [{"r": 3, "kind": kind, "value": *value.borrow(),
                "options": [{"r": 4, "name": "East"}]}]})
                .to_string(),
            )
        }
    }

    #[test]
    fn an_answer_counts_only_when_the_page_shows_it() {
        let ask = |kind, keeps, to| {
            let request = json!({"do": "page-answer", "w": 1, "r": 3, "to": to});
            perform(&window(kind, keeps), &request)
        };
        assert!(ask("text", 1, "Ann Tan").is_ok());
        // Typed, where setting it was ignored.
        assert!(ask("text", 2, "Ann Tan").is_ok());
        assert!(ask("text", 9, "Ann Tan").unwrap_err().contains("not keep"));
        assert!(ask("choice", 1, "East").is_ok());
        assert!(ask("choice", 1, "South").is_err());
        assert!(ask("own", 1, "1234").unwrap_err().contains("yourself"));
    }

    #[test]
    fn a_page_is_walked_through_box_by_box() {
        let page = json!({
            "ask": [
                {"r": 1, "kind": "text", "label": "Email", "must": true, "done": false},
                {"r": 2, "kind": "text", "label": "Name", "done": true},
                {"r": 3, "kind": "yesno", "label": "Gift", "done": true},
                {"r": 4, "kind": "own", "label": "Card number", "done": false},
                {"r": 5, "kind": "nameless", "label": "", "done": false},
            ],
            "ends": [{"r": 9, "name": "Place order"}, {"r": 10, "name": "Cancel"}],
        });
        let steps = walk(&page);
        let refs: Vec<_> = steps.iter().map(|s| s[0].as_u64().unwrap()).collect();
        assert_eq!(refs, [1, 3, 4, 5, 9], "what is filled in is left alone");
        assert_eq!(steps[0][1], "Type here: Email. The page needs this one.");
        for step in &steps {
            comochi_core::guide::GuideStep::parse(step).unwrap_or_else(|e| panic!("{step}: {e}"));
        }
        assert!(walk(&json!({"ask": [], "ends": [{"r": 9, "name": "Search"}]})).is_empty());
    }

    #[test]
    fn the_window_is_found_by_a_title_with_unseen_characters() {
        use crate::buddy::Eyes;
        let window = |title: &str| {
            let call = |_: &str, params: Value| {
                Ok(if params["w"].is_null() {
                    json!({"windows": [{"w": 2, "title": "Shop"}, {"w": 7, "title": "Shop - Microsoft Edge"}]})
                } else {
                    json!({"title": params["w"], "ask": [{"r": 1, "kind": "text", "label": "Name", "done": false}]})
                }
                .to_string())
            };
            Window::new(Box::new(call), PathBuf::new(), title, 0)
        };
        let page = window("Shop - Microsoft\u{200b} Edge").page().unwrap();
        assert_eq!(page["title"], 7);
        assert!(window("Something else").page().is_err());
    }

    #[test]
    fn words_are_looked_up_and_addresses_opened() {
        assert_eq!(address("bbc.co.uk"), "https://bbc.co.uk");
        assert_eq!(
            address("cat food & toys"),
            "https://www.google.com/search?q=cat%20food%20%26%20toys"
        );
        // Nothing but the web is opened.
        assert!(address("file:///C:/x.exe").starts_with("https://www.google.com/"));
        assert!(address("calc.exe").starts_with("https://calc.exe"));
    }
}
