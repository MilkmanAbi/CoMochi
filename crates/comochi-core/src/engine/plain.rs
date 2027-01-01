//! `do` and `screen`: the same abilities in plain words, for small models and
//! for people. Windows are found by name, the last one is remembered, replies
//! are a short numbered list, and every mistake says what to do instead.
//!
//! Everything still goes through `act`, `apps` and their rules. On top of
//! those, a press that cannot be taken back is confirmed by the person: a small
//! model misreads a screen more often than a large one.

use super::act::{key_presses, times};
use super::apps::short_app;
use super::{Call, Engine, Reply};
use crate::config::Approval;
use crate::memory::Query;
use crate::model::{Actions, Flags, Role};
use crate::phrase::{self, Intent, Miss, Use};
use crate::platform::{WindowId, WindowInfo};
use crate::policy::Tier;
use crate::render::{clean, Line};
use crate::steps::whole;
use serde_json::{json, Value};

/// Controls and texts in one reply.
const MOST_CONTROLS: usize = 40;
const MOST_TEXTS: usize = 15;
/// Letters kept of a label. The end of a choice on a form can turn its meaning round.
const LONGEST_LABEL: usize = 160;
/// Letters kept of a paragraph.
const LONGEST_TEXT: usize = 400;
/// Parts of one sentence.
const MOST_PARTS: usize = 10;

/// A failure, and the call that would get further.
fn next(problem: impl std::fmt::Display, call: &str) -> String {
    format!("{problem}\nNext: {call}")
}

/// A control in words: `[3] button "Save" (disabled)`.
fn control(line: &Line) -> String {
    let node = &line.node;
    let mut text = format!("[{}] {}", line.r, node.role.label());
    if !node.name.is_empty() {
        text.push_str(&format!(" \"{}\"", clean(&node.name, LONGEST_LABEL)));
    }
    if node.flags.has(Flags::PASSWORD) {
        text.push_str(" (password)");
    } else if let Some(value) = node.value.as_deref().filter(|v| !v.is_empty()) {
        text.push_str(&format!(" = \"{}\"", clean(value, LONGEST_LABEL)));
    }
    for (flag, word) in [
        (Flags::FOCUSED, "focused"),
        (Flags::DISABLED, "disabled"),
        (Flags::CHECKED, "on"),
        (Flags::UNCHECKED, "off"),
        (Flags::SELECTED, "selected"),
        (Flags::EXPANDED, "open"),
        (Flags::COLLAPSED, "closed"),
    ] {
        if node.flags.has(flag) {
            text.push_str(&format!(" ({word})"));
        }
    }
    text
}

fn usable_control(line: &Line) -> bool {
    Actions(line.node.actions.0 & !Actions::SCROLL.0).any()
        && !line.node.rect.is_empty()
        && !line.node.flags.has(Flags::OFFSCREEN)
}

impl Engine {
    /// The windows this session may know about.
    pub(super) fn listed(&mut self, call: &Call) -> Vec<WindowInfo> {
        let all = self.platform.windows();
        all.into_iter()
            .filter(|w| self.hidden(call, w).is_none())
            .collect()
    }

    fn windows_in_words(&mut self, call: &Call) -> String {
        let list = self.listed(call);
        if list.is_empty() {
            return "No windows are open.".into();
        }
        let lines: Vec<String> = list
            .iter()
            .map(|w| {
                let number = self.windows.number(w.id);
                format!(
                    "w{number} {} \"{}\"",
                    short_app(&w.app),
                    clean(&w.title, 60)
                )
            })
            .collect();
        format!("Open windows:\n{}", lines.join("\n"))
    }

    /// A window by number, title or program, the front one first.
    fn window_called(&mut self, call: &Call, said: &str) -> Option<WindowInfo> {
        let said = said.trim().to_lowercase();
        let said = said.strip_suffix(" window").unwrap_or(&said);
        let list = self.listed(call);
        if let Some(n) = said.strip_prefix('w').and_then(|n| n.parse::<u64>().ok()) {
            let id = self.windows.by_number.get(&n).copied();
            return list.into_iter().find(|w| Some(w.id) == id);
        }
        let program = phrase::program(said);
        let find = |test: &dyn Fn(&WindowInfo) -> bool| list.iter().find(|w| test(w)).cloned();
        find(&|w| short_app(&w.app) == program)
            .or_else(|| find(&|w| w.title.to_lowercase() == said))
            .or_else(|| find(&|w| w.title.to_lowercase().contains(said)))
    }

