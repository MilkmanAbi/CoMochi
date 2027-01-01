//! First-time setup: from what someone finds hard to the settings that help.
//! Nothing here switches anything on; it only says what would be.

use super::{Command, Settings};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    See,
    Hear,
    Move,
    Read,
    Remember,
}

/// One `access set`, and what it means in plain words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub name: &'static str,
    pub value: &'static str,
    pub says: &'static str,
    /// Kept or removed together with this other setting.
    pub part_of: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Plan {
    /// Turned on unless the person removes them.
    pub changes: Vec<Change>,
    /// Only if the person asks for them.
    pub offers: Vec<Change>,
    /// Things to know that need nothing switched on.
    pub tips: Vec<String>,
}

const ON: Change = Change {
    name: "on",
    value: "on",
    says: "Access tools: one shortcut, then one key, to hear, see and use windows your way. \
           The other settings here work only while this is on.",
    part_of: None,
};

const fn change(name: &'static str, value: &'static str, says: &'static str) -> Change {
    Change {
        name,
        value,
        says,
        part_of: None,
    }
}

/// What helps with these needs. `now` gives the person's own shortcut and keys.
/// With a screen reader running, CoMochi does not speak over it.
pub fn plan(needs: &[Need], screen_reader: bool, now: &Settings) -> Plan {
    let has = |need| needs.contains(&need);
    let mut plan = Plan::default();
    if needs.is_empty() {
        return plan;
    }
    plan.changes.push(ON);
    let leader = shortcut(&now.leader);
    let key = |command| {
        now.bindings()
            .into_iter()
            .find(|(_, c)| *c == command)
            .map(|(k, _)| k.to_uppercase().to_string())
    };
    // A command whose key the person gave to something else is still in the list.
    let press = |command, does: &str| match key(command) {
        Some(key) => format!("Press {leader}, then {key}: {does}"),
        None => format!("Press {leader} to find the key: {does}"),
    };

    if has(Need::See) {
        plan.changes.push(change(
            "ring_focus",
            "on",
            "A ring is drawn around the control you are using.",
        ));
        if screen_reader {
            plan.tips.push(
                "Your screen reader is running, so CoMochi leaves speaking each control to it."
                    .into(),
            );
        } else {
            plan.changes.push(change(
                "speak_focus",
                "on",
                "Each control is spoken as you reach it.",
            ));
        }
        plan.changes.push(change(
            "crosshair",
            "on",
            "Lines through the pointer show where it is.",
        ));
    }
    if has(Need::Hear) {
        plan.changes.push(change(
            "alerts",
            "on",
            "When a program flashes for your attention, a card says which one, and stays until \
             you answer.",
        ));
        plan.tips.push(press(
            Command::Captions,
            "Windows' own Live Captions, which write out any speech the PC plays.",
        ));
        plan.tips.push(
            "A program that only makes a sound, without flashing, still gets no card.".into(),
        );
    }
    if has(Need::Move) {
        plan.changes.push(change(
            "scan_ms",
            "1800",
            "Stepping through controls with one switch waits longer on each, 1.8 seconds.",
        ));
        plan.changes.push(change(
            "dwell_ms",
            "1500",
            "If you use clicking by holding still, it waits 1.5 seconds first.",
        ));
        // Never on unasked: it presses things by itself.
        plan.offers.push(change(
            "dwell",
            "on",
            "Click by holding the pointer still. Careful: it then clicks by itself wherever \
             the pointer rests.",
        ));
        plan.tips.push(press(
            Command::Hints,
            "letters appear on every control. Type them to press it.",
        ));
        plan.tips.push(press(
            Command::Grid,
            "a grid to move the pointer with the keyboard.",
        ));
        plan.tips.push(press(
            Command::Scan,
            "controls light up in turn. One key or switch picks the lit one.",
        ));
        if let Some(switch) = &now.switch {
            plan.tips.push(format!(
                "Your switch key {} starts that by itself.",
                shortcut(switch)
            ));
        }
    }
    if has(Need::Read) {
        // The yellow tint this weak is a cream page. Strength goes first, so the
        // screen is never fully yellow even for a moment.
        plan.changes.push(Change {
            part_of: Some("filter"),
            ..change("strength", "30", "The tint is gentle, at 30 out of 100.")
        });
        plan.changes.push(change(
            "filter",
            "yellow",
            "The screen gets a cream tint, in place of any colour filter you have.",
        ));
        plan.changes
            .push(change("speed", "-2", "CoMochi's voice speaks more slowly."));
        plan.tips
            .push(press(Command::Read, "the window is read aloud."));
    }
    if has(Need::Remember) {
        plan.tips.push(press(
            Command::Resume,
            "\"Where was I?\" says what you were doing before a break.",
        ));
        plan.tips.push(press(
            Command::Changed,
            "\"What changed?\" says what was just done and how to undo it.",
        ));
    }
    plan
}

