//! Method names. The first ones are offered to agents (MCP tools and command-line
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

/// The same abilities in plain words, for small models and for people.
pub const DO: &str = "do";
pub const SCREEN: &str = "screen";
/// The app's own: a window as what it says, asks and lets one press.
pub const PAGE: &str = "page";

/// Introduces a session: which processes belong to the caller, and optionally
/// a narrower list of apps it may use.
pub const HELLO: &str = "hello";
/// Daemon, mode, keep-awake and separate-desktop status.
pub const STATUS: &str = "status";
/// Show, hide, end or prepare the separate desktop.
pub const DESKTOP: &str = "desktop";
/// The person's own tools. Never offered to agents.
pub const ACCESS: &str = "access";
/// What is going on, answered at once even while an agent keeps the engine busy.
pub const PULSE: &str = "pulse";
/// The session the person's own wishes run in.
pub const PERSON: &str = "person";
/// Stop the daemon, releasing everything it holds.
pub const SHUTDOWN: &str = "shutdown";
/// Check that the daemon answers.
pub const PING: &str = "ping";

/// What the small MCP profile offers instead of [`AGENT`].
pub const SIMPLE: [&str; 2] = [SCREEN, DO];

/// Methods an agent calls, in the order they are listed.
pub const AGENT: [&str; 9] = [APPS, STATE, LOOK, ACT, ASSIST, GUIDE, NOTIFY, MODE, AWAKE];
