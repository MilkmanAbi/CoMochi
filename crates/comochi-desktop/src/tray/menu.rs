//! The tray menu: what it offers, and which call each choice makes.

use crate::app::Tab;
use crate::buddy;
use comochi_core::access::{colour::Filter, Assistant, Command, Settings};
use comochi_proto::{method, Mode, Status};
use serde_json::{json, Value};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow, TrackPopupMenu,
    HMENU, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Opens the app.
    App(Tab),
    Mode(Mode),
    Continue,
    AwakeOff,
    /// Minutes; `None` until turned off.
    Awake(Option<u64>),
    AwakeScreen,
    DesktopShow,
    DesktopHide,
    DesktopEnd,
    /// One of the person's own tools.
    Tool(Command),
    ToolsOn(bool),
    /// Shows or hides the mochi on the desktop.
    Buddy(bool),
    BuddyOnTop(bool),
    BuddySize(u32),
    Assistant(Assistant),
    OpenFolder,
    /// Install the newer version a check found.
    Update,
    CheckUpdates,
    StopDaemon,
    Exit,
}

impl Choice {
    /// The call this choice makes, if it is one.
    pub fn call(self) -> Option<(&'static str, Value)> {
        let desktop = |command: &str| Some((method::DESKTOP, json!({ "command": command })));
        match self {
            Choice::Mode(mode) => Some((method::MODE, json!({ "set": mode }))),
            // Setting a mode again asks to resume.
            Choice::Continue => None,
            Choice::AwakeOff => Some((method::AWAKE, json!({"on": false, "all": true}))),
            Choice::Awake(None) => Some((method::AWAKE, json!({"on": true}))),
            Choice::Awake(Some(minutes)) => {
                Some((method::AWAKE, json!({"on": true, "minutes": minutes})))
            }
            Choice::AwakeScreen => Some((method::AWAKE, json!({"on": true, "display": true}))),
            Choice::DesktopShow => desktop("show"),
            Choice::DesktopHide => desktop("hide"),
            Choice::DesktopEnd => desktop("close"),
            Choice::Tool(command) => Some((method::ACCESS, json!({ "run": command.word() }))),
            Choice::ToolsOn(on) => Some((
                method::ACCESS,
                json!({"set": "on", "to": if on { "on" } else { "off" }}),
            )),
            Choice::StopDaemon => Some((method::SHUTDOWN, json!({}))),
            Choice::Assistant(which) => {
                Some((method::ACCESS, json!({"set": "assistant", "to": which})))
            }
            Choice::App(_)
            | Choice::Buddy(_)
            | Choice::BuddyOnTop(_)
            | Choice::BuddySize(_)
            | Choice::OpenFolder
            | Choice::Update
            | Choice::CheckUpdates
            | Choice::Exit => None,
        }
    }
}

struct Builder {
    /// Menu ids are positions in this list, starting at 1.
    choices: Vec<Choice>,
}

impl Builder {
    fn item(&mut self, menu: HMENU, text: &str, choice: Choice, checked: bool, enabled: bool) {
        self.choices.push(choice);
        let mut flags = MF_STRING;
        if checked {
            flags |= MF_CHECKED;
        }
        if !enabled {
            flags |= MF_GRAYED;
        }
        unsafe {
            let _ = AppendMenuW(menu, flags, self.choices.len(), &HSTRING::from(text));
        }
    }

    fn submenu(&mut self, menu: HMENU, text: &str, fill: impl FnOnce(&mut Self, HMENU)) {
        let Ok(child) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        fill(self, child);
        unsafe {
            let _ = AppendMenuW(menu, MF_POPUP, child.0 as usize, &HSTRING::from(text));
        }
    }
}

fn separator(menu: HMENU) {
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
}

fn heading(menu: HMENU, text: &str) {
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(text));
    }
}

fn tools(b: &mut Builder, menu: HMENU, s: &Settings) {
    b.item(menu, "On", Choice::ToolsOn(!s.on), s.on, true);
    heading(menu, &format!("Then press {} and a key", s.leader));
    let bindings = s.bindings();
    let mut entry = |command: Command, checked: bool| {
        let key = bindings.iter().find(|(_, c)| *c == command);
        let key = key.map_or(String::new(), |(k, _)| format!("\t{}", k.to_uppercase()));
        // A menu names things; "on or off" is what its tick says.
        let about = command.about();
        let about = about.strip_suffix(", on or off").unwrap_or(about);
        let mut letters = about.chars();
        let text = letters
            .next()
            .map(|c| c.to_uppercase().chain(letters).collect::<String>())
            .unwrap_or_default();
        b.item(
            menu,
            &format!("{text}{key}"),
            Choice::Tool(command),
            checked,
            s.on,
        );
    };
    entry(Command::Help, false);
    for (command, on) in [
        (Command::SpeakFocus, s.speak_focus),
        (Command::SoundFocus, s.sound_focus),
        (Command::RingFocus, s.ring_focus),
        (Command::Crosshair, s.crosshair),
        (Command::Dwell, s.dwell),
        (Command::DeepBlacks, s.deep_blacks),
        (Command::Filter, s.filter != Filter::None),
    ] {
        entry(command, on);
    }
}