    /// The window a plain call is about: the one named, else the last one
    /// used, else the one in front.
    fn window_meant(&mut self, call: &Call, params: &Value) -> Result<WindowInfo, String> {
        let named = match &params["window"] {
            Value::Null => &params["w"],
            other => other,
        };
        let said = whole(named)
            .map(|n| format!("w{n}"))
            .or_else(|| named.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty());
        if let Some(said) = said {
            return self.window_called(call, &said).ok_or_else(|| {
                let open = self.windows_in_words(call);
                next(
                    format!("No window is called \"{}\". {open}", clean(&said, 60)),
                    "use one of those names, or do action=open target=PROGRAM",
                )
            });
        }
        let list = self.listed(call);
        let current = self.session(&call.session).current;
        let front = self.platform.foreground();
        let of = |id: Option<WindowId>| list.iter().find(|w| Some(w.id) == id).cloned();
        let last = current.and_then(|n| self.windows.by_number.get(&n).copied());
        // Never another window than the one they were in.
        if self.person {
            return of(last).ok_or_else(|| "CoMochi cannot use that window".to_string());
        }
        of(last)
            .or_else(|| of(Some(front)))
            .or_else(|| match list.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            })
            .ok_or_else(|| {
                let open = self.windows_in_words(call);
                next(
                    format!("Which window? {open}"),
                    "do action=switch target=NAME",
                )
            })
    }

    /// Reads the window afresh and remembers it as the current one.
    fn read_plain(&mut self, call: &Call, info: &WindowInfo) -> Result<u64, String> {
        self.allow(call, &info.app, info.pid, Tier::View)?;
        let number = self.windows.number(info.id);
        self.observe(&call.session, number, info, &Query::default())?;
        self.session(&call.session).current = Some(number);
        Ok(number)
    }

    /// The window as a numbered list, whole or only what matches.
    fn in_words(&mut self, call: &Call, info: &WindowInfo, find: Option<&str>) -> String {
        let number = match self.read_plain(call, info) {
            Ok(number) => number,
            Err(e) => return e,
        };
        let lines = self.session(&call.session).memory.lines(number);
        let wanted = find.map(str::to_lowercase);
        let fits = |l: &Line| match &wanted {
            Some(w) => {
                l.node.name.to_lowercase().contains(w)
                    || (!l.node.flags.has(Flags::PASSWORD)
                        && l.node
                            .value
                            .as_deref()
                            .is_some_and(|v| v.to_lowercase().contains(w)))
            }
            None => true,
        };
        let (mut controls, mut texts, mut more) = (0, 0, 0);
        let mut out = format!(
            "w{number} {} \"{}\"",
            short_app(&info.app),
            clean(&info.title, 60)
        );
        for line in lines.iter().filter(|l| !l.hidden && fits(l)) {
            if usable_control(line) || (find.is_some() && line.node.actions.any()) {
                controls += 1;
                if controls <= MOST_CONTROLS {
                    out.push_str(&format!("\n{}", control(line)));
                } else {
                    more += 1;
                }
            } else if matches!(line.node.role, Role::Text | Role::StatusBar | Role::Tooltip)
                && !line.node.name.is_empty()
                && !line.node.flags.has(Flags::OFFSCREEN)
            {
                texts += 1;
                if texts <= MOST_TEXTS {
                    out.push_str(&format!("\n- {}", clean(&line.node.name, LONGEST_TEXT)));
                }
            }
        }
        if controls + texts == 0 {
            out.push_str(match find {
                Some(_) => "\nNothing here matches.",
                None => "\nNothing readable here.",
            });
        }
        if more > 0 {
            out.push_str(&format!(
                "\n({more} more controls: use find, or scroll down)"
            ));
        }
        out
    }

    pub(super) fn screen(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let find = params["find"].as_str().filter(|f| !f.trim().is_empty());
        let named = ["window", "w"].iter().any(|k| !params[*k].is_null());
        if !named && self.listed(call).is_empty() {
            return Ok(Reply::text(self.windows_in_words(call)));
        }
        let info = self.window_meant(call, params)?;
        self.allow(call, &info.app, info.pid, Tier::View)?;
        Ok(Reply::text(self.in_words(call, &info, find)))
    }

    /// The intents of a `do`: a sentence in `text`, or `action` with `target`
    /// and `text`.
    fn intents(params: &Value) -> Result<Vec<Intent>, String> {
        let word = |key: &str| match &params[key] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let action = word("action").trim().to_ascii_lowercase();
        let (target, text) = (word("target"), word("text"));
        let need = |what: &str, value: &str| {
            if value.trim().is_empty() {
                Err(next(
                    format!("{action} needs {what}"),
                    &format!("do action={action} {what}=..."),
                ))
            } else {
                Ok(value.trim().to_string())
            }
        };
        let one = |i: Intent| Ok(vec![i]);
        match action.as_str() {
            "" => phrase::parse(&text).map_err(|e| {
                next(
                    e,
                    "do action=click target=NUMBER, with a number from screen",
                )
            }),
            "click" => one(Intent::Click(need("target", &target)?)),
            "right_click" => one(Intent::RightClick(need("target", &target)?)),
            "double_click" => one(Intent::DoubleClick(need("target", &target)?)),
            "type" => {
                if text.is_empty() {
                    need("text", "")?;
                }
                one(Intent::Type(
                    text,
                    (!target.trim().is_empty()).then(|| target.trim().to_string()),
                ))
            }
            "fill" => one(Intent::Fill(need("target", &target)?, text)),
            "press" => {
                let key = if target.trim().is_empty() {
                    &text
                } else {
                    &target
                };
                one(Intent::Press(need("target", key)?))
            }
            "scroll" => phrase::parse(&format!("scroll {target} {text}")),
            "open" => {
                let target = need("target", &target)?;
                one(if phrase::address(&target).is_some() {
                    Intent::Browse(target)
                } else {
                    Intent::Open(target)
                })
            }
            "switch" => one(Intent::Switch(need("target", &target)?)),
            "wait" => one(if target.trim().is_empty() {
                Intent::Pause
            } else {
                Intent::WaitFor(target.trim().to_string(), 10)
            }),
            other => Err(next(
                format!("There is no action \"{}\"", clean(other, 30)),
                &format!("do with action one of {}", phrase::ACTIONS.join(", ")),
            )),
        }
    }

    pub(super) fn plain(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let intents = Self::intents(params)?;
        if intents.len() > MOST_PARTS {
            return Err(format!("at most {MOST_PARTS} things in one go"));
        }
        // Naming a window makes it the current one.
        if ["window", "w"].iter().any(|k| !params[*k].is_null()) {
            let info = self.window_meant(call, params)?;
            let number = self.windows.number(info.id);
            self.session(&call.session).current = Some(number);
        }
        let mut done: Vec<String> = Vec::new();
        for intent in &intents {
            match self.carry_out(call, intent) {
                Ok(Done::Did(what)) => done.push(what),
                Ok(Done::Answer(text)) => {
                    done.push(text);
                    if intents.len() == 1 {
                        return Ok(Reply::text(done.join("\n")));
                    }
                }
                Err(e) => {
                    let before = if done.is_empty() {
                        String::new()
                    } else {
                        format!("{}\nThen it stopped: ", done.join("\n"))
                    };
                    return Err(format!("{before}{e}"));
                }
            }
        }
        // Someone listening wants what happened, not the window read out.
        if self.person {
            return Ok(Reply::text(done.join(". ")));
        }
        // What is there now, so the next choice needs no other call.
        if let Ok(info) = self.window_meant(call, &json!({})) {
            done.push(self.in_words(call, &info, None));
        } else {
            done.push(self.windows_in_words(call));
        }
        Ok(Reply::text(done.join("\n")))
    }

    /// Finds a named control in the current window.
    fn control_meant(
        &mut self,
        call: &Call,
        said: &str,
        purpose: Use,
    ) -> Result<(u64, Line), String> {
        let info = self.window_meant(call, &json!({}))?;
        let number = self.read_plain(call, &info)?;
        let lines = self.session(&call.session).memory.lines(number);
        let show = |refs: &[u32]| -> String {
            refs.iter()
                .filter_map(|r| lines.iter().find(|l| l.r == *r))
                .map(control)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let said = clean(said, 60);
        match phrase::pick(lines, &said, purpose) {
            Ok(r) => lines
                .iter()
                .find(|l| l.r == r)
                .cloned()
                .map(|l| (number, l))
                .ok_or_else(|| "it has just gone".to_string()),
            Err(Miss::Several(refs)) => Err(next(
                format!("Several are called \"{said}\": {}", show(&refs)),
                &format!("the same with target={}", refs[0]),
            )),
            Err(Miss::None(refs)) if refs.is_empty() => Err(next(
                format!(
                    "Nothing in \"{}\" is called \"{said}\"",
                    clean(&info.title, 40)
                ),
                "screen, to see what is there",
            )),
            Err(Miss::None(refs)) => Err(next(
                format!(
                    "Nothing is called \"{said}\". Did you mean {}?",
                    show(&refs)
                ),
                &format!("the same with target={}", refs[0]),
            )),
        }
    }

    /// Runs one step through `act`, under all of its rules.
    fn step_plain(&mut self, call: &Call, number: u64, step: Value) -> Result<(), String> {
        let before: Vec<WindowId> = self.platform.windows().iter().map(|w| w.id).collect();
        let reply = self.act(call, &json!({"w": number, "steps": [step], "obs": "none"}))?;
        let text = reply
            .content
            .iter()
            .find_map(|c| match c {
                comochi_proto::Content::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .unwrap_or_default();
        if !reply.ok {
            let why = text.lines().next().unwrap_or_default();
            // "fail 1/1 click 3: why" is for programs; the reason is enough.
            let why = why.split_once(": ").map_or(why, |(_, w)| w);
            return Err(next(why, "screen, to see how things are"));
        }
        // A window it opened is where things go on.
        let new = self
            .listed(call)
            .into_iter()
            .find(|w| !before.contains(&w.id));
        if let Some(new) = new {
            let number = self.windows.number(new.id);
            self.session(&call.session).current = Some(number);
        }
        Ok(())
    }

    /// Asks the person before a press that cannot be taken back.
    fn confirm(&mut self, call: &Call, app: &str, place: &str, what: &str) -> Result<(), String> {
        if call.config.confirm == Approval::Allow {
            return Ok(());
        }
        self.agreed(call, app, place, what).map_err(|why| {
            if why.starts_with("waiting") {
                next(
                    format!("waiting: the person is being asked whether to {what}"),
                    "the same call again, in a moment",
                )
            } else {
                next(why, "stop, and tell them what you were trying to do")
            }
        })
    }

    /// A step the person has already been asked about, if it needed asking.
    fn step_agreed(
        &mut self,
        call: &Call,
        number: u64,
        step: Value,
        what: String,
    ) -> Result<(), String> {
        // Only that press: anything else it turns into is asked about again.
        self.vouched = Some(what);
        let done = self.step_plain(call, number, step);
        self.vouched = None;
        done
    }

    fn press_plain(
        &mut self,
        call: &Call,
        said: &str,
        extra: Option<Value>,
        verb: &str,
    ) -> Result<Done, String> {
        let (number, line) = self.control_meant(call, said, Use::Press)?;
        let name = clean(&line.node.name, 60);
        let count = extra.as_ref().and_then(whole).unwrap_or(1) as u32;
        let mut step = vec![json!("click"), json!(line.r)];
        step.extend(extra);
        if phrase::is_risky(&name) {
            let app = self.app_of(number);
            let what = format!("press \"{name}\"{}", times(count));
            let place = format!("w{number} {step:?}");
            self.confirm(call, &app, &place, &what)?;
            self.step_agreed(call, number, Value::Array(step), what)?;
        } else {
            self.step_plain(call, number, Value::Array(step))?;
        }
        Ok(Done::Did(format!("{verb} \"{name}\".")))
    }

    fn app_of(&mut self, number: u64) -> String {
        let window = self.windows.by_number.get(&number).copied();
        window
            .and_then(|w| self.platform.window(w))
            .map_or_else(String::new, |i| short_app(&i.app).to_string())
    }

    /// The current window, read, for steps about no control in particular.
    fn here(&mut self, call: &Call) -> Result<(u64, WindowInfo), String> {
        let info = self.window_meant(call, &json!({}))?;
        Ok((self.read_plain(call, &info)?, info))
    }

    fn key_plain(&mut self, call: &Call, combo: &str) -> Result<Done, String> {
        let (number, info) = self.here(call)?;
        // Delete removes a letter in a field, but a file in a list. Other keys
        // are asked about by `act`.
        let lines = self.session(&call.session).memory.lines(number);
        let removes = key_presses(combo, lines)
            .filter(|_| combo.ends_with("delete") || combo.ends_with("del"));
        if let Some(what) = removes {
            let app = short_app(&info.app).to_string();
            let place = format!("w{number} {combo}");
            self.confirm(call, &app, &place, &what)?;
            self.step_agreed(call, number, json!(["key", combo]), what)?;
        } else {
            self.step_plain(call, number, json!(["key", combo]))?;
        }
        Ok(Done::Did(format!("Pressed {combo}.")))
    }

    fn switch_plain(&mut self, call: &Call, info: &WindowInfo) -> Result<Done, String> {
        self.allow(call, &info.app, info.pid, Tier::View)?;
        let number = self.windows.number(info.id);
        self.session(&call.session).current = Some(number);
        let behaviour = crate::behaviour::of(self.mode());
        if behaviour.bring_forward {
            self.gate(&behaviour)?;
            self.platform.bring_forward(info.id);
        }
        Ok(Done::Did(format!(
            "Now in {} \"{}\".",
            short_app(&info.app),
            clean(&info.title, 60)
        )))
    }

    fn launch_plain(
        &mut self,
        call: &Call,
        program: &str,
        args: Vec<String>,
    ) -> Result<Done, String> {
        let before: Vec<WindowId> = self.platform.windows().iter().map(|w| w.id).collect();
        let params = if args.is_empty() {
            json!({"open": program})
        } else {
            json!({"open": program, "args": args})
        };
        self.apps(call, &params).map_err(|e| {
            next(
                format!("Could not open {program}: {e}"),
                "do action=open with another program name",
            )
        })?;
        let new = self
            .listed(call)
            .into_iter()
            .find(|w| !before.contains(&w.id));
        // A program that was already running often just comes forward.
        let opened = new.or_else(|| self.window_called(call, program));
        if let Some(w) = opened {
            let number = self.windows.number(w.id);
            self.session(&call.session).current = Some(number);
        }
        Ok(Done::Did(format!("Opened {program}.")))
    }

    fn carry_out(&mut self, call: &Call, intent: &Intent) -> Result<Done, String> {
        match intent {
            Intent::Windows => Ok(Done::Answer(self.windows_in_words(call))),
            Intent::Screen(find) => {
                let info = self.window_meant(call, &json!({}))?;
                self.allow(call, &info.app, info.pid, Tier::View)?;
                Ok(Done::Answer(self.in_words(call, &info, find.as_deref())))
            }
            Intent::Click(said) => self.press_plain(call, said, None, "Clicked"),
            Intent::RightClick(said) => {
                self.press_plain(call, said, Some(json!("right")), "Right-clicked")
            }
            Intent::DoubleClick(said) => {
                self.press_plain(call, said, Some(json!(2)), "Double-clicked")
            }
            Intent::Press(said) => match phrase::combo(said) {
                None => self.press_plain(call, said, None, "Pressed"),
                // A "Home" button on screen is meant before the Home key.
                Some(_) if self.names_a_control(call, said) => {
                    self.press_plain(call, said, None, "Pressed")
                }
                Some(combo) => self.key_plain(call, &combo),
            },
            Intent::Key(combo) => self.key_plain(call, combo),
            Intent::Type(text, None) => {
                let (number, _) = self.here(call)?;
                self.step_plain(call, number, json!(["type", null, text]))?;
                Ok(Done::Did(format!("Typed \"{}\".", clean(text, 60))))
            }
            Intent::Type(text, Some(into)) => {
                let (number, line) = self.control_meant(call, into, Use::Text)?;
                self.step_plain(call, number, json!(["type", line.r, text]))?;
                Ok(Done::Did(format!(
                    "Typed \"{}\" into \"{}\".",
                    clean(text, 60),
                    clean(&line.node.name, 60)
                )))
            }
            Intent::Fill(said, text) => {
                let (number, line) = self.control_meant(call, said, Use::Text)?;
                self.step_plain(call, number, json!(["set", line.r, text]))?;
                Ok(Done::Did(format!(
                    "\"{}\" is now \"{}\".",
                    clean(&line.node.name, 60),
                    clean(text, 60)
                )))
            }
            Intent::Scroll(direction, pages) => {
                let (number, _) = self.here(call)?;
                let largest = self
                    .session(&call.session)
                    .memory
                    .lines(number)
                    .iter()
                    .filter(|l| !l.hidden && l.node.actions.has(Actions::SCROLL))
                    .max_by_key(|l| i64::from(l.node.rect.w) * i64::from(l.node.rect.h))
                    .map(|l| l.r);
                let step = match (largest, *direction) {
                    (Some(r), _) => json!(["scroll", r, direction, pages]),
                    (None, "up") => json!(["key", "pageup", pages]),
                    (None, "down") => json!(["key", "pagedown", pages]),
                    (None, _) => return Err("nothing here scrolls sideways".into()),
                };
                self.step_plain(call, number, step)?;
                Ok(Done::Did(format!("Scrolled {direction}.")))
            }
            Intent::Show(said) => {
                let (number, line) = self.control_meant(call, said, Use::See)?;
                self.step_plain(call, number, json!(["scroll", line.r, 0]))?;
                Ok(Done::Did(format!(
                    "\"{}\" is in view.",
                    clean(&line.node.name, 60)
                )))
            }
            Intent::Expand(said) => {
                let (number, line) = self.control_meant(call, said, Use::Press)?;
                self.step_plain(call, number, json!(["invoke", line.r, "expand"]))?;
                Ok(Done::Did(format!(
                    "Opened up \"{}\".",
                    clean(&line.node.name, 60)
                )))
            }
            Intent::WaitFor(what, seconds) => {
                let (number, _) = self.here(call)?;
                self.step_plain(call, number, json!(["wait", "text", what, seconds]))?;
                Ok(Done::Did(format!("\"{}\" is there.", clean(what, 60))))
            }
            Intent::Pause => {
                let (number, _) = self.here(call)?;
                self.step_plain(call, number, json!(["wait", "idle"]))?;
                Ok(Done::Did("Waited.".into()))
            }
            Intent::Switch(said) => match self.window_called(call, said) {
                Some(info) => self.switch_plain(call, &info),
                None => {
                    let open = self.windows_in_words(call);
                    Err(next(
                        format!("No window is called \"{}\". {open}", clean(said, 60)),
                        "do action=open target=PROGRAM, or one of those names",
                    ))
                }
            },
            Intent::Browse(said) => {
                let url = phrase::address(said).ok_or("that is not a web address")?;
                const BROWSERS: [&str; 5] = ["msedge", "chrome", "brave", "vivaldi", "firefox"];
                let here = self
                    .window_meant(call, &json!({}))
                    .map(|w| short_app(&w.app).to_string());
                let browser = here
                    .ok()
                    .filter(|a| BROWSERS.contains(&a.as_str()))
                    .unwrap_or_else(|| "msedge".into());
                self.launch_plain(call, &browser, vec![url])
            }
            Intent::Open(said) => {
                // "Open File" is a menu, "open Downloads" a folder on screen,
                // "open notepad" a program: whatever is called that.
                if self.names_a_control(call, said) {
                    return self.press_plain(call, said, None, "Opened");
                }
                let program = phrase::program(said);
                self.launch_plain(call, &program, Vec::new())
            }
        }
    }

    /// Whether exactly one control in the current window has this name.
    fn names_a_control(&mut self, call: &Call, said: &str) -> bool {
        self.window_meant(call, &json!({})).is_ok() && {
            phrase::number(said).is_none() && self.control_meant(call, said, Use::Press).is_ok()
        }
    }
}

enum Done {
    /// Something happened; the window is shown afterwards.
    Did(String),
    /// The reply is the point.
    Answer(String),
}
