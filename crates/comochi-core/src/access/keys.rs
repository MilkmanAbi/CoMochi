//! The command layer: after the leader key, the next keys are for the tools and
//! not for the app. This decides what each means; it never sees a key otherwise.

use super::Command;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Escape,
    Enter,
    Space,
    Back,
    Left,
    Right,
    Up,
    Down,
    /// Anything else: swallowed, and it means nothing.
    Other,
}

/// What the keys are for now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The app gets them.
    Off,
    /// One command.
    Command,
    /// Letters of a control's label.
    Hints {
        labels: Vec<String>,
        typed: String,
    },
    Grid,
    Scan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meaning {
    Nothing,
    Run(Command),
    /// Not a key for anything: worth a sound.
    Unknown,
    /// Labels beginning with what was typed are still possible.
    Narrowed(String),
    /// This label, and whether to open its menu instead of pressing it.
    Hint(usize),
    Part(char),
    Nudge(i32, i32),
    PartBack,
    /// Click where the grid points.
    Click,
    RightClick,
    DoubleClick,
    Switch,
    Leave,
}

impl Layer {
    /// Without a key for this long, the app gets its keyboard back: nobody is
    /// left with keys that do nothing.
    pub fn patience(&self) -> Option<Duration> {
        match self {
            Layer::Off => None,
            Layer::Command => Some(Duration::from_secs(12)),
            // Scanning ends by itself.
            Layer::Hints { .. } | Layer::Grid | Layer::Scan => Some(Duration::from_secs(90)),
        }
    }

    pub fn key(&mut self, key: Key, bindings: &[(char, Command)]) -> Meaning {
        if key == Key::Escape && *self != Layer::Off {
            *self = Layer::Off;
            return Meaning::Leave;
        }
        match self {
            Layer::Off => Meaning::Nothing,
            Layer::Command => {
                let command = match key {
                    Key::Char(c) => bindings
                        .iter()
                        .find(|(k, _)| *k == c.to_ascii_lowercase())
                        // Question mark without Shift, wherever it is.
                        .or_else(|| bindings.iter().find(|(k, _)| c == '/' && *k == '?'))
                        .map(|(_, c)| *c),
                    _ => None,
                };
                match command {
                    Some(command) => {
                        // Those with keys of their own set their layer after.
                        *self = Layer::Off;
                        Meaning::Run(command)
                    }
                    None => Meaning::Unknown,
                }
            }
            Layer::Hints { labels, typed } => match key {
                Key::Char(c) => {
                    let mut longer = typed.clone();
                    longer.push(c.to_ascii_lowercase());
                    if let Some(at) = labels.iter().position(|l| *l == longer) {
                        *self = Layer::Off;
                        return Meaning::Hint(at);
                    }
                    if !labels.iter().any(|l| l.starts_with(&longer)) {
                        return Meaning::Unknown;
                    }
                    *typed = longer.clone();
                    Meaning::Narrowed(longer)
                }
                Key::Back => {
                    typed.pop();
                    Meaning::Narrowed(typed.clone())
                }
                _ => Meaning::Unknown,
            },
            Layer::Grid => match key {
                Key::Char('r') => Meaning::RightClick,
                Key::Char('f') => Meaning::DoubleClick,
                Key::Char(c) => Meaning::Part(c.to_ascii_lowercase()),
                Key::Enter | Key::Space => Meaning::Click,
                Key::Back => Meaning::PartBack,
                Key::Left => Meaning::Nudge(-1, 0),
                Key::Right => Meaning::Nudge(1, 0),
                Key::Up => Meaning::Nudge(0, -1),
                Key::Down => Meaning::Nudge(0, 1),
                _ => Meaning::Unknown,
            },
            // Switches come as all sorts of keys, so any is the switch.
            Layer::Scan => Meaning::Switch,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::Settings;

    #[test]
    fn one_key_after_the_leader_then_the_app_has_the_keyboard_again() {
        let keys = Settings::default().bindings();
        let mut layer = Layer::Command;
        assert_eq!(
            layer.key(Key::Char('S'), &keys),
            Meaning::Run(Command::Sounds)
        );
        assert_eq!(layer, Layer::Off);
        assert_eq!(layer.key(Key::Char('s'), &keys), Meaning::Nothing);

        let mut layer = Layer::Command;
        assert_eq!(layer.key(Key::Char('5'), &keys), Meaning::Unknown);
        assert_eq!(
            layer.key(Key::Char('/'), &keys),
            Meaning::Run(Command::Help)
        );
    }

    #[test]
    fn escape_always_leaves_and_every_layer_gives_up_in_the_end() {
        let hints = Layer::Hints {
            labels: vec!["a".into()],
            typed: String::new(),
        };
        for mut layer in [Layer::Command, hints, Layer::Grid, Layer::Scan] {
            assert!(layer.patience().is_some());
            assert_eq!(layer.key(Key::Escape, &[]), Meaning::Leave);
            assert_eq!(layer, Layer::Off);
        }
    }

    #[test]
    fn hints_take_two_letters_and_forgive_slips() {
        let mut layer = Layer::Hints {
            labels: vec!["aa".into(), "as".into(), "sa".into()],
            typed: String::new(),
        };
        assert_eq!(layer.key(Key::Char('q'), &[]), Meaning::Unknown);
        assert_eq!(
            layer.key(Key::Char('s'), &[]),
            Meaning::Narrowed("s".into())
        );
        assert_eq!(layer.key(Key::Back, &[]), Meaning::Narrowed(String::new()));
        layer.key(Key::Char('A'), &[]);
        assert_eq!(layer.key(Key::Char('s'), &[]), Meaning::Hint(1));
        assert_eq!(layer, Layer::Off);
    }
}
