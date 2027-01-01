//! Understanding a spoken wish without a model or a network. The recogniser is
//! told to expect only what makes sense now: a few verbs, the names of the
//! controls on screen, and the tools' own commands. A small vocabulary is what
//! makes a small recogniser reliable.

use super::Command;
use crate::model::{Actions, Role};
use crate::render::Line;
use serde_json::{json, Value};

/// Verbs that go before a control's name, and the action each stands for.
const VERBS: [(&str, &str); 9] = [
    ("click", "click"),
    ("press", "click"),
    ("choose", "click"),
    ("select", "click"),
    ("check", "click"),
    ("go to", "click"),
    ("right click", "right_click"),
    ("double click", "double_click"),
    ("click on", "click"),
];

/// Whole sentences the plain-words engine understands as they are.
const SENTENCES: [&str; 14] = [
    "scroll down",
    "scroll up",
    "press enter",
    "press escape",
    "press tab",
    "press space",
    "press backspace",
    "copy",
    "paste",
    "undo",
    "select all",
    "go back",
    "press page down",
    "press page up",
];

const COMMANDS: [(&str, Command); 28] = [
    ("help", Command::Help),
    ("what can I say", Command::Help),
    ("where am I", Command::Where),
    ("read the window", Command::Read),
    ("read this", Command::Read),
    ("read the selection", Command::Selection),
    ("start dictation", Command::Dictate),
    ("talk to the assistant", Command::Assistant),
    ("play the window", Command::Sounds),
    ("what does it look like", Command::Sounds),
    ("what is under the pointer", Command::Pointer),
    ("read the picture", Command::Ocr),
    ("show letters", Command::Hints),
    ("show grid", Command::Grid),
    ("start scanning", Command::Scan),
    ("crosshair", Command::Crosshair),
    ("next filter", Command::Filter),
    ("stronger filter", Command::Stronger),
    ("weaker filter", Command::Weaker),
    ("deeper blacks", Command::DeepBlacks),
    ("speak faster", Command::Faster),
    ("what changed", Command::Changed),
    ("what did you do", Command::Changed),
    ("where was i", Command::Resume),
    ("speak slower", Command::Slower),
    ("say that again", Command::Repeat),
    ("be quiet", Command::Hush),
    ("never mind", Command::Hush),
];

/// More names than this and they begin to sound alike.
const MOST_NAMES: usize = 250;
const MOST_WORDS: usize = 6;

/// What may be said now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vocabulary {
    /// As spoken, and as the control is really called.
    pub names: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Command(Command),
    /// For the plain-words engine: `{"action", "target"}` or `{"text"}`.
    Do(Value),
    /// For the assistant.
    Ask(String),
}

