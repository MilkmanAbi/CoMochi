//! Where CoMochi keeps its files: one folder per user.

use std::path::PathBuf;

/// Overrides the data folder, mainly so tests stay apart from real use. A
/// daemon with a different folder also listens on a different pipe.
pub const HOME_ENV: &str = "COMOCHI_HOME";

/// The data folder, `%LOCALAPPDATA%\CoMochi` unless overridden.
pub fn home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(HOME_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    default_home()
}

/// The everyday data folder, `%LOCALAPPDATA%\CoMochi`, whatever the override.
pub fn default_home() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("CoMochi"))
}

pub const CONFIG_FILE: &str = "config.json";
pub const POLICY_FILE: &str = "policy.json";
pub const AUDIT_FILE: &str = "audit.jsonl";
pub const POWER_JOURNAL_FILE: &str = "power-journal.json";
pub const LOG_DIR: &str = "logs";