fn fill(
    builder: &mut Builder,
    menu: HMENU,
    status: Option<&Status>,
    newer: Option<&str>,
    settings: &Settings,
) {
    builder.item(
        menu,
        "Open CoMochi",
        Choice::App(Tab::Controls),
        false,
        true,
    );
    match status {
        None => heading(menu, "CoMochi is not running"),
        Some(status) => {
            let stopped = if status.stopped { " (stopped)" } else { "" };
            heading(menu, &format!("CoMochi: {}{stopped}", status.mode.name()));
            if status.stopped {
                builder.item(
                    menu,
                    "Let the agent continue",
                    Choice::Continue,
                    false,
                    true,
                );
            }
            separator(menu);
            builder.submenu(menu, "Mode", |b, menu| {
                for (mode, label) in [
                    (Mode::Takeover, "Takeover (default)"),
                    (Mode::HandsOff, "Hands-off"),
                    (Mode::Background, "Background"),
                    (Mode::Separate, "Separate desktop"),
                ] {
                    b.item(
                        menu,
                        label,
                        Choice::Mode(mode),
                        status.mode == mode,
                        !status.locked || status.mode == mode,
                    );
                }
            });
            builder.submenu(menu, "Keep awake", |b, menu| {
                b.item(menu, "Off", Choice::AwakeOff, !status.awake, true);
                separator(menu);
                b.item(menu, "For 1 hour", Choice::Awake(Some(60)), false, true);
                b.item(menu, "For 4 hours", Choice::Awake(Some(240)), false, true);
                b.item(menu, "Until turned off", Choice::Awake(None), false, true);
                b.item(menu, "With the screen on", Choice::AwakeScreen, false, true);
            });
            builder.submenu(menu, "Separate desktop", |b, menu| {
                let open = status.separate_open;
                b.item(menu, "Show", Choice::DesktopShow, false, open);
                b.item(menu, "Hide", Choice::DesktopHide, false, open);
                b.item(menu, "End it", Choice::DesktopEnd, false, open);
            });
        }
    }
    // The person's tools work whether or not an agent ever comes.
    builder.submenu(menu, "Access tools", |b, menu| tools(b, menu, settings));
    let shown = buddy::is_shown();
    builder.item(
        menu,
        "Mochi on the desktop",
        Choice::Buddy(!shown),
        shown,
        true,
    );
    separator(menu);
    match newer {
        Some(version) => builder.item(
            menu,
            &format!("Update to CoMochi {version}"),
            Choice::Update,
            false,
            true,
        ),
        None => builder.item(menu, "Check for updates", Choice::CheckUpdates, false, true),
    }
    builder.item(
        menu,
        "Open settings folder",
        Choice::OpenFolder,
        false,
        true,
    );
    builder.item(
        menu,
        "Stop CoMochi",
        Choice::StopDaemon,
        false,
        status.is_some(),
    );
    builder.item(menu, "Close this icon", Choice::Exit, false, true);
}

/// Shows the menu at the pointer and returns what was chosen.
pub fn show(
    owner: HWND,
    status: Option<&Status>,
    newer: Option<&str>,
    settings: &Settings,
) -> Option<Choice> {
    pop_up(owner, |builder, menu| {
        fill(builder, menu, status, newer, settings);
    })
}

