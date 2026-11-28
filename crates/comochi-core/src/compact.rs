//! Turns a raw accessibility tree into the smallest tree that still lets an
//! agent find and act on everything visible.

use crate::model::{Actions, Flags, Node, Role};

/// Adjacent pieces of text are joined up to this length.
pub const MERGED_TEXT_LIMIT: usize = 200;

#[derive(Clone, Debug)]
pub struct Options {
    pub include_offscreen: bool,
    /// Longest child list shown for a collection before it is summarised.
    pub max_items: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            include_offscreen: false,
            max_items: 30,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    /// The element itself; `node.children` is always empty here.
    pub node: Node,
    pub children: Vec<Item>,
    /// Identical siblings folded into this one (1 means none).
    pub repeat: usize,
    /// Children cut from a long collection.
    pub omitted: usize,
    /// Children left out because they are off-screen.
    pub offscreen: usize,
}

pub fn compact(root: &Node, opts: &Options) -> Item {
    let mut offscreen = 0;
    let mut children = compact_children(root, opts, &mut offscreen);
    tidy(root, &mut children);
    // A modal layer is what the agent has to deal with first.
    children.sort_by_key(|c| !contains_modal(c));
    Item {
        node: shallow(root),
        children,
        repeat: 1,
        omitted: 0,
        offscreen,
    }
}

pub fn contains_modal(item: &Item) -> bool {
    item.node.flags.has(Flags::MODAL) || item.children.iter().any(contains_modal)
}

fn shallow(node: &Node) -> Node {
    Node {
        role: node.role,
        name: node.name.clone(),
        value: node.value.clone(),
        flags: node.flags,
        actions: node.actions,
        rect: node.rect,
        key: node.key.clone(),
        auto_id: node.auto_id.clone(),
        handle: node.handle,
        children: Vec::new(),
    }
}

fn compact_children(node: &Node, opts: &Options, offscreen: &mut usize) -> Vec<Item> {
    let mut out = Vec::new();
    for child in &node.children {
        visit(child, opts, &mut out, offscreen);
    }
    out
}

fn holds_pinned(node: &Node) -> bool {
    node.flags.has(Flags::FOCUSED | Flags::MODAL) || node.children.iter().any(holds_pinned)
}

/// Actions other than scrolling. A scrollable wrapper is not worth a line,
/// because scrolling can be addressed through any element inside it.
fn is_actionable(actions: Actions) -> bool {
    Actions(actions.0 & !Actions::SCROLL.0).any()
}

fn visit(node: &Node, opts: &Options, out: &mut Vec<Item>, parent_offscreen: &mut usize) {
    let pinned_inside = holds_pinned(node);
    if !opts.include_offscreen && node.flags.has(Flags::OFFSCREEN) && !pinned_inside {
        *parent_offscreen += 1;
        return;
    }
    // Window chrome and scroll furniture: handled by keys and the scroll op.
    if matches!(
        node.role,
        Role::TitleBar | Role::ScrollBar | Role::Separator | Role::Thumb
    ) && !pinned_inside
    {
        return;
    }

    let mut offscreen = 0;
    let mut kids = compact_children(node, opts, &mut offscreen);
    tidy(node, &mut kids);

    let named = !node.name.trim().is_empty();
    let valued = node.value.as_deref().is_some_and(|v| !v.is_empty());
    let pinned = node.flags.has(Flags::FOCUSED | Flags::MODAL);
    let actionable = is_actionable(node.actions);
    let wrapper = matches!(
        node.role,
        Role::Pane | Role::Group | Role::Custom | Role::Unknown
    );
    let echoes_only_child = wrapper && kids.len() == 1 && kids[0].node.name == node.name;

    let keep = pinned
        || actionable
        || match node.role {
            _ if echoes_only_child => false,
            Role::Pane => named && kids.len() >= 2,
            Role::Group | Role::Custom | Role::Unknown => named,
            Role::Image => named,
            role if role.is_structural() => named || !kids.is_empty(),
            _ => named || valued || !kids.is_empty(),
        };

    if !keep {
        out.append(&mut kids);
        *parent_offscreen += offscreen;
        return;
    }

    let mut omitted = 0;
    if node.role.is_collection() && kids.len() > opts.max_items {
        let before = kids.len();
        let mut index = 0;
        kids.retain(|k| {
            let stay = index < opts.max_items
                || k.node.flags.has(Flags::FOCUSED | Flags::SELECTED)
                || contains_modal(k);
            index += 1;
            stay
        });
        omitted = before - kids.len();
    }

    out.push(Item {
        node: shallow(node),
        children: kids,
        repeat: 1,
        omitted,
        offscreen,
    });
}

fn tidy(parent: &Node, kids: &mut Vec<Item>) {
    kids.retain(|k| !echoes_parent(parent, k));
    merge_text(kids);
    fold_repeats(kids);
}

/// Labels that only repeat what the parent line already says.
fn echoes_parent(parent: &Node, kid: &Item) -> bool {
    let n = &kid.node;
    if !matches!(n.role, Role::Text | Role::Image)
        || !kid.children.is_empty()
        || n.flags.has(Flags::FOCUSED | Flags::MODAL)
        || is_actionable(n.actions)
        || n.value.as_deref().is_some_and(|v| v != n.name)
    {
        return false;
    }
    if parent.name.is_empty() && parent.value.is_none() {
        return false;
    }
    n.name == parent.name
        || parent.value.as_deref() == Some(n.name.as_str())
        || (is_actionable(parent.actions) && parent.name.contains(n.name.as_str()))
}

fn is_plain_text(item: &Item) -> bool {
    item.node.role == Role::Text
        && item.children.is_empty()
        && item.node.value.is_none()
        && !item.node.actions.any()
        // Being off-screen is no reason to keep a sentence in pieces.
        && item.node.flags.0 & !Flags::OFFSCREEN.0 == 0
        && !item.node.name.is_empty()
}

fn merge_text(kids: &mut Vec<Item>) {
    let mut out: Vec<Item> = Vec::with_capacity(kids.len());
    for kid in kids.drain(..) {
        if let Some(prev) = out.last_mut() {
            if is_plain_text(prev)
                && is_plain_text(&kid)
                && prev.node.flags == kid.node.flags
                && prev.node.name != kid.node.name
                && prev.node.name.len() + kid.node.name.len() < MERGED_TEXT_LIMIT
            {
                prev.node.name.push(' ');
                prev.node.name.push_str(&kid.node.name);
                continue;
            }
        }
        out.push(kid);
    }
    *kids = out;
}

fn fold_repeats(kids: &mut Vec<Item>) {
    let mut out: Vec<Item> = Vec::with_capacity(kids.len());
    for kid in kids.drain(..) {
        if let Some(prev) = out.last_mut() {
            let same = matches!(kid.node.role, Role::Text | Role::Image)
                && prev.node.role == kid.node.role
                && prev.node.name == kid.node.name
                && prev.node.value == kid.node.value
                && prev.children.is_empty()
                && kid.children.is_empty()
                && !kid.node.actions.any()
                && !kid.node.flags.any();
            if same {
                prev.repeat += kid.repeat;
                continue;
            }
        }
        out.push(kid);
    }
    *kids = out;
}
