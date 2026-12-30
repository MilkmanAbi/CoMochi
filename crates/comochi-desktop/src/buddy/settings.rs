//! What the person chose for the mochi, in `buddy.json`.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE: &str = "buddy.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Stays above other windows.
    pub on_top: bool,
    /// The body's width, at 96 pixels an inch.
    pub width: u32,
    /// Where it sits on the screen, once it has been moved.
    pub place: Option<(i32, i32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: false,
            on_top: true,
            width: 120,
            place: None,
        }
    }
}

impl Settings {
    /// A file that cannot be read is the same as none.
    pub fn load(home: &Path) -> Settings {
        let mut settings: Settings = std::fs::read(home.join(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        settings.width = settings.width.clamp(48, 400);
        settings
    }

    pub fn save(&self, home: &Path) {
        let saved = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::from)
            .and_then(|bytes| std::fs::write(home.join(FILE), bytes));
        if let Err(e) = saved {
            eprintln!("buddy: cannot save {FILE}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_until_wanted_and_remembered() {
        let home = std::env::temp_dir().join(format!("comochi-buddy-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        assert!(!Settings::load(&home).on);
        let chosen = Settings {
            on: true,
            on_top: false,
            width: 180,
            place: Some((-300, 40)),
        };
        chosen.save(&home);
        assert_eq!(Settings::load(&home), chosen);
        std::fs::write(home.join(FILE), r#"{"on": true, "width": 9000}"#).unwrap();
        assert_eq!(Settings::load(&home).width, 400);
        std::fs::write(home.join(FILE), "nonsense").unwrap();
        assert_eq!(Settings::load(&home), Settings::default());
        std::fs::remove_dir_all(home).unwrap();
    }
}
