use serde::{Deserialize, Serialize};

/// How the computer is shared between the agent and the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The agent uses the screen, mouse and keyboard. The person may interfere.
    #[default]
    Takeover,
    /// The agent uses the screen and the person has agreed not to touch it.
    /// Touching pauses the agent.
    HandsOff,
    /// The agent works without taking focus or the pointer while the person
    /// works on something else.
    Background,
    /// The agent has a desktop of its own, with its own mouse and keyboard.
    Separate,
}

impl Mode {
    pub const ALL: [Mode; 4] = [
        Mode::Takeover,
        Mode::HandsOff,
        Mode::Background,
        Mode::Separate,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Takeover => "takeover",
            Mode::HandsOff => "handsoff",
            Mode::Background => "background",
            Mode::Separate => "separate",
        }
    }

    /// Accepts the canonical names and common spellings.
    pub fn parse(text: &str) -> Option<Mode> {
        let key: String = text
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        match key.as_str() {
            "takeover" | "foreground" => Some(Mode::Takeover),
            "handsoff" => Some(Mode::HandsOff),
            "background" | "bg" | "sidebyside" => Some(Mode::Background),
            "separate" | "separatedesktop" | "isolated" => Some(Mode::Separate),
            _ => None,
        }
    }

    /// One line telling an agent what the mode means for it and the person.
    pub fn describe(self) -> &'static str {
        match self {
            Mode::Takeover => {
                "takeover: you use the screen, mouse and keyboard; the user may interfere. Esc stops you."
            }
            Mode::HandsOff => {
                "handsoff: you use the screen; the user will not touch it. Their input pauses you; Esc stops you."
            }
            Mode::Background => {
                "background: you never take focus or the pointer; the user keeps working. Some actions are refused."
            }
            Mode::Separate => {
                "separate: you work in your own desktop with its own mouse and keyboard; the user can watch."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_back_and_spellings_are_forgiven() {
        for mode in Mode::ALL {
            assert_eq!(Mode::parse(mode.name()), Some(mode));
            assert_eq!(
                serde_json::to_string(&mode).unwrap(),
                format!("\"{}\"", mode.name())
            );
        }
        assert_eq!(Mode::parse("Hands-Off"), Some(Mode::HandsOff));
        assert_eq!(Mode::parse("side by side"), Some(Mode::Background));
        assert_eq!(Mode::parse("turbo"), None);
    }
}
