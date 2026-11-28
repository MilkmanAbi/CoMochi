//! One line per element: flattening, text formatting and budget selection.

use crate::compact::{contains_modal, Item, MERGED_TEXT_LIMIT};
use crate::model::{Actions, Flags, Node, Role};
use crate::refs::{Identity, RefTable};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

const NAME_LIMIT: usize = 80;
const VALUE_LIMIT: usize = 120;
const FOCUSED_VALUE_LIMIT: usize = 600;

#[derive(Clone, Debug)]
pub struct Line {
    pub r: u32,
    pub parent: Option<u32>,
    pub depth: usize,
    /// Everything after the ref number.
    pub body: String,
    /// Behind a modal layer: addressable by nobody until it closes.
    pub hidden: bool,
    /// Lower is kept first when the budget is tight.
    pub priority: u8,
    pub node: Node,
}

impl Line {
    pub fn text(&self) -> String {
        format!("{}{} {}", " ".repeat(self.depth), self.r, self.body)
    }
}

struct Flat<'a> {
    item: &'a Item,
    parent: Option<usize>,
    depth: usize,
    modal_inside: bool,
    modal_layer: bool,
    fingerprint: u64,
}

fn walk<'a>(
    items: &'a [Item],
    parent: Option<usize>,
    depth: usize,
    parent_fp: u64,
    in_modal: bool,
    out: &mut Vec<Flat<'a>>,
) {
    let mut seen: HashMap<(Role, &str, &str), usize> = HashMap::new();
    for item in items {
        let n = &item.node;
        // Names that identify a control stay out of the ordinal when an
        // automation id exists, so renames do not move the identity.
        let label = if n.auto_id.is_empty() {
            n.name.as_str()
        } else {
            ""
        };
        let ordinal = seen.entry((n.role, label, n.auto_id.as_str())).or_insert(0);
        let mut hasher = DefaultHasher::new();
        (parent_fp, n.role, label, n.auto_id.as_str(), *ordinal).hash(&mut hasher);
        *ordinal += 1;
        let fingerprint = hasher.finish();

        let modal_layer = in_modal || n.flags.has(Flags::MODAL);
        let index = out.len();
        out.push(Flat {
            item,
            parent,
            depth,
            modal_inside: contains_modal(item),
            modal_layer,
            fingerprint,
        });
        walk(
            &item.children,
            Some(index),
            depth + 1,
            fingerprint,
            modal_layer,
            out,
        );
    }
}

/// Flattens a compacted window (the root itself becomes the header, not a line)
/// and gives every element its ref.
pub fn lines(root: &Item, refs: &mut RefTable) -> Vec<Line> {
    let mut flat = Vec::new();
    walk(&root.children, None, 0, 0, false, &mut flat);
    let ids: Vec<Identity> = flat
        .iter()
        .map(|f| Identity {
            key: f.item.node.key.clone(),
            fingerprint: f.fingerprint,
            role: f.item.node.role,
        })
        .collect();
    let assigned = refs.assign(&ids);
    let modal_open = contains_modal(root);

    flat.iter()
        .enumerate()
        .map(|(i, f)| {
            let hidden = modal_open && !f.modal_layer && !f.modal_inside;
            let node = &f.item.node;
            let priority = if node.flags.has(Flags::FOCUSED) || f.modal_layer {
                0
            } else if Actions(node.actions.0 & !Actions::SCROLL.0).any() {
                1
            } else if !node.name.is_empty() || node.value.is_some() {
                2
            } else {
                3
            };
            Line {
                r: assigned[i],
                parent: f.parent.map(|p| assigned[p]),
                depth: f.depth,
                body: body(f.item),
                hidden,
                priority,
                node: node.clone(),
            }
        })
        .collect()
}

/// Makes arbitrary on-screen text safe to put on one line.
pub fn clean(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if count >= limit {
            out.push('…');
            break;
        }
        let c = match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    continue;
                }
                '⏎'
            }
            '\n' | '\u{2028}' | '\u{2029}' => '⏎',
            '\t' => ' ',
            '"' => '\'',
            // Control and direction-override characters could disguise text.
            c if c.is_control() => continue,
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => continue,
            c => c,
        };
        out.push(c);
        count += 1;
    }
    out
}

