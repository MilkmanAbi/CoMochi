//! Tools for the person rather than for an agent: hearing a window, finding
//! and pressing things without a mouse or with one switch, and easier colours.
//! None of it needs a model, a network or an agent.
//!
//! This is the thinking part, with no operating system in it: what a key means,
//! which note stands for which control, what is said. The Windows backend
//! listens, reads, plays and presses.

pub mod alerts;
pub mod colour;
pub mod hear;
pub mod keys;
pub mod needs;
pub mod point;
pub mod sound;
pub mod words;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The person's own file. Separate from `config.json`, which is about agents;
/// nothing an agent can call through MCP changes either.
pub const FILE: &str = "access.json";

/// Everything the tools can do, each reachable by one key after the leader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Help,
    Where,
    Read,
    Sounds,
    Pointer,
    Ocr,
    Hints,
    Grid,
    Scan,
    Selection,
    Ask,
    Talk,
    Dictate,
    Assistant,
    SpeakFocus,
    SoundFocus,
    RingFocus,
    Crosshair,
    Dwell,
    Filter,
    Weaker,
    Stronger,
    DeepBlacks,
    Hush,
    Repeat,
    Slower,
    Faster,
    Changed,
    Resume,
    Captions,
    Alerts,
}

/// (command, usual key, what it does, as the help says it)
pub const COMMANDS: [(Command, char, &str); 31] = [
    (Command::Help, '?', "hear these keys"),
    (
        Command::Where,
        'w',
        "where am I: the window and the control in use",
    ),
    (Command::Read, 'r', "read the window aloud"),
    (Command::Sounds, 's', "hear the window's layout as notes"),
    (Command::Pointer, 'p', "say what is under the pointer"),
    (Command::Ocr, 'o', "read text in pictures"),
    (Command::Hints, 'h', "press a control by typing its letters"),
    (Command::Grid, 'g', "move the pointer with a grid"),
    (Command::Scan, 'x', "step through controls with one switch"),
    (Command::Selection, 'l', "read what is selected"),
    (Command::Ask, 'a', "type what you want done"),
    (Command::Talk, 'k', "say what you want done"),
    (Command::Dictate, 'm', "write by speaking"),
    (Command::Assistant, 'e', "talk to an AI assistant"),
    (
        Command::SpeakFocus,
        'f',
        "speak each control as it gets the focus, on or off",
    ),
    (
        Command::SoundFocus,
        'n',
        "play a note for each control as it gets the focus, on or off",
    ),
    (
        Command::RingFocus,
        'i',
        "draw a ring around the control in use, on or off",
    ),
    (
        Command::Crosshair,
        'c',
        "draw lines through the pointer, on or off",
    ),
    (
        Command::Dwell,
        'd',
        "click by holding the pointer still, on or off",
    ),
    (Command::Filter, 't', "next colour filter"),
    (Command::Weaker, '-', "weaker filter"),
    (Command::Stronger, '=', "stronger filter"),
    (Command::DeepBlacks, 'b', "deeper blacks, on or off"),
    (Command::Hush, 'q', "be quiet"),
    (Command::Repeat, 'v', "say that again"),
    (Command::Slower, ',', "slower voice"),
    (Command::Faster, '.', "faster voice"),
    (
        Command::Changed,
        'u',
        "what changed: what was just done, and how to undo it",
    ),
    (
        Command::Resume,
        'y',
        "where was I: what you were doing before a break",
    ),
    (
        Command::Captions,
        'j',
        "open Windows Live Captions, for any sound on the PC",
    ),
    (
        Command::Alerts,
        'z',
        "show a card when a program asks for you, on or off",
    ),
];

impl Command {
    pub fn about(self) -> &'static str {
        COMMANDS
            .iter()
            .find(|(c, ..)| *c == self)
            .map_or("", |(_, _, about)| about)
    }

    /// The word used for it in `access.json` and on the command line.
    pub fn word(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    pub fn named(word: &str) -> Option<Command> {
        let word = word.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        serde_json::from_value(serde_json::Value::String(word)).ok()
    }
}

