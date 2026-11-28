//! Messages to the person: progress, questions, "only you can do this". Each
//! has an id, so a question can be answered later and a progress note updated
//! in place.

use std::collections::VecDeque;

/// Longest message, in characters. Cards are for a sentence or two.
pub const MAX_TEXT: usize = 300;
pub const MAX_OPTIONS: usize = 4;
/// Notices remembered for `notify` with no arguments.
const KEPT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Info,
    /// Work under way; replaces the session's previous progress card.
    Progress,
    Done,
    /// The agent is unsure and needs the person.
    Stuck,
    /// Something only the person can do, such as a Windows permission prompt.
    Attention,
    /// A question with buttons.
    Ask,
}

impl Kind {
    pub fn parse(text: &str) -> Option<Kind> {
        Some(match text {
            "info" => Kind::Info,
            "progress" => Kind::Progress,
            "done" => Kind::Done,
            "stuck" | "help" | "confused" => Kind::Stuck,
            "attention" | "needed" => Kind::Attention,
            "ask" | "question" => Kind::Ask,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Info => "info",
            Kind::Progress => "progress",
            Kind::Done => "done",
            Kind::Stuck => "stuck",
            Kind::Attention => "attention",
            Kind::Ask => "ask",
        }
    }

    /// The card's heading: says who it is from, never looks like Windows.
    pub fn title(self) -> &'static str {
        match self {
            Kind::Info => "From your assistant",
            Kind::Progress => "Your assistant is working",
            Kind::Done => "Your assistant has finished",
            Kind::Stuck => "Your assistant needs your help",
            Kind::Attention => "Only you can do this",
            Kind::Ask => "Your assistant asks",
        }
    }

    /// Cards that stay until the person answers or closes them.
    pub fn stays(self) -> bool {
        matches!(
            self,
            Kind::Progress | Kind::Stuck | Kind::Attention | Kind::Ask
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub id: u64,
    pub kind: Kind,
    pub text: String,
    /// 0 to 100, for progress.
    pub percent: Option<u8>,
    /// Buttons for a question.
    pub options: Vec<String>,
    /// Play a chime.
    pub sound: bool,
    /// Read it aloud.
    pub speak: bool,
}

/// What the person did with a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Chose this option.
    Chose(String),
    /// Pressed Stop.
    Stop,
    /// Closed it.
    Dismissed,
}

pub(crate) struct Entry {
    pub notice: Notice,
    pub session: String,
    pub reply: Option<Reply>,
    /// When it was shown or last updated.
    pub at: std::time::Instant,
}

/// Notices sent and their replies.
#[derive(Default)]
pub(crate) struct Board {
    next: u64,
    pub entries: VecDeque<Entry>,
}

impl Board {
    pub fn add(&mut self, session: &str, mut notice: Notice, replacing: Option<u64>) -> Notice {
        notice.id = match replacing {
            Some(id) => id,
            None => {
                self.next += 1;
                self.next
            }
        };
        self.entries.retain(|e| e.notice.id != notice.id);
        self.entries.push_back(Entry {
            notice: notice.clone(),
            session: session.to_string(),
            reply: None,
            at: std::time::Instant::now(),
        });
        while self.entries.len() > KEPT {
            self.entries.pop_front();
        }
        notice
    }

    pub fn answer(&mut self, id: u64, reply: Reply) -> Option<&Entry> {
        let entry = self.entries.iter_mut().find(|e| e.notice.id == id)?;
        entry.reply.get_or_insert(reply);
        Some(entry)
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.notice.id == id)
    }

    /// The session's progress card that is still up, to update it in place.
    pub fn open_progress(&self, session: &str) -> Option<u64> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.session == session && e.notice.kind == Kind::Progress && e.reply.is_none())
            .map(|e| e.notice.id)
    }
}
