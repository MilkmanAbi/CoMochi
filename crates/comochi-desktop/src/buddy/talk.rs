//! What someone wants who talks to the mochi, or types it. Only the words are
//! looked at here; nothing is done.

/// What was asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    /// Go through the page together; with them telling it the answers, if they
    /// said so.
    Help(Option<bool>),
    About,
    Read,
    Settings,
    Leave,
    /// Words for the engine that presses, opens and scrolls. `ask`: it changes
    /// something, so what was heard is checked first.
    Do {
        words: String,
        ask: bool,
    },
    /// A question for an AI, if there is one.
    Question(String),
}

/// Sentences it knows as they are. The recogniser is told to expect them.
const KNOWN: [(&str, Want); 28] = [
    ("help", Want::Help(None)),
    ("help me", Want::Help(None)),
    ("help me with this", Want::Help(None)),
    ("help me with this form", Want::Help(None)),
    ("help me with this page", Want::Help(None)),
    ("I need help", Want::Help(None)),
    ("I am stuck", Want::Help(None)),
    ("I'm stuck", Want::Help(None)),
    ("show me how", Want::Help(Some(false))),
    ("show me what to do", Want::Help(Some(false))),
    ("do it with me", Want::Help(Some(true))),
    ("do it for me", Want::Help(Some(true))),
    ("fill this in with me", Want::Help(Some(true))),
    ("fill this in for me", Want::Help(Some(true))),
    ("what is this", Want::About),
    ("what is this page", Want::About),
    ("what is this page for", Want::About),
    ("where am I", Want::About),
    ("read this", Want::Read),
    ("read this to me", Want::Read),
    ("read the page", Want::Read),
    ("read the window", Want::Read),
    ("read it to me", Want::Read),
    ("change settings", Want::Settings),
    ("change how you help me", Want::Settings),
    ("go away", Want::Leave),
    ("never mind", Want::Leave),
    ("no thanks", Want::Leave),
];

/// What may be said, for the recogniser.
pub fn sentences() -> impl Iterator<Item = String> {
    KNOWN.iter().map(|(words, _)| (*words).to_string())
}

const POLITE: [&str; 12] = [
    "hey mochi",
    "hi mochi",
    "hello mochi",
    "okay mochi",
    "mochi",
    "please",
    "can you",
    "could you",
    "would you",
    "i want you to",
    "i want to",
    "just",
];

/// The rest after these words, if it begins with them.
fn after<'a>(text: &'a str, lead: &str) -> Option<&'a str> {
    let head = text.get(..lead.len())?;
    let rest = &text[lead.len()..];
    (head.eq_ignore_ascii_case(lead) && (rest.is_empty() || rest.starts_with([' ', ','])))
        .then(|| rest.trim_start_matches([' ', ',']))
}

/// `names`: what can be pressed on the page.
pub fn want(said: &str, names: &[String]) -> Want {
    let mut words = said.trim().trim_end_matches(['.', '!', '?', ' ']);
    while let Some(rest) = POLITE.iter().find_map(|p| after(words, p)) {
        words = rest;
    }
    words = words.strip_suffix(" please").unwrap_or(words);
    let plain = words.replace('\u{2019}', "'");
    if words.is_empty() {
        return Want::Help(None);
    }
    if let Some((_, want)) = KNOWN.iter().find(|(k, _)| k.eq_ignore_ascii_case(&plain)) {
        return want.clone();
    }
    if let Some(question) = after(words, "ask").filter(|q| !q.is_empty()) {
        return Want::Question(question.into());
    }
    let does = |ask: bool| Want::Do {
        words: words.into(),
        ask,
    };
    // Looking further changes nothing.
    if after(words, "scroll").is_some() {
        return does(false);
    }
    let acts = [
        "open",
        "switch to",
        "press",
        "click",
        "choose",
        "select",
        "type",
        "go to",
        "go back",
    ];
    if acts.iter().any(|a| after(words, a).is_some()) {
        return does(true);
    }
    match names.iter().find(|n| n.eq_ignore_ascii_case(words)) {
        Some(name) => Want::Do {
            words: format!("click {name}"),
            ask: true,
        },
        None => Want::Question(words.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_what_is_wanted_however_politely_it_is_said() {
        let names = ["Sign in".to_string(), "Help".to_string()];
        let does = |words: &str, ask| Want::Do {
            words: words.into(),
            ask,
        };
        for (said, wanted) in [
            (
                "Hey Mochi, can you help me with this form?",
                Want::Help(None),
            ),
            ("Hey Mochi", Want::Help(None)),
            ("Help", Want::Help(None)),
            ("I\u{2019}m stuck", Want::Help(None)),
            ("please fill this in with me", Want::Help(Some(true))),
            ("read this to me please", Want::Read),
            ("What is this page for?", Want::About),
            ("change settings", Want::Settings),
            ("scroll down", does("scroll down", false)),
            ("open Notepad.", does("open Notepad", true)),
            ("sign in", does("click Sign in", true)),
            ("ask is this safe", Want::Question("is this safe".into())),
            (
                "how do I make the words bigger?",
                Want::Question("how do I make the words bigger".into()),
            ),
        ] {
            assert_eq!(want(said, &names), wanted, "{said}");
        }
    }
}