/// Who answers spoken questions. An assistant reads windows through CoMochi like
/// any other agent, so none is used until the person chooses one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assistant {
    #[default]
    None,
    /// Claude Code, with the person's own account.
    Claude,
    /// OpenAI's Codex, with the person's own account.
    Codex,
    /// A model on this PC.
    Local,
    /// A service with a key. Which one is in `ai.json`.
    Online,
    /// Any program that reads a question and writes an answer, in `ai.json` too.
    Other,
}

/// What turns speech into writing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dictation {
    /// Windows' voice typing: far better, but it may use Microsoft's servers.
    #[default]
    Windows,
    /// The older recogniser that never leaves this PC.
    Offline,
}

/// The parts of the tools that can fail by themselves: a shortcut taken by
/// another program, a screen filter that is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Keys,
    Focus,
    Colours,
    Alerts,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Opens the command layer.
    pub leader: String,
    /// A key that starts scanning by itself, for someone with one switch.
    pub switch: Option<String>,
    /// Other keys for commands: `{"hints": "j"}`.
    pub keys: BTreeMap<Command, char>,
    pub speak_focus: bool,
    pub sound_focus: bool,
    pub ring_focus: bool,
    pub crosshair: bool,
    pub dwell: bool,
    /// How long the pointer rests before it clicks.
    pub dwell_ms: u32,
    /// How long scanning rests on each group.
    pub scan_ms: u32,
    pub filter: colour::Filter,
    /// 10 to 100.
    pub strength: u8,
    pub deep_blacks: bool,
    /// Voice speed, -10 to 10.
    pub speed: i32,
    /// Part of a voice's name, or empty for the usual one.
    pub voice: String,
    pub dictation: Dictation,
    pub assistant: Assistant,
    /// Show a card when another program flashes for attention.
    pub alerts: bool,
    /// How often an unanswered card is brought up again, in seconds.
    pub alert_every_s: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: false,
            // Not Caps Lock or Insert, which screen readers use, and not a
            // letter with Ctrl+Alt, which types a character on many keyboards.
            leader: "ctrl+alt+enter".into(),
            switch: None,
            keys: BTreeMap::new(),
            speak_focus: false,
            sound_focus: false,
            ring_focus: false,
            crosshair: false,
            dwell: false,
            dwell_ms: 1000,
            scan_ms: 1300,
            filter: colour::Filter::None,
            strength: 100,
            deep_blacks: false,
            speed: 0,
            voice: String::new(),
            dictation: Dictation::default(),
            assistant: Assistant::default(),
            alerts: false,
            alert_every_s: 60,
        }
    }
}

impl Settings {
    /// Missing means the defaults, all off.
    pub fn load(path: &Path) -> Result<Settings, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let mut read: Settings = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{} is not valid: {e}", path.display()))?;
        // Out of range is unusable, sometimes in ways that are hard to undo.
        read.dwell_ms = read.dwell_ms.clamp(300, 10_000);
        read.scan_ms = read.scan_ms.clamp(300, 10_000);
        read.strength = read.strength.clamp(10, 100);
        read.speed = read.speed.clamp(-10, 10);
        read.alert_every_s = read.alert_every_s.clamp(15, 600);
        Ok(read)
    }

    /// Written beside and moved into place, so a crash never leaves half.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let beside = path.with_extension("json.new");
        std::fs::write(&beside, text)
            .and_then(|()| std::fs::rename(&beside, path))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// Whether a change from `before` is for nothing if `part` does not work.
    /// Trouble with any other part is no reason to refuse the change.
    pub fn needs(&self, before: &Settings, part: Part) -> bool {
        let changed = |f: fn(&Settings) -> bool| f(self) && !f(before);
        match part {
            Part::Keys => {
                changed(|s| s.on) || self.leader != before.leader || self.switch != before.switch
            }
            Part::Focus => {
                changed(|s| s.speak_focus)
                    || changed(|s| s.sound_focus)
                    || changed(|s| s.ring_focus)
            }
            Part::Colours => {
                self.filter != before.filter
                    || self.strength != before.strength
                    || changed(|s| s.deep_blacks)
            }
            Part::Alerts => changed(|s| s.alerts),
        }
    }

    /// The keys, to be read on screen.
    pub fn list(&self) -> String {
        let mut lines: Vec<String> = self
            .bindings()
            .iter()
            .map(|(key, command)| {
                let about = command.about();
                let about = about.strip_suffix(", on or off").unwrap_or(about);
                format!("{}   {about}", key.to_uppercase())
            })
            .collect();
        lines.push("Esc   leave".into());
        lines.join("\n")
    }

    /// The key for each command, the person's choices first.
    pub fn bindings(&self) -> Vec<(char, Command)> {
        let mut found: Vec<(char, Command)> = self
            .keys
            .iter()
            .map(|(c, k)| (k.to_ascii_lowercase(), *c))
            .collect();
        for (command, key, _) in COMMANDS {
            let chosen = self.keys.contains_key(&command);
            if !chosen && !found.iter().any(|(k, _)| *k == key) {
                found.push((key, command));
            }
        }
        found
    }
}