/// What a dictated sentence means.
#[derive(Clone, Debug, PartialEq)]
pub enum Dictated {
    Write(String),
    /// A sign that belongs right after the last word.
    Sign(&'static str),
    /// A key, as the plain-words engine takes it.
    Press(&'static str),
    Stop,
}

/// Said on their own, these are not text. The recogniser is told to listen for
/// them, and writes some as the sign itself.
pub const DICTATED: [(&str, Dictated); 11] = [
    ("full stop", Dictated::Sign(".")),
    ("period", Dictated::Sign(".")),
    ("comma", Dictated::Sign(",")),
    ("question mark", Dictated::Sign("?")),
    ("exclamation mark", Dictated::Sign("!")),
    // Enter by itself would send the message in many chats.
    ("new line", Dictated::Press("shift+enter")),
    ("new paragraph", Dictated::Press("shift+enter")),
    ("scratch that", Dictated::Press("ctrl+z")),
    ("undo that", Dictated::Press("ctrl+z")),
    ("stop dictation", Dictated::Stop),
    ("stop listening", Dictated::Stop),
];

/// What a dictated sentence asks for, in order.
pub fn dictated(said: &str) -> Vec<Dictated> {
    let mut parts = Vec::new();
    // A new line in the middle is a key too, never an Enter that sends.
    for (i, line) in said.trim_matches([' ', '\r']).split('\n').enumerate() {
        if i > 0 {
            parts.push(Dictated::Press("shift+enter"));
        }
        let line = line.trim();
        let plain = line
            .trim_end_matches(['.', ',', '?', '!'])
            .to_ascii_lowercase();
        let known = DICTATED.iter().find(|(words, what)| {
            *words == plain || matches!(what, Dictated::Sign(sign) if *sign == line)
        });
        if let Some((_, what)) = known {
            parts.push(what.clone());
        } else if !line.is_empty() {
            parts.push(Dictated::Write(line.to_string()));
        }
    }
    parts
}

/// A name as it would be said: words only.
fn spoken(name: &str) -> String {
    let words: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' || c == '\u{2019}' {
                c
            } else {
                ' '
            }
        })
        .collect();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Vocabulary {
    pub fn of(lines: &[Line]) -> Vocabulary {
        let mut names: Vec<(String, String)> = Vec::new();
        for line in lines {
            let n = &line.node;
            let acts = Actions(n.actions.0 & !Actions::SCROLL.0).any();
            let said = spoken(&n.name);
            let words = said.split(' ').count();
            if line.hidden
                || !acts
                || said.is_empty()
                || words > MOST_WORDS
                || matches!(n.role, Role::Window | Role::Dialog | Role::TitleBar)
                || names.iter().any(|(s, _)| s.eq_ignore_ascii_case(&said))
            {
                continue;
            }
            names.push((said, n.name.clone()));
        }
        names.truncate(MOST_NAMES);
        Vocabulary { names }.shortened()
    }

    /// Answers to choose from, and nothing else.
    pub fn choices(answers: &[String]) -> Vocabulary {
        let mut names: Vec<(String, String)> = Vec::new();
        for answer in answers.iter().take(MOST_NAMES) {
            let said = spoken(answer);
            let known = names.iter().any(|(s, _)| s.eq_ignore_ascii_case(&said));
            if !said.is_empty() && !known {
                names.push((said, answer.clone()));
            }
        }
        Vocabulary { names }.shortened()
    }

    fn shortened(self) -> Vocabulary {
        let mut names = self.names;
        // "Minimise" is enough for "Minimise Calculator" if nothing else
        // begins with it.
        let first = |s: &str| s.split(' ').next().unwrap_or("").to_lowercase();
        let short: Vec<(String, String)> = names
            .iter()
            .filter(|(s, _)| s.contains(' ') && first(s).chars().count() >= 4)
            .filter(|(s, _)| names.iter().filter(|(o, _)| first(o) == first(s)).count() == 1)
            .map(|(s, name)| (s.split(' ').next().unwrap_or("").to_string(), name.clone()))
            .collect();
        names.extend(short);
        Vocabulary { names }
    }

    pub fn verbs() -> impl Iterator<Item = &'static str> {
        VERBS.iter().map(|(v, _)| *v)
    }

    /// What may be said whole, whatever is on screen.
    pub fn sentences() -> impl Iterator<Item = &'static str> {
        SENTENCES
            .into_iter()
            .chain(COMMANDS.into_iter().map(|(s, _)| s))
    }

    pub fn named(&self, said: &str) -> Option<&str> {
        self.names
            .iter()
            .find(|(s, _)| s.eq_ignore_ascii_case(said))
            .map(|(_, name)| name.as_str())
    }

    pub fn understand(&self, said: &str) -> Option<Heard> {
        let said = said.trim();
        if said.is_empty() {
            return None;
        }
        // What is on screen comes first: a "Help" button is what "help" means.
        if let Some(name) = self.named(said) {
            return Some(Heard::Do(json!({"action": "click", "target": name})));
        }
        if let Some((_, command)) = COMMANDS.iter().find(|(s, _)| s.eq_ignore_ascii_case(said)) {
            return Some(Heard::Command(*command));
        }
        for (verb, action) in VERBS {
            let rest = said
                .get(..verb.len())
                .filter(|head| head.eq_ignore_ascii_case(verb))
                .and_then(|_| said.get(verb.len()..))
                .and_then(|rest| rest.strip_prefix(' '));
            if let Some(name) = rest.and_then(|r| self.named(r.trim())) {
                return Some(Heard::Do(json!({"action": action, "target": name})));
            }
        }
        // "Ask" and something after it. "ask" alone may be what a button says.
        let asked = said
            .get(..4)
            .filter(|head| head.eq_ignore_ascii_case("ask "))
            .and_then(|_| said.get(4..));
        if let Some(question) = asked.map(str::trim).filter(|q| !q.is_empty()) {
            return Some(Heard::Ask(question.to_string()));
        }
        // Typing, opening a program and the like.
        Some(Heard::Do(json!({ "text": said })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Node;

    fn vocabulary(names: &[&str]) -> Vocabulary {
        let root = Node {
            children: names
                .iter()
                .enumerate()
                .map(|(i, name)| Node {
                    actions: Actions::INVOKE,
                    key: i.to_string(),
                    rect: crate::Rect {
                        x: 0,
                        y: i as i32 * 30,
                        w: 80,
                        h: 20,
                    },
                    ..Node::new(Role::Button, *name)
                })
                .collect(),
            ..Node::new(Role::Window, "App")
        };
        Vocabulary::of(&crate::access::lines(&root))
    }

    #[test]
    fn what_is_said_becomes_what_is_there() {
        let v = vocabulary(&["Save As...", "Don't Save", "Minimise Calculator", "Help"]);
        let click = |name: &str| Some(Heard::Do(json!({"action": "click", "target": name})));
        assert_eq!(v.understand("click save as"), click("Save As..."));
        assert_eq!(v.understand("don't save"), click("Don't Save"));
        assert_eq!(v.understand("press minimise"), click("Minimise Calculator"));
        assert_eq!(v.understand("help"), click("Help"));
        assert_eq!(
            v.understand("where am I"),
            Some(Heard::Command(Command::Where))
        );
        assert_eq!(
            v.understand("right click help"),
            Some(Heard::Do(
                json!({"action": "right_click", "target": "Help"})
            ))
        );
        let typed = "type hello into Name";
        assert_eq!(
            v.understand(typed),
            Some(Heard::Do(json!({ "text": typed })))
        );
        assert_eq!(v.understand("  "), None);
        let asked = v.understand("Ask what this window is for");
        assert_eq!(asked, Some(Heard::Ask("what this window is for".into())));
        assert_eq!(
            vocabulary(&[]).understand("help"),
            Some(Heard::Command(Command::Help))
        );
    }

    #[test]
    fn dictation_tells_text_from_signs_and_keys() {
        let one = |said: &str| {
            let mut parts = dictated(said);
            assert_eq!(parts.len(), 1, "{said:?}");
            parts.remove(0)
        };
        for full in ["Full stop.", "full stop", "."] {
            assert_eq!(one(full), Dictated::Sign("."));
        }
        for line in ["new line", "\n", "\r\n"] {
            assert_eq!(one(line), Dictated::Press("shift+enter"));
        }
        assert_eq!(one("Stop dictation"), Dictated::Stop);
        let text = "The bus made a full stop";
        assert_eq!(one(text), Dictated::Write(text.into()));
        assert!(dictated(" ").is_empty());
        let write = |t: &str| Dictated::Write(t.into());
        let line = Dictated::Press("shift+enter");
        assert_eq!(dictated("one\ntwo"), [write("one"), line, write("two")]);
        for key in ["shift+enter", "ctrl+z"] {
            assert!(crate::phrase::combo(key).is_some(), "{key}");
        }
    }

    #[test]
    fn a_shared_first_word_is_not_a_name() {
        let v = vocabulary(&["Memory add", "Memory store", "…"]);
        assert!(v.named("memory").is_none());
        assert_eq!(v.names.len(), 2);
    }

    #[test]
    fn every_sentence_offered_is_understood_by_the_engine() {
        for sentence in SENTENCES {
            assert!(crate::phrase::parse(sentence).is_ok(), "{sentence}");
        }
    }
}