/// What the mochi on the desktop offers: the tools that need no typing, and how
/// it looks.
fn fill_buddy(
    b: &mut Builder,
    menu: HMENU,
    stopped: bool,
    on_top: bool,
    width: u32,
    settings: &Settings,
) {
    if stopped {
        b.item(
            menu,
            "Let the agent continue",
            Choice::Continue,
            false,
            true,
        );
        separator(menu);
    }
    b.item(menu, "Chat", Choice::App(Tab::Chat), false, true);
    let bindings = settings.bindings();
    let mut tool = |text: &str, command: Command, enabled: bool| {
        let key = bindings.iter().find(|(_, c)| *c == command);
        let key = key.map_or(String::new(), |(k, _)| format!("\t{}", k.to_uppercase()));
        let text = format!("{text}{key}");
        b.item(menu, &text, Choice::Tool(command), false, enabled);
    };
    let chosen = settings.assistant != Assistant::None;
    tool("Talk to the assistant", Command::Assistant, chosen);
    tool("Say what to do", Command::Talk, true);
    tool("Type what to do", Command::Ask, true);
    tool("Write by speaking", Command::Dictate, true);
    tool("Read the window aloud", Command::Read, true);
    tool("Read what is selected", Command::Selection, true);
    tool("Be quiet", Command::Hush, true);
    separator(menu);
    b.submenu(menu, "Assistant", |b, menu| {
        for (text, which) in buddy::assistants() {
            let now = settings.assistant == which;
            b.item(menu, text, Choice::Assistant(which), now, true);
        }
    });
    b.submenu(menu, "Size", |b, menu| {
        for (text, size) in buddy::SIZES {
            b.item(menu, text, Choice::BuddySize(size), size == width, true);
        }
    });
    b.item(
        menu,
        "Always on top",
        Choice::BuddyOnTop(!on_top),
        on_top,
        true,
    );
    b.item(menu, "Hide", Choice::Buddy(false), false, true);
}

pub fn show_buddy(
    owner: HWND,
    stopped: bool,
    on_top: bool,
    width: u32,
    settings: &Settings,
) -> Option<Choice> {
    pop_up(owner, |builder, menu| {
        fill_buddy(builder, menu, stopped, on_top, width, settings);
    })
}

fn pop_up(owner: HWND, fill: impl FnOnce(&mut Builder, HMENU)) -> Option<Choice> {
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    let mut builder = Builder {
        choices: Vec::new(),
    };
    fill(&mut builder, menu);
    let mut at = POINT::default();
    let picked = unsafe {
        let _ = GetCursorPos(&mut at);
        // Without this the menu does not close when clicking elsewhere.
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        picked.0 as usize
    };
    picked
        .checked_sub(1)
        .and_then(|i| builder.choices.get(i).copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetMenuState, MF_BYPOSITION};

    fn offered(status: Option<&Status>, newer: Option<&str>) -> Vec<Choice> {
        let menu = unsafe { CreatePopupMenu() }.expect("a menu");
        let mut builder = Builder {
            choices: Vec::new(),
        };
        fill(&mut builder, menu, status, newer, &Settings::default());
        unsafe {
            let _ = DestroyMenu(menu);
        }
        builder.choices
    }

    #[test]
    fn the_mochi_offers_talking_only_once_someone_answers() {
        let offered = |stopped, settings: &Settings| {
            let menu = unsafe { CreatePopupMenu() }.expect("a menu");
            let mut builder = Builder {
                choices: Vec::new(),
            };
            fill_buddy(&mut builder, menu, stopped, true, 120, settings);
            // The talk entry is after the chat, and "continue" and a line.
            let at = if stopped { 3 } else { 1 };
            let state = unsafe { GetMenuState(menu, at, MF_BYPOSITION) };
            unsafe {
                let _ = DestroyMenu(menu);
            }
            (builder.choices, state & MF_GRAYED.0 != 0)
        };
        let mut settings = Settings::default();
        let (choices, greyed) = offered(false, &settings);
        assert!(greyed && !choices.contains(&Choice::Continue));
        assert!(choices.contains(&Choice::BuddyOnTop(false)));
        settings.assistant = Assistant::Local;
        let (choices, greyed) = offered(true, &settings);
        assert!(!greyed && choices.contains(&Choice::Continue));
    }

    #[test]
    fn the_menu_offers_what_fits_the_state() {
        let idle = offered(None, None);
        assert!(!idle.iter().any(|c| matches!(c, Choice::Mode(_))));
        assert!(idle.contains(&Choice::Exit));
        assert!(idle.contains(&Choice::ToolsOn(true)));
        assert!(idle.contains(&Choice::CheckUpdates) && !idle.contains(&Choice::Update));
        let behind = offered(None, Some("9.9.9"));
        assert!(behind.contains(&Choice::Update) && !behind.contains(&Choice::CheckUpdates));
        let status = Status {
            version: "0".into(),
            mode: Mode::Takeover,
            locked: false,
            stopped: true,
            awake: false,
            separate_open: false,
        };
        let running = offered(Some(&status), None);
        assert!(running.contains(&Choice::Continue));
        assert!(running.contains(&Choice::Mode(Mode::Background)));
        assert!(running.contains(&Choice::StopDaemon));
    }
}
