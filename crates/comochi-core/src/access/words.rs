//! What is said about a window and its controls. Short, the most useful part
//! first, so it can be cut off as soon as it is understood.

use crate::model::{Flags, Node, Rect, Role};
use crate::render::{clean, Line};

/// The kind of control, as people say it.
pub fn kind(role: Role) -> &'static str {
    match role {
        Role::Edit => "text field",
        Role::Check => "checkbox",
        Role::Radio => "option",
        Role::Combo => "drop-down",
        Role::SplitButton => "button with a menu",
        Role::MenuItem => "menu item",
        Role::MenuBar => "menu bar",
        Role::Tabs => "tabs",
        Role::Node => "tree item",
        Role::Item => "item",
        Role::StatusBar => "status",
        Role::ToolBar => "toolbar",
        Role::TitleBar => "title bar",
        Role::ScrollBar => "scroll bar",
        Role::Progress => "progress",
        Role::Text => "text",
        Role::Pane | Role::Group | Role::Custom | Role::Unknown | Role::Thumb => "",
        other => other.label(),
    }
}

/// A control in a few words: "Save, button, not available". What a password
/// field holds is never said.
pub fn control(node: &Node) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !node.name.trim().is_empty() {
        parts.push(clean(&node.name, 200));
    }
    let kind = kind(node.role);
    if !kind.is_empty() && !(node.role == Role::Text && !parts.is_empty()) {
        parts.push(kind.into());
    }
    if node.flags.has(Flags::PASSWORD) {
        parts.push("password".into());
    } else if let Some(value) = node.value.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(clean(value, 200));
    } else if node.role == Role::Edit {
        parts.push("empty".into());
    }
    for (flag, word) in [
        (Flags::CHECKED, "on"),
        (Flags::UNCHECKED, "off"),
        (Flags::MIXED, "partly on"),
        (Flags::SELECTED, "selected"),
        (Flags::EXPANDED, "open"),
        (Flags::COLLAPSED, "closed"),
        (Flags::READONLY, "read only"),
        (Flags::DISABLED, "not available"),
    ] {
        if node.flags.has(flag) && !(flag == Flags::READONLY && node.role != Role::Edit) {
            parts.push(word.into());
        }
    }
    if parts.is_empty() {
        "something with no name".into()
    } else {
        parts.join(", ")
    }
}

/// Text as it is, up to a length.
pub fn at_most(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let cut: String = text.chars().take(most).collect();
    format!("{cut}. And more")
}

/// An answer written for a screen, as something to listen to: marks for bold,
/// headings, lists, code and links are not read out. Signs that mean something,
/// as in -5 or 2 * 3, stay.
pub fn aloud(text: &str, most: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut line = line.trim();
        if line.chars().all(|c| !c.is_alphanumeric()) {
            continue;
        }
        // A mark at the start is one only with a space after it.
        while let Some((mark, rest)) = line.split_once(' ') {
            if mark.is_empty() || !mark.chars().all(|c| "#>-*|".contains(c)) {
                break;
            }
            line = rest.trim_start();
        }
        let mut plain = String::new();
        let mut rest = line;
        // [words](address) is its words.
        while let Some((before, after)) = rest.split_once("](") {
            plain.push_str(&before.replacen('[', "", 1));
            rest = after.split_once(')').map_or("", |(_, after)| after);
        }
        plain.push_str(rest);
        out.push(
            without_stars(&plain.replace(['`', '|'], ""))
                .trim()
                .to_string(),
        );
    }
    at_most(&out.join("\n"), most)
}

/// Drops the stars around **bold** words, not those between two things.
fn without_stars(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let run = chars[at..].iter().take_while(|c| **c == '*').count();
        if run == 0 {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let before = at.checked_sub(1).map_or(' ', |i| chars[i]);
        let after = chars.get(at + run).copied().unwrap_or(' ');
        let apart = before.is_whitespace() && after.is_whitespace();
        let between = before.is_alphanumeric() && after.is_alphanumeric();
        if apart || between {
            out.extend(&chars[at..at + run]);
        }
        at += run;
    }
    out
}

