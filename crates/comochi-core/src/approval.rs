//! Asking the person at the machine. A question is shown in a native dialog and
//! its answer never passes through the agent.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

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

/// Questions in flight. A question outlives the call that raised it, so a retry
/// finds the same dialog instead of opening another.
pub struct Approvals {
    prompt: Prompt,
    pending: HashMap<String, Receiver<Answer>>,
    wait: Duration,
}

impl Approvals {
    pub fn new(prompt: Prompt, wait: Duration) -> Self {
        Approvals {
            prompt,
            pending: HashMap::new(),
            wait,
        }
    }

    /// `None` while the person has not answered. `key` identifies the question.
    pub fn ask(&mut self, key: &str, question: Question) -> Option<Answer> {
        let receiver = self.pending.remove(key).unwrap_or_else(|| {
            let (send, receive) = mpsc::channel();
            let prompt = Arc::clone(&self.prompt);
            std::thread::spawn(move || {
                let _ = send.send(prompt(&question));
            });
            receive
        });
        let answer = match receiver.try_recv() {
            Ok(answer) => Some(answer),
            // The dialog thread died: that is not a yes.
            Err(TryRecvError::Disconnected) => Some(Answer::Deny),
            Err(TryRecvError::Empty) => match receiver.recv_timeout(self.wait) {
                Ok(answer) => Some(answer),
                Err(mpsc::RecvTimeoutError::Disconnected) => Some(Answer::Deny),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
            },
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
