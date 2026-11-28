//! `config.json`: the person's settings. Only they edit it; no client or agent
//! call can change what is in it.

use comochi_proto::Mode;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Approval {
    /// Show a dialog the first time.
    #[default]
    Ask,
    /// Do not ask.
    Allow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Before an agent first uses an app.
    pub approval: Approval,
    /// If set, no other app exists as far as agents are concerned.
    pub only: Option<Vec<String>>,
    /// Mode when the daemon starts.
    pub mode: Mode,
    /// Agents may not change the mode.
    pub lock_mode: bool,
    /// Before power-plan settings are changed to stay awake.
    pub power_settings: Approval,
    /// Keep `audit.jsonl`.
    pub audit: bool,
    pub notify: NotifySettings,
}

/// How messages to the person are delivered.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotifySettings {
    /// A chime with each message.
    pub sound: bool,
    /// Read each message aloud (or through the screen reader).
    pub speak: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        NotifySettings {
            sound: true,
            speak: false,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            approval: Approval::Ask,
            only: None,
            mode: Mode::Takeover,
            lock_mode: false,
            power_settings: Approval::Ask,
            audit: true,
            notify: NotifySettings::default(),
        }
    }
}

impl Config {
    /// A missing file means the defaults. A file that cannot be understood is an
    /// error: silently ignoring it could drop a restriction the person set.
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        // Editors on Windows may add a byte order mark.
        serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{} is not valid: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_means_defaults_and_mistakes_are_not_ignored() {
        let dir = std::env::temp_dir().join(format!("comochi-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let _ = std::fs::remove_file(&file);
        assert_eq!(Config::load(&file), Ok(Config::default()));

        std::fs::write(
            &file,
            "\u{feff}{\"mode\":\"background\",\"lock_mode\":true}",
        )
        .unwrap();
        let config = Config::load(&file).unwrap();
        assert_eq!(config.mode, Mode::Background);
        assert!(config.lock_mode);
        assert_eq!(config.approval, Approval::Ask);

        for bad in ["{\"aproval\":\"ask\"}", "{\"approval\":\"sometimes\"}", "{"] {
            std::fs::write(&file, bad).unwrap();
            assert!(Config::load(&file).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
