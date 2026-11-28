//! Method names. The first six are offered to agents (MCP tools and command-line
//! subcommands); the rest are for CoMochi's own programs.

pub const APPS: &str = "apps";
pub const STATE: &str = "state";
pub const LOOK: &str = "look";
pub const ACT: &str = "act";
pub const MODE: &str = "mode";
pub const AWAKE: &str = "awake";
pub const ASSIST: &str = "assist";
pub const NOTIFY: &str = "notify";
pub const GUIDE: &str = "guide";

/// Introduces a session: which processes belong to the caller, and optionally
/// a narrower list of apps it may use.
pub const HELLO: &str = "hello";
/// Daemon, mode, keep-awake and separate-desktop status.
pub const STATUS: &str = "status";
/// Show, hide, end or prepare the separate desktop.
pub const DESKTOP: &str = "desktop";
/// Stop the daemon, releasing everything it holds.
pub const SHUTDOWN: &str = "shutdown";
/// Check that the daemon answers.
pub const PING: &str = "ping";

/// Methods an agent calls, in the order they are listed.
pub const AGENT: [&str; 9] = [APPS, STATE, LOOK, ACT, ASSIST, GUIDE, NOTIFY, MODE, AWAKE];
