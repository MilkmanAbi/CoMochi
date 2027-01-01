//! Asking the person at the machine. A question is shown in a native dialog and
//! its answer never passes through the agent.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// May the agent use this app? `view_only` apps can only be read.
    App { app: String, view_only: bool },
    /// May power-plan settings be changed (and later put back) to stay awake?
    PowerSettings { detail: String },
    /// A press that cannot be taken back, wanted by a plain-words agent.
    Risky { app: String, what: String },
    /// The person pressed the stop key; may the agent act again?
    Resume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Yes, until this session or the daemon ends.
    Session,
    /// Yes, remember it.
    Always,
    Deny,
}

/// Shows a question and blocks until it is answered.
pub type Prompt = Arc<dyn Fn(&Question) -> Answer + Send + Sync>;

/// How long one call waits for the person before asking the agent to retry.
pub const ANSWER_WAIT: Duration = Duration::from_secs(20);

/// The same for a caller that comes back by itself and has other things to do.
const BRIEF: Duration = Duration::from_millis(50);

/// Questions in flight. A question outlives the call that raised it, so a retry
/// finds the same dialog instead of opening another.
pub struct Approvals {
    prompt: Prompt,
    pending: HashMap<String, Receiver<(Answer, Instant)>>,
    wait: Duration,
    /// Whether to come back at once instead of waiting for the answer.
    pub brief: bool,
}

impl Approvals {
    pub fn new(prompt: Prompt, wait: Duration) -> Self {
        Approvals {
            prompt,
            pending: HashMap::new(),
            wait,
            brief: false,
        }
    }

    /// `None` while the person has not answered. `key` identifies the question.
    pub fn ask(&mut self, key: &str, question: Question) -> Option<Answer> {
        // A yes to one press that nobody came back for goes stale: the screen
        // has moved on since.
        let lasts = self.wait * 3;
        let one_press = matches!(question, Question::Risky { .. });
        let mut held = self.pending.remove(key);
        match held.as_ref().map(Receiver::try_recv) {
            Some(Ok((answer, at))) if !one_press || at.elapsed() <= lasts => return Some(answer),
            Some(Ok(_)) => held = None,
            _ => {}
        }
        let receiver = held.unwrap_or_else(|| {
            let (send, receive) = mpsc::channel();
            let prompt = Arc::clone(&self.prompt);
            std::thread::spawn(move || {
                let answer = prompt(&question);
                let _ = send.send((answer, Instant::now()));
            });
            receive
        });
        let answer = match receiver.recv_timeout(if self.brief { BRIEF } else { self.wait }) {
            Ok((answer, _)) => Some(answer),
            // The dialog thread died: that is not a yes.
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Answer::Deny),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
        };
        if answer.is_none() {
            self.pending.insert(key.to_string(), receiver);
        }
        answer
    }

    /// True while any dialog is still open.
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }
}
