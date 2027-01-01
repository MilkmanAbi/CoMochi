//! `config.json`: the person's settings. Only they edit it; no client or agent
//! call can change what is in it.

use comochi_proto::Mode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Approval {
    /// Show a dialog the first time.
    Ask,
    /// Do not ask.
    #[default]
    Allow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Agents may use this computer at all. The main switch, on by default.
    pub agents: bool,
    /// Before an agent first uses an app. Allow by default.
    pub approval: Approval,
    /// Before a press that sends, deletes, pays or cannot be taken back,
    /// whichever tool an agent uses. Ask by default.
    pub confirm: Approval,
    /// File Explorer, Task Manager, Start and search may be driven, although
    /// they can start any program. On by default.
    pub launchers: bool,
    /// Shells, terminals and script hosts may be used. On by default.
    pub shells: bool,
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
    /// The separate desktop: the agent's own, apart from the person's screen,
    /// mouse and keyboard, so open by default.
    pub separate: SeparateSettings,
    /// The tray icon asks GitHub once a day whether a newer CoMochi is out.
    /// On by default; nothing is downloaded until the person chooses to update.
    pub updates: bool,
    /// How long marks stay after the agent that left them has gone. 0: until
    /// the person dismisses them with the stop shortcut.
    pub marks_seconds: u32,
}

/// What agents may do on the separate desktop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SeparateSettings {
    /// Before an agent first uses an app there. Allow by default.
    pub approval: Approval,
    /// File Explorer, Task Manager, Start and search may be driven there,
    /// although they can start any program. On by default.
    pub launchers: bool,
}

impl Default for SeparateSettings {
    fn default() -> Self {
        SeparateSettings {
            approval: Approval::Allow,
            launchers: true,
        }
    }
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
            agents: true,
            approval: Approval::Allow,
            confirm: Approval::Ask,
            launchers: true,
            shells: true,
            only: None,
            mode: Mode::Takeover,
            lock_mode: false,
            power_settings: Approval::Ask,
            audit: true,
            notify: NotifySettings::default(),
            separate: SeparateSettings::default(),
            updates: true,
            marks_seconds: 90,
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

    /// Changes one setting in the file (`notify.sound` is one inside another)
    /// and leaves the rest as the person wrote it. One set to its default is
    /// taken out, so that an older CoMochi, which refuses keys it does not know,
    /// can still use the file. A file that cannot be understood is left alone.
    pub fn change(path: &Path, name: &str, to: Value) -> Result<(), String> {
        Config::load(path)?;
        let mut all: Value = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| e.to_string())?,
            Err(_) => json!({}),
        };
        let usual = serde_json::to_value(Config::default()).map_err(|e| e.to_string())?;
        let pointer = format!("/{}", name.replace('.', "/"));
        let is_usual = usual.pointer(&pointer) == Some(&to);
        let (group, key) = name.split_once('.').map_or(("", name), |(g, k)| (g, k));
        let top = all.as_object_mut().ok_or("config.json is not an object")?;
        let place = if group.is_empty() {
            &mut *top
        } else {
            top.entry(group)
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| format!("{group} is not an object"))?
        };
        if is_usual {
            place.remove(key);
        } else {
            place.insert(key.into(), to);
        }
        if place.is_empty() && !group.is_empty() {
            top.remove(group);
        }
        // Nothing is saved that would stop every call.
        serde_json::from_value::<Config>(all.clone()).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        // Read on every call, so never seen half written.
        let new = path.with_extension("json.new");
        std::fs::write(&new, text + "\n")
            .and_then(|()| std::fs::rename(&new, path))
            .map_err(|e| format!("cannot save {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_setting_changes_and_the_rest_stays() {
        let dir = std::env::temp_dir().join(format!("comochi-change-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        let _ = std::fs::remove_file(&file);
        let raw =
            || -> Value { serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap() };
        Config::change(&file, "agents", json!(false)).unwrap();
        Config::change(&file, "notify.sound", json!(false)).unwrap();
        assert_eq!(raw(), json!({"agents": false, "notify": {"sound": false}}));
        assert!(!Config::load(&file).unwrap().agents);
        // Back to usual: nothing is left for an older CoMochi to refuse.
        Config::change(&file, "agents", json!(true)).unwrap();
        Config::change(&file, "notify.sound", json!(true)).unwrap();
        assert_eq!(raw(), json!({}));

        std::fs::write(&file, "\u{feff}{\"only\": [\"notepad\"]}").unwrap();
        Config::change(&file, "shells", json!(false)).unwrap();
        assert_eq!(raw(), json!({"only": ["notepad"], "shells": false}));
        for (name, bad) in [("shells", json!("maybe")), ("nonsense", json!(1))] {
            assert!(Config::change(&file, name, bad).is_err());
        }
        assert_eq!(raw(), json!({"only": ["notepad"], "shells": false}));
        std::fs::write(&file, "{ half").unwrap();
        assert!(Config::change(&file, "shells", json!(true)).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ half");
        std::fs::remove_dir_all(dir).unwrap();
    }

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
        // Open by default: no asking, launchers and shells allowed.
        assert_eq!(config.approval, Approval::Allow);
        assert!(config.launchers && config.shells);
        // The separate desktop is open unless the person says otherwise.
        assert_eq!(config.separate, SeparateSettings::default());
        assert_eq!(config.separate.approval, Approval::Allow);
        assert!(config.separate.launchers);
        std::fs::write(
            &file,
            "{\"separate\":{\"approval\":\"ask\",\"launchers\":false}}",
        )
        .unwrap();
        let config = Config::load(&file).unwrap();
        assert_eq!(config.separate.approval, Approval::Ask);
        assert!(!config.separate.launchers);

        for bad in ["{\"aproval\":\"ask\"}", "{\"approval\":\"sometimes\"}", "{"] {
            std::fs::write(&file, bad).unwrap();
            assert!(Config::load(&file).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