/// `ctrl+alt+enter` as it is written on keys.
fn shortcut(keys: &str) -> String {
    keys.split('+')
        .map(|k| {
            let mut letters = k.chars();
            letters.next().map_or(String::new(), |first| {
                first.to_uppercase().collect::<String>() + letters.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(plan: &Plan) -> Vec<(&str, &str)> {
        plan.changes.iter().map(|c| (c.name, c.value)).collect()
    }

    fn of(needs: &[Need]) -> Plan {
        plan(needs, false, &Settings::default())
    }

    #[test]
    fn nothing_hard_changes_nothing() {
        assert_eq!(of(&[]), Plan::default());
    }

    #[test]
    fn each_need_has_its_settings() {
        let on = ("on", "on");
        assert_eq!(
            set(&of(&[Need::See])),
            [
                on,
                ("ring_focus", "on"),
                ("speak_focus", "on"),
                ("crosshair", "on")
            ]
        );
        assert_eq!(set(&of(&[Need::Hear])), [on, ("alerts", "on")]);
        assert_eq!(
            set(&of(&[Need::Move])),
            [on, ("scan_ms", "1800"), ("dwell_ms", "1500")]
        );
        assert_eq!(
            set(&of(&[Need::Read])),
            [
                on,
                ("strength", "30"),
                ("filter", "yellow"),
                ("speed", "-2")
            ]
        );
        assert_eq!(set(&of(&[Need::Remember])), [on]);
        assert_eq!(of(&[Need::Remember]).tips.len(), 2);
    }

    #[test]
    fn several_needs_add_up_with_on_once_and_first() {
        let all = of(&[
            Need::Remember,
            Need::Read,
            Need::Move,
            Need::Hear,
            Need::See,
        ]);
        let names: Vec<_> = all.changes.iter().map(|c| c.name).collect();
        assert_eq!(names[0], "on");
        assert_eq!(names.len(), 10);
        let mut once = names.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), names.len());
        assert!(all.changes.iter().all(|c| !c.says.is_empty()));
    }

    #[test]
    fn dwell_clicking_is_only_offered() {
        let moving = of(&[Need::Move]);
        assert!(moving.changes.iter().all(|c| c.name != "dwell"));
        assert_eq!(moving.offers[0].name, "dwell");
        assert!(of(&[Need::See]).offers.is_empty());
    }

    #[test]
    fn a_screen_reader_is_not_spoken_over() {
        let plan = plan(&[Need::See], true, &Settings::default());
        assert!(plan.changes.iter().all(|c| c.name != "speak_focus"));
        assert!(plan.tips[0].contains("screen reader"));
    }

    #[test]
    fn tips_use_the_person_s_own_keys() {
        let mut now = Settings {
            leader: "ctrl+shift+f9".into(),
            switch: Some("f8".into()),
            ..Default::default()
        };
        now.keys.insert(Command::Hints, 'j');
        let tips = plan(&[Need::Move], false, &now).tips;
        assert!(
            tips[0].starts_with("Press Ctrl+Shift+F9, then J:"),
            "{}",
            tips[0]
        );
        assert!(tips.last().unwrap().contains("F8"));
    }
}
