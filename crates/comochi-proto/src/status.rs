//! `status` with `{"json": true}` answers with this, for programs that show it.

use crate::Mode;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub mode: Mode,
    /// Agents may not change the mode.
    pub locked: bool,
    /// The person pressed the stop key and has not let the agent continue.
    pub stopped: bool,
    /// Something is keeping the computer awake.
    pub awake: bool,
    /// The separate desktop is running or starting.
    pub separate_open: bool,
}

/// `pulse` answers with this: what the person might want to see at a glance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pulse {
    pub mode: Option<Mode>,
    /// An agent is using the computer, or was a moment ago.
    pub working: bool,
    pub stopped: bool,
    /// A question for the person is on screen.
    pub asking: bool,
    /// The microphone is open.
    pub listening: bool,
    /// The person's assistant is working on their question.
    pub thinking: bool,
    /// Goes up with each new `words`.
    pub told: u32,
    /// The last question put to the assistant, or its answer. Never what the
    /// other tools read out from a window.
    pub words: String,
}
