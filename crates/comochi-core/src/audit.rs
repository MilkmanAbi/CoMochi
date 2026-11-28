//! A record of what was done to what. Never the text typed or anything shown on
//! screen.

use serde::Serialize;
use std::io::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Beyond this the log is moved aside and started again.
const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Serialize)]
pub struct Entry<'a> {
    /// Seconds since 1970, filled in by [`record`].
    #[serde(rename = "t")]
    pub time: u64,
    pub session: &'a str,
    pub mode: &'a str,
    pub app: &'a str,
    pub op: &'a str,
    #[serde(rename = "ref")]
    pub r: Option<u32>,
    /// The route used, or why it was refused.
    pub rung: &'a str,
    pub ok: bool,
}

pub fn record(path: &Path, mut entry: Entry<'_>) {
    entry.time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Err(e) = append(path, &entry) {
        eprintln!("comochi: audit log: {e}");
    }
}

fn append(path: &Path, entry: &Entry<'_>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LIMIT) {
        std::fs::rename(path, path.with_extension("old.jsonl"))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{}", serde_json::to_string(entry)?)
}