/// Where something is: "top left", "middle".
pub fn place(rect: Rect, area: Rect) -> &'static str {
    let third = |at: i32, start: i32, size: i32| ((at - start) * 3 / size.max(1)).clamp(0, 2);
    let (x, y) = rect.center();
    let across = third(x, area.x, area.w) as usize;
    let down = third(y, area.y, area.h) as usize;
    [
        ["top left", "top", "top right"],
        ["left", "middle", "right"],
        ["bottom left", "bottom", "bottom right"],
    ][down][across]
}

fn several(n: usize, one: &str, many: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    }
}

/// What a window has in it, by number.
pub fn summary(title: &str, lines: &[Line]) -> String {
    let count = |roles: &[Role]| {
        lines
            .iter()
            .filter(|l| !l.hidden && !l.node.rect.is_empty() && roles.contains(&l.node.role))
            .count()
    };
    let parts: Vec<String> = [
        several(
            count(&[Role::Button, Role::SplitButton]),
            "button",
            "buttons",
        ),
        several(
            count(&[Role::Edit, Role::Combo, Role::Document]),
            "field",
            "fields",
        ),
        several(count(&[Role::Check, Role::Radio]), "choice", "choices"),
        several(count(&[Role::Link]), "link", "links"),
        several(count(&[Role::Tab]), "tab", "tabs"),
        several(count(&[Role::Item, Role::Row, Role::Node]), "item", "items"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let title = if title.trim().is_empty() {
        "A window with no title".to_string()
    } else {
        clean(title, 100)
    };
    if parts.is_empty() {
        format!("{title}. Nothing to press here that I can see.")
    } else {
        format!("{title}. {}.", parts.join(", "))
    }
}

/// The window as something to listen to, in reading order.
pub fn reading(lines: &[Line], most: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut length = 0;
    for line in lines
        .iter()
        .filter(|l| !l.hidden && !l.node.rect.is_empty())
    {
        let n = &line.node;
        if n.name.trim().is_empty() && n.value.as_deref().is_none_or(|v| v.trim().is_empty()) {
            continue;
        }
        if matches!(
            n.role,
            Role::Window
                | Role::Dialog
                | Role::Pane
                | Role::Group
                | Role::TitleBar
                | Role::ScrollBar
        ) || n.flags.has(Flags::OFFSCREEN)
        {
            continue;
        }
        let said = control(n);
        if out.last() == Some(&said) {
            continue;
        }
        length += said.chars().count();
        if length > most {
            out.push("And more".into());
            break;
        }
        out.push(said);
    }
    if out.is_empty() {
        "Nothing readable here. Try reading text in pictures.".into()
    } else {
        out.join(". ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_are_said_name_first_and_passwords_never() {
        let mut n = Node::new(Role::Button, "Save");
        n.flags = Flags::DISABLED;
        assert_eq!(control(&n), "Save, button, not available");
        let mut n = Node::new(Role::Edit, "Name");
        assert_eq!(control(&n), "Name, text field, empty");
        n.value = Some("Ada".into());
        assert_eq!(control(&n), "Name, text field, Ada");
        n.value = Some("hunter2".into());
        n.flags = Flags::PASSWORD;
        assert_eq!(control(&n), "Name, text field, password");
        assert_eq!(control(&Node::new(Role::Text, "Hello")), "Hello");
        assert_eq!(control(&Node::default()), "something with no name");
    }

    #[test]
    fn answers_are_read_without_their_marks() {
        let text = "## Done\n\n- **Saved** `report.pdf`\n---\nSee [the page](https://x.y/z) now.";
        assert_eq!(
            aloud(text, 500),
            "Done\nSaved report.pdf\nSee the page now."
        );
        for same in [
            "5 * 3 is 15",
            "2*3",
            "-5 degrees",
            "It is -20.00 now",
            "#3 won",
        ] {
            assert_eq!(aloud(same, 500), same);
        }
        assert_eq!(aloud("- -5 degrees (**cold.**)", 500), "-5 degrees (cold.)");
        assert!(aloud(&"long ".repeat(500), 100).ends_with("And more"));
    }

    #[test]
    fn places_have_plain_names() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 900,
            h: 900,
        };
        let at = |x, y| place(Rect { x, y, w: 2, h: 2 }, area);
        assert_eq!(at(10, 10), "top left");
        assert_eq!(at(450, 450), "middle");
        assert_eq!(at(890, 890), "bottom right");
        assert_eq!(at(-50, 5000), "bottom left");
    }
}
