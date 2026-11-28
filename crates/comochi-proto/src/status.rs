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