/// A window's elements as the tools want them: flat, in reading order.
pub fn lines(root: &crate::Node) -> Vec<crate::render::Line> {
    let compact = crate::compact::compact(root, &crate::compact::Options::default());
    crate::render::lines(&compact, &mut crate::refs::RefTable::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_one_key_and_words() {
        let mut keys: Vec<char> = COMMANDS.iter().map(|c| c.1).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), COMMANDS.len(), "two commands share a key");
        for (command, _, about) in COMMANDS {
            assert!(!about.is_empty());
            assert_eq!(Command::named(&command.word()), Some(command));
        }
        assert_eq!(Command::named("speak-focus"), Some(Command::SpeakFocus));
    }

    #[test]
    fn chosen_keys_win_and_free_nobody_else_s() {
        let mut s = Settings::default();
        s.keys.insert(Command::Hints, 'W');
        let b = s.bindings();
        assert!(b.contains(&('w', Command::Hints)));
        assert!(!b.iter().any(|(_, c)| *c == Command::Where));
        assert_eq!(b.iter().filter(|(k, _)| *k == 'w').count(), 1);
    }

    #[test]
    fn trouble_in_one_part_does_not_refuse_the_others() {
        let before = Settings {
            filter: colour::Filter::Amber,
            ..Default::default()
        };
        let with = |f: fn(&mut Settings)| {
            let mut s = before.clone();
            f(&mut s);
            s
        };
        // Another program colours the screen: the keys still turn on.
        let on = with(|s| s.on = true);
        assert!(!on.needs(&before, Part::Colours) && on.needs(&before, Part::Keys));
        let speak = with(|s| s.speak_focus = true);
        assert!(!speak.needs(&before, Part::Colours) && speak.needs(&before, Part::Focus));
        let sepia = with(|s| s.filter = colour::Filter::Sepia);
        assert!(sepia.needs(&before, Part::Colours) && !sepia.needs(&before, Part::Keys));
        // Turning something off never fails.
        assert!(!before.needs(&on, Part::Keys));
    }

    #[test]
    fn settings_survive_saving_and_are_kept_usable() {
        let dir = std::env::temp_dir().join(format!("comochi-access-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        assert_eq!(Settings::load(&file), Ok(Settings::default()));
        let mut s = Settings {
            on: true,
            filter: colour::Filter::Amber,
            ..Default::default()
        };
        s.keys.insert(Command::Grid, 'm');
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), Ok(s));
        // A newer version's setting is no reason to lose the rest.
        std::fs::write(
            &file,
            r#"{"on": true, "dwell_ms": 1, "alert_every_s": 1, "from_later": 3}"#,
        )
        .unwrap();
        let s = Settings::load(&file).unwrap();
        assert!(s.on && s.dwell_ms == 300 && s.alert_every_s == 15 && !s.alerts);
        std::fs::write(&file, "{").unwrap();
        assert!(Settings::load(&file).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
