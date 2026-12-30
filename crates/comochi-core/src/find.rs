//! Finding an element by what it is, instead of by a ref: `"Save"`,
//! `button:Save`, `edit:"First name"`, `#automationId`. An agent can act
//! without reading the window first, and a guide keeps working when refs
//! change. These are CoMochi's descriptors.

use crate::render::Line;

/// Roles as written in descriptors: the labels CoMochi prints, and a few
/// everyday words for them.
const ROLES: &[(&str, &str)] = &[
    ("window", "window"),
    ("dialog", "dialog"),
    ("pane", "pane"),
    ("group", "group"),
    ("custom", "custom"),
    ("button", "button"),
    ("splitbutton", "splitbutton"),
    ("edit", "edit"),
    ("field", "edit"),
    ("textbox", "edit"),
    ("input", "edit"),
    ("check", "check"),
    ("checkbox", "check"),
    ("radio", "radio"),
    ("combo", "combo"),
    ("dropdown", "combo"),
    ("list", "list"),
    ("item", "item"),
    ("tabs", "tabs"),
    ("tab", "tab"),
    ("menubar", "menubar"),
    ("menu", "menu"),
    ("menuitem", "menuitem"),
    ("tree", "tree"),
    ("node", "node"),
    ("table", "table"),
    ("row", "row"),
    ("cell", "cell"),
    ("header", "header"),
    ("link", "link"),
    ("text", "text"),
    ("image", "image"),
    ("slider", "slider"),
    ("spinner", "spinner"),
    ("progress", "progress"),
    ("status", "status"),
    ("toolbar", "toolbar"),
    ("titlebar", "titlebar"),
    ("scrollbar", "scrollbar"),
    ("document", "document"),
    ("tooltip", "tooltip"),
    ("calendar", "calendar"),
];

/// A description of one element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Find {
    /// As written, for messages.
    pub text: String,
    pub role: Option<&'static str>,
    pub name: Option<String>,
    pub id: Option<String>,
}

fn unquote(text: &str) -> &str {
    let t = text.trim();
    for q in ['"', '\''] {
        if t.len() >= 2 && t.starts_with(q) && t.ends_with(q) {
            return &t[1..t.len() - 1];
        }
    }
    t
}

fn role_named(word: &str) -> Option<&'static str> {
    let word = word.trim().to_ascii_lowercase();
    ROLES.iter().find(|(w, _)| *w == word).map(|(_, r)| *r)
}

impl Find {
    /// A descriptor from a step's target word. Numbers and `@x,y` are not
    /// descriptors.
    pub fn parse(token: &str) -> Option<Find> {
        let t = token.trim();
        if t.is_empty() || t.starts_with('@') || t == "|" || t.parse::<u64>().is_ok() {
            return None;
        }
        let text = t.to_string();
        if let Some(id) = t.strip_prefix('#') {
            let id = unquote(id);
            return (!id.is_empty()).then(|| Find {
                text,
                role: None,
                name: None,
                id: Some(id.to_string()),
            });
        }
        if let Some((role, name)) = t.split_once(':') {
            if let Some(role) = role_named(role) {
                let name = unquote(name);
                return Some(Find {
                    text,
                    role: Some(role),
                    name: (!name.is_empty()).then(|| name.to_string()),
                    id: None,
                });
            }
        }
        let name = unquote(t);
        (!name.is_empty()).then(|| Find {
            text,
            role: None,
            name: Some(name.to_string()),
            id: None,
        })
    }

    /// Unmistakably a descriptor, where free text could also stand (`type`).
    pub fn explicit(token: &str) -> bool {
        let t = token.trim();
        t.starts_with('#')
            || t.starts_with('"')
            || t.split_once(':')
                .is_some_and(|(r, _)| role_named(r).is_some())
    }
}

/// Names compared loosely: case, spacing, trailing dots and colons.
fn loose(text: &str) -> String {
    let t = text
        .replace('\u{2026}', "")
        .replace("...", "")
        .replace('&', "");
    t.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(':')
        .to_lowercase()
}

pub(crate) fn usable(line: &Line) -> bool {
    !line.node.flags.has(crate::model::Flags::DISABLED) && !line.node.rect.is_empty()
}

/// How closely a name must match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    /// The whole name, loosely: for acting, where a wrong control costs.
    Whole,
    /// Part of a name will do when nothing matches whole: for showing.
    Part,
}