/// The address of a named link. It is long, rarely needed and the name already
/// identifies the link, so it is shown only when that link is asked for. A link
/// with no name keeps it, having nothing else to be known by.
pub fn link_target(node: &Node) -> Option<&str> {
    let value = node.value.as_deref()?;
    let address = value.contains("://")
        || ["mailto:", "javascript:", "tel:", "data:"]
            .iter()
            .any(|scheme| value.starts_with(scheme));
    (node.role == Role::Link && address && !node.name.trim().is_empty()).then_some(value)
}

fn body(item: &Item) -> String {
    let n = &item.node;
    let mut s = String::from(n.role.label());
    // Text is the content itself, so it gets room; other names only identify.
    let limit = if n.role == Role::Text {
        MERGED_TEXT_LIMIT
    } else {
        NAME_LIMIT
    };
    let name = clean(&n.name, limit);
    if !name.is_empty() {
        let _ = write!(s, " \"{name}\"");
    }
    if let Some(value) = &n.value {
        if n.flags.has(Flags::PASSWORD) {
            if !value.is_empty() {
                s.push_str(" =•••");
            }
        } else if *value != n.name && link_target(n).is_none() {
            let focused_text =
                n.flags.has(Flags::FOCUSED) && matches!(n.role, Role::Edit | Role::Document);
            let limit = if focused_text {
                FOCUSED_VALUE_LIMIT
            } else {
                VALUE_LIMIT
            };
            let value = clean(value, limit);
            if !value.is_empty() || matches!(n.role, Role::Edit | Role::Combo) {
                let _ = write!(s, " =\"{value}\"");
            }
        }
    }
    let readonly_matters = matches!(n.role, Role::Edit | Role::Combo | Role::Document);
    for (flag, word) in [
        (Flags::DISABLED, "disabled"),
        (Flags::FOCUSED, "foc"),
        (Flags::SELECTED, "sel"),
        (Flags::CHECKED, "chk"),
        (Flags::UNCHECKED, "unchk"),
        (Flags::MIXED, "mixed"),
        (Flags::EXPANDED, "exp"),
        (Flags::COLLAPSED, "col"),
        (Flags::READONLY, "ro"),
        (Flags::PASSWORD, "pw"),
        (Flags::MODAL, "modal"),
        (Flags::OFFSCREEN, "offscreen"),
    ] {
        if n.flags.has(flag) && (flag != Flags::READONLY || readonly_matters) {
            s.push(' ');
            s.push_str(word);
        }
    }
    if item.repeat > 1 {
        let _ = write!(s, " (x{})", item.repeat);
    }
    if item.omitted > 0 {
        let _ = write!(s, " (+{} more)", item.omitted);
    }
    if item.offscreen > 0 {
        let _ = write!(s, " (+{} offscreen)", item.offscreen);
    }
    s
}

/// Rough token cost of one output line.
pub fn tokens(text: &str) -> usize {
    (text.chars().count() * 2).div_ceil(7) + 1
}

/// Picks which of `candidates` fit in `budget` tokens. Higher-priority lines
/// win, and a line always brings its ancestors so the tree stays readable.
pub fn select(lines: &[Line], candidates: &[u32], budget: usize) -> HashSet<u32> {
    let by_ref: HashMap<u32, &Line> = lines.iter().map(|l| (l.r, l)).collect();
    let wanted: HashSet<u32> = candidates.iter().copied().collect();
    let mut order: Vec<(u8, usize, u32)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| wanted.contains(&l.r))
        .map(|(i, l)| (l.priority, i, l.r))
        .collect();
    order.sort_unstable();

    let mut chosen = HashSet::new();
    let mut used = 0;
    for (_, _, r) in order {
        let mut chain = Vec::new();
        let mut cursor = Some(r);
        let mut cost = 0;
        while let Some(c) = cursor {
            let Some(line) = by_ref.get(&c) else { break };
            if wanted.contains(&c) && !chosen.contains(&c) {
                cost += tokens(&line.text());
                chain.push(c);
            }
            cursor = line.parent;
        }
        if used + cost <= budget {
            used += cost;
            chosen.extend(chain);
        }
    }
    chosen
}

/// `1-3,7` style list.
pub fn ranges(refs: &[u32]) -> String {
    let mut sorted = refs.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut out = String::new();
    let mut i = 0;
    while i < sorted.len() {
        let mut j = i;
        while j + 1 < sorted.len() && sorted[j + 1] == sorted[j] + 1 {
            j += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        if j == i {
            let _ = write!(out, "{}", sorted[i]);
        } else {
            let _ = write!(out, "{}-{}", sorted[i], sorted[j]);
        }
        i = j + 1;
    }
    out
}
