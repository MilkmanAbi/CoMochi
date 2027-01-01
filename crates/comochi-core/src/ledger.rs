//! What was done lately, in words for the person: the receipt ("what changed?")
//! and "where was I?". Kept in memory only and never given to an agent. What a
//! password field holds never gets here.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Entries kept. Older ones are of no use to someone who lost their place.
const MOST: usize = 30;
/// Changes on screen told for one entry; the rest are counted.
const MOST_SEEN: usize = 4;

/// Shared by the engine, which writes, and the person's tools, which read.
pub type Shared = Arc<Mutex<Ledger>>;

/// One batch of steps in one window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub at: Instant,
    /// Asked for with the person's own tools, not done by an agent.
    pub person: bool,
    pub app: String,
    pub window: String,
    /// `Pressed "Save"`.
    pub did: Vec<String>,
    /// `"Saved" appeared`, by comparing the window before and after.
    pub saw: Vec<String>,
    /// Whether the window was looked at afterwards at all.
    pub looked: bool,
    /// Why it stopped early.
    pub stopped: Option<String>,
    /// How to put it back.
    pub undo: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Ledger {
    entries: VecDeque<Entry>,
    /// The person's last question to the assistant.
    asked: Option<(Instant, String)>,
}

fn ago(since: Duration) -> String {
    let minutes = since.as_secs() / 60;
    match minutes {
        0 => "just now".into(),
        1 => "a minute ago".into(),
        2..=59 => format!("{minutes} minutes ago"),
        60..=119 => "an hour ago".into(),
        _ => format!("{} hours ago", minutes / 60),
    }
}

fn place(entry: &Entry) -> String {
    if entry.window.is_empty() {
        entry.app.clone()
    } else {
        format!("{}, \"{}\"", entry.app, entry.window)
    }
}

impl Entry {
    fn words(&self, now: Instant) -> String {
        let who = if self.person { "You asked, and I" } else { "I" };
        let mut lines = vec![format!(
            "In {}, {}:",
            place(self),
            ago(now.saturating_duration_since(self.at))
        )];
        if self.did.is_empty() {
            lines.push(format!("{who} did nothing."));
        } else {
            lines.push(format!("{who} {}.", self.did.join(", then ")));
        }
        if let Some(why) = &self.stopped {
            lines.push(format!("Then it stopped: {why}."));
        }
        if !self.did.is_empty() {
            lines.push(match self.saw.len() {
                0 if !self.looked => "I did not look at the screen after that.".into(),
                0 => "I saw nothing change on screen, so please check it.".into(),
                n if n > MOST_SEEN => format!(
                    "On screen: {}, and {} more.",
                    self.saw[..MOST_SEEN].join(", "),
                    n - MOST_SEEN
                ),
                _ => format!("On screen: {}.", self.saw.join(", ")),
            });
        }
        if !self.undo.is_empty() {
            lines.push(format!("To put it back: {}.", self.undo.join("; ")));
        }
        lines.join("\n")
    }
}

impl Ledger {
    pub fn add(&mut self, entry: Entry) {
        if self.entries.len() == MOST {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    /// The person asked the assistant something: a receipt starts here.
    pub fn asked(&mut self, question: &str, now: Instant) {
        self.asked = Some((now, crate::render::clean(question.trim(), 160)));
    }

    /// What was done since the last question, or else the last thing done.
    pub fn receipt(&self, now: Instant) -> String {
        let since = self.asked.as_ref().map(|(at, _)| *at);
        let mut told: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| since.is_some_and(|at| e.at >= at))
            .collect();
        if told.is_empty() {
            told.extend(self.entries.back());
        }
        if told.is_empty() {
            return "Nothing has been done yet.".into();
        }
        let words: Vec<String> = told.iter().map(|e| e.words(now)).collect();
        words.join("\n\n")
    }

    /// Where the person was: the window, what they wanted, and the last step.
    pub fn resume(&self, now: Instant) -> String {
        let mut lines = Vec::new();
        if let Some((at, question)) = &self.asked {
            let when = ago(now.saturating_duration_since(*at));
            lines.push(format!("You last asked, {when}: \"{question}\""));
        }
        if let Some(last) = self.entries.back() {
            lines.push(format!("The last thing done was in {}.", place(last)));
            if let Some(did) = last.did.last() {
                lines.push(format!("I {did}."));
            }
            if let Some(why) = &last.stopped {
                lines.push(format!("It is not finished: {why}."));
            }
        }
        if lines.is_empty() {
            return "There is nothing to go back to yet.".into();
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(at: Instant, did: &[&str], saw: &[&str]) -> Entry {
        let own = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Entry {
            at,
            person: false,
            app: "notepad".into(),
            window: "Letter".into(),
            did: own(did),
            saw: own(saw),
            looked: true,
            stopped: None,
            undo: Vec::new(),
        }
    }

    #[test]
    fn a_receipt_never_claims_what_was_not_seen() {
        let now = Instant::now();
        let mut ledger = Ledger::default();
        assert_eq!(ledger.receipt(now), "Nothing has been done yet.");
        ledger.add(entry(now, &["pressed \"Save\""], &[]));
        let text = ledger.receipt(now);
        assert!(text.contains("I pressed \"Save\"."), "{text}");
        assert!(text.contains("please check it"), "{text}");
        ledger.add(entry(now, &["pressed \"Save\""], &["\"Saved\" appeared"]));
        let text = ledger.receipt(now);
        assert!(text.contains("On screen: \"Saved\" appeared."), "{text}");
        assert!(!text.contains("please check"), "only the last: {text}");
    }

    #[test]
    fn a_receipt_covers_everything_since_the_question() {
        let start = Instant::now();
        let later = |s| start + Duration::from_secs(s);
        let mut ledger = Ledger::default();
        ledger.add(entry(start, &["pressed \"Old\""], &[]));
        ledger.asked("renew my card", later(10));
        ledger.add(entry(later(11), &["pressed \"One\""], &[]));
        ledger.add(entry(later(12), &["pressed \"Two\""], &[]));
        let text = ledger.receipt(later(13));
        assert!(text.contains("One") && text.contains("Two") && !text.contains("Old"));
    }

    #[test]
    fn where_was_i_says_the_wish_the_place_and_what_is_left() {
        let start = Instant::now();
        let mut ledger = Ledger::default();
        assert!(ledger.resume(start).contains("nothing to go back to"));
        ledger.asked("renew my card", start);
        let mut half = entry(start, &["filled in \"Name\""], &[]);
        half.stopped = Some("you said no to press \"Send\"".into());
        ledger.add(half);
        let text = ledger.resume(start + Duration::from_secs(20 * 60));
        for part in [
            "20 minutes ago",
            "renew my card",
            "Letter",
            "filled in",
            "not finished",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn it_forgets_the_oldest() {
        let now = Instant::now();
        let mut ledger = Ledger::default();
        for _ in 0..MOST + 5 {
            ledger.add(entry(now, &["x"], &[]));
        }
        assert_eq!(ledger.entries.len(), MOST);
    }
}