/// The ref of the one element matching `find`, or why there is none.
pub fn resolve(lines: &[Line], find: &Find, how: Match) -> Result<u32, String> {
    let pool: Vec<&Line> = lines
        .iter()
        .filter(|l| !l.hidden)
        .filter(|l| find.role.is_none_or(|r| l.node.role.label() == r))
        .filter(|l| find.id.as_ref().is_none_or(|id| &l.node.auto_id == id))
        .collect();
    let wanted = find.name.as_deref().map(loose);
    let exact: Vec<&Line> = pool
        .iter()
        .copied()
        .filter(|l| wanted.as_ref().is_none_or(|n| &loose(&l.node.name) == n))
        .collect();
    let partial: Vec<&Line> = match &wanted {
        Some(n) if !n.is_empty() && exact.is_empty() => pool
            .iter()
            .copied()
            .filter(|l| loose(&l.node.name).contains(n.as_str()))
            .collect(),
        _ => Vec::new(),
    };
    if exact.is_empty() && how == Match::Whole && !partial.is_empty() {
        // "OK" must not click "Look", nor "Send" click "Resend".
        let list: Vec<String> = partial
            .iter()
            .take(3)
            .map(|l| format!("{} {}", l.r, clip(&l.body)))
            .collect();
        return Err(format!(
            "not_found: nothing is called `{}`; did you mean {}? Use its ref",
            find.text,
            list.join(" | ")
        ));
    }
    let candidates = if exact.is_empty() { partial } else { exact };
    let pick = |list: &[&Line]| -> Option<u32> {
        match list {
            [one] => Some(one.r),
            _ => None,
        }
    };
    if let Some(r) = pick(&candidates) {
        return Ok(r);
    }
    // Several: the ones that can be used now, then the ones that act.
    let usable_ones: Vec<&Line> = candidates.iter().copied().filter(|l| usable(l)).collect();
    if let Some(r) = pick(&usable_ones) {
        return Ok(r);
    }
    let acting: Vec<&Line> = usable_ones
        .iter()
        .copied()
        .filter(|l| l.node.actions.any())
        .collect();
    if let Some(r) = pick(&acting) {
        return Ok(r);
    }
    if candidates.is_empty() {
        return Err(format!(
            "not_found: nothing here is `{}`; call state to see the window",
            find.text
        ));
    }
    let list: Vec<String> = candidates
        .iter()
        .take(5)
        .map(|l| format!("{} {}", l.r, clip(&l.body)))
        .collect();
    Err(format!(
        "ambiguous: `{}` could be {}{}; use one of those refs, or add a role",
        find.text,
        list.join(" | "),
        if candidates.len() > 5 { " | ..." } else { "" }
    ))
}

fn clip(text: &str) -> String {
    let mut out: String = text.chars().take(60).collect();
    if text.chars().count() > 60 {
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Actions, Flags, Node, Rect, Role};

    fn line(r: u32, role: Role, name: &str, id: &str, enabled: bool) -> Line {
        let mut node = Node::new(role, name);
        node.auto_id = id.into();
        node.rect = Rect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        };
        node.actions = Actions::INVOKE;
        node.flags.set(Flags::DISABLED, !enabled);
        Line {
            r,
            parent: None,
            depth: 0,
            body: format!("{} \"{name}\"", role.label()),
            hidden: false,
            priority: 0,
            node,
        }
    }

    fn find(text: &str) -> Find {
        Find::parse(text).unwrap()
    }

    #[test]
    fn descriptors_are_read_from_target_words() {
        assert_eq!(find("Save").name.as_deref(), Some("Save"));
        let f = find("button:\"Save as\"");
        assert_eq!(
            (f.role, f.name.as_deref()),
            (Some("button"), Some("Save as"))
        );
        assert_eq!(find("#btnOk").id.as_deref(), Some("btnOk"));
        assert_eq!(find("checkbox:Remember").role, Some("check"));
        // A colon that is not after a role belongs to the name.
        assert_eq!(find("Time: 10").name.as_deref(), Some("Time: 10"));
        for not in ["12", "@3,4", "|", "  "] {
            assert!(Find::parse(not).is_none(), "{not}");
        }
        assert!(Find::explicit("edit:Name") && Find::explicit("#x") && Find::explicit("\"Hi\""));
        assert!(!Find::explicit("hello") && !Find::explicit("Time: 10"));
    }

    #[test]
    fn the_one_matching_element_is_found_or_the_choice_is_shown() {
        let lines = vec![
            line(1, Role::Button, "Save", "save", true),
            line(2, Role::Button, "Save as...", "", true),
            line(3, Role::MenuItem, "Save", "", true),
            line(4, Role::Edit, "First name:", "first", true),
            line(5, Role::Button, "Cancel", "", false),
            line(6, Role::Button, "Cancel", "", true),
        ];
        let whole = |text: &str| resolve(&lines, &find(text), Match::Whole);
        assert_eq!(whole("button:Save"), Ok(1));
        assert_eq!(whole("save as"), Ok(2));
        assert_eq!(whole("#first"), Ok(4));
        assert_eq!(whole("edit:\"first name\""), Ok(4));
        // Only one of the two is enabled.
        assert_eq!(whole("Cancel"), Ok(6));
        let both = whole("Save").unwrap_err();
        assert!(
            both.starts_with("ambiguous") && both.contains("1 ") && both.contains("3 "),
            "{both}"
        );
        let none = whole("Print").unwrap_err();
        assert!(none.starts_with("not_found"), "{none}");
        // Part of a name: offered when acting, used when only showing.
        let near = whole("first").unwrap_err();
        assert!(near.contains("did you mean 4 "), "{near}");
        assert_eq!(resolve(&lines, &find("first"), Match::Part), Ok(4));
    }
}
