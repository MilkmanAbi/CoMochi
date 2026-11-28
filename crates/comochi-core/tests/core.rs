use comochi_core::{Actions, Flags, Memory, Node, Query, Role, Target};
use std::collections::BTreeMap;

const W: u64 = 1;

fn node(role: Role, name: &str, key: &str, children: Vec<Node>) -> Node {
    Node {
        role,
        name: name.into(),
        key: key.into(),
        children,
        ..Default::default()
    }
}

fn button(name: &str, key: &str) -> Node {
    Node {
        actions: Actions::INVOKE,
        ..node(Role::Button, name, key, vec![])
    }
}

fn edit(name: &str, key: &str, value: &str) -> Node {
    Node {
        actions: Actions::VALUE,
        value: Some(value.into()),
        ..node(Role::Edit, name, key, vec![])
    }
}

fn text(name: &str, key: &str) -> Node {
    node(Role::Text, name, key, vec![])
}

fn window(children: Vec<Node>) -> Node {
    node(Role::Window, "App", "w", children)
}

fn since(v: &str) -> Query {
    Query {
        since: Some(v.into()),
        ..Default::default()
    }
}

fn ref_of(text: &str, needle: &str) -> u32 {
    let line = text
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("`{needle}` not in:\n{text}"));
    line.split_whitespace()
        .find_map(|w| w.parse().ok())
        .unwrap_or_else(|| panic!("no ref in `{line}`"))
}

// ---- failure paths ----------------------------------------------------------

#[test]
fn unknown_base_sends_full_state_and_says_so() {
    let mut m = Memory::new(7);
    let root = window(vec![button("Save", "1")]);
    m.observe(W, "w1", &root, &Query::default());
    let o = m.observe(W, "w1", &root, &since("zzzz"));
    assert_eq!(o.target, Target::Full);
    assert!(o.text.contains("base zzzz not held"), "{}", o.text);
    assert!(o.text.contains("button \"Save\""), "{}", o.text);
}

#[test]
fn evicted_base_is_reported_as_lost() {
    let mut m = Memory::new(0);
    let root = window(vec![button("Save", "1")]);
    let first = m.observe(W, "w1", &root, &Query::default()).version;
    for _ in 0..8 {
        m.observe(W, "w1", &root, &Query::default());
    }
    let o = m.observe(W, "w1", &root, &since(&first));
    assert!(o.text.contains("not held"), "{}", o.text);
}

#[test]
fn a_version_from_another_window_is_not_accepted() {
    let mut m = Memory::new(0);
    let root = window(vec![button("Save", "1")]);
    let other = m.observe(2, "w2", &root, &Query::default()).version;
    let o = m.observe(W, "w1", &root, &since(&other));
    assert_eq!(o.target, Target::Full);
}

#[test]
fn removed_ref_does_not_resolve_and_a_replacement_is_suggested() {
    let mut m = Memory::new(0);
    let a = window(vec![node(
        Role::Group,
        "A",
        "g1",
        vec![button("Save", "1")],
    )]);
    let first = m.observe(W, "w1", &a, &Query::default());
    let old = ref_of(&first.text, "Save");
    // Same label, different element in a different place.
    let b = window(vec![node(
        Role::Group,
        "B",
        "g2",
        vec![button("Save", "2")],
    )]);
    let second = m.observe(W, "w1", &b, &Query::default());
    let new = ref_of(&second.text, "Save");
    assert_ne!(old, new);
    assert!(m.line(W, old).is_none());
    assert_eq!(m.suggest(W, old), Some(new));
}

#[test]
fn refs_are_never_reused() {
    let mut m = Memory::new(0);
    let one = m.observe(W, "w1", &window(vec![button("A", "1")]), &Query::default());
    m.observe(W, "w1", &window(vec![]), &Query::default());
    let two = m.observe(W, "w1", &window(vec![button("B", "2")]), &Query::default());
    assert_ne!(ref_of(&one.text, "\"A\""), ref_of(&two.text, "\"B\""));
}

#[test]
fn reused_backend_key_with_another_role_gets_a_new_ref() {
    let mut m = Memory::new(0);
    let a = m.observe(W, "w1", &window(vec![button("X", "k")]), &Query::default());
    let b = m.observe(
        W,
        "w1",
        &window(vec![edit("X", "k", "")]),
        &Query::default(),
    );
    assert_ne!(ref_of(&a.text, "X"), ref_of(&b.text, "X"));
}

#[test]
fn passwords_are_masked_and_not_searchable() {
    let mut m = Memory::new(0);
    let mut secret = edit("Password", "p", "hunter2");
    secret.flags = Flags::PASSWORD;
    let root = window(vec![secret]);
    let o = m.observe(W, "w1", &root, &Query::default());
    assert!(!o.text.contains("hunter2"), "{}", o.text);
    assert!(o.text.contains("•••"), "{}", o.text);
    let found = m.observe(
        W,
        "w1",
        &root,
        &Query {
            q: Some("hunter".into()),
            ..Default::default()
        },
    );
    assert!(found.text.contains("no match"), "{}", found.text);
}

#[test]
fn screen_text_cannot_break_the_line_format() {
    let mut m = Memory::new(0);
    let root = window(vec![text("ok\n99 button \"Delete\"\u{202e}\u{7}", "t")]);
    let o = m.observe(W, "w1", &root, &Query::default());
    assert_eq!(o.text.lines().count(), 2, "{}", o.text);
    assert!(!o.text.contains('\u{202e}'));
    assert!(!o.text.contains("\"Delete\""), "quotes must be rewritten");
}

// ---- compaction ---------------------------------------------------------------

#[test]
fn wrappers_echo_labels_and_chrome_disappear() {
    let mut item = node(Role::Item, "report.txt", "i", vec![text("report.txt", "t")]);
    item.actions = Actions::SELECT;
    let root = window(vec![
        node(Role::TitleBar, "App", "tb", vec![button("Close", "c")]),
        node(
            Role::Pane,
            "",
            "p1",
            vec![node(
                Role::Pane,
                "",
                "p2",
                vec![node(Role::List, "Files", "l", vec![item])],
            )],
        ),
        node(Role::Pane, "", "empty", vec![]),
    ]);
    let o = Memory::new(0).observe(W, "w1", &root, &Query::default());
    let body: Vec<&str> = o.text.lines().skip(1).collect();
    assert_eq!(body.len(), 2, "{}", o.text);
    assert!(body[0].ends_with("list \"Files\""), "{}", o.text);
    assert!(body[1].starts_with(' ') && body[1].ends_with("item \"report.txt\""));
}

#[test]
fn adjacent_text_merges_and_repeats_fold() {
    let root = window(vec![
        text("Total:", "a"),
        text("42", "b"),
        button("Go", "g"),
        text("-", "c"),
        text("-", "d"),
        text("-", "e"),
    ]);
    let o = Memory::new(0).observe(W, "w1", &root, &Query::default());
    assert!(o.text.contains("text \"Total: 42\""), "{}", o.text);
    assert!(o.text.contains("text \"-\" (x3)"), "{}", o.text);
}

#[test]
fn long_lists_are_summarised_but_selection_survives() {
    let items = (0..100)
        .map(|i| {
            let mut n = node(Role::Item, &format!("row {i}"), &format!("r{i}"), vec![]);
            n.actions = Actions::SELECT;
            if i == 80 {
                n.flags = Flags::SELECTED;
            }
            n
        })
        .collect();
    let root = window(vec![node(Role::List, "Rows", "l", items)]);
    let o = Memory::new(0).observe(W, "w1", &root, &Query::default());
    assert!(o.text.contains("(+69 more)"), "{}", o.text);
    assert!(o.text.contains("\"row 80\" sel"), "{}", o.text);
    assert!(!o.text.contains("\"row 50\""));
}

#[test]
fn offscreen_elements_are_counted_not_listed_until_asked() {
    let mut off = button("Far away", "f");
    off.flags = Flags::OFFSCREEN;
    let root = window(vec![node(
        Role::List,
        "L",
        "l",
        vec![button("Near", "n"), off],
    )]);
    let mut m = Memory::new(0);
    let o = m.observe(W, "w1", &root, &Query::default());
    assert!(o.text.contains("(+1 offscreen)"), "{}", o.text);
    assert!(!o.text.contains("Far away"));
    let found = m.observe(
        W,
        "w1",
        &root,
        &Query {
            q: Some("far".into()),
            ..Default::default()
        },
    );
    assert!(found.text.contains("Far away"), "{}", found.text);
    assert!(m.line(W, ref_of(&found.text, "Far away")).is_some());
}

// ---- budget -------------------------------------------------------------------

#[test]
fn budget_is_respected_and_focus_is_always_kept() {
    let mut children: Vec<Node> = (0..200)
        .map(|i| text(&format!("paragraph number {i} of filler"), &format!("t{i}")))
        .enumerate()
        .flat_map(|(i, t)| [t, button(&format!("b{i}"), &format!("b{i}"))])
        .collect();
    let mut focused = edit("Search", "s", "query");
    focused.flags = Flags::FOCUSED;
    children.push(focused);
    let o = Memory::new(0).observe(
        W,
        "w1",
        &window(children),
        &Query {
            budget: 150,
            ..Default::default()
        },
    );
    let estimate: usize = o.text.lines().map(comochi_core::render::tokens).sum();
    assert!(estimate <= 150 + 40, "estimate {estimate}\n{}", o.text);
    assert!(o.text.contains("edit \"Search\""), "{}", o.text);
    assert!(o.text.contains("more lines"), "{}", o.text);
    assert!(o.text.contains("button"), "controls outrank filler text");
}

// ---- deltas -------------------------------------------------------------------

#[test]
fn nothing_changed_is_one_line() {
    let mut m = Memory::new(0);
    let root = window(vec![button("Save", "1")]);
    let v = m.observe(W, "w1", &root, &Query::default()).version;
    let o = m.observe(W, "w1", &root, &since(&v));
    assert_eq!(o.target, Target::Delta);
    assert_eq!(o.text.lines().count(), 1, "{}", o.text);
    assert!(o.text.ends_with("no change"));
}

#[test]
fn delta_lists_added_changed_and_removed() {
    let mut m = Memory::new(0);
    let a = window(vec![
        edit("Name", "e", ""),
        button("Apply", "a"),
        button("Old", "o"),
    ]);
    let first = m.observe(W, "w1", &a, &Query::default());
    let b = window(vec![
        edit("Name", "e", "hello"),
        button("Apply", "a"),
        button("New", "n"),
    ]);
    let o = m.observe(W, "w1", &b, &since(&first.version));
    assert_eq!(o.target, Target::Delta, "{}", o.text);
    assert!(
        o.text
            .lines()
            .any(|l| l.starts_with("~ ") && l.contains("hello")),
        "{}",
        o.text
    );
    assert!(
        o.text
            .lines()
            .any(|l| l.starts_with("+ ") && l.contains("New")),
        "{}",
        o.text
    );
    assert_eq!(o.removed, vec![ref_of(&first.text, "Old")]);
    assert!(!o.text.contains("Apply"), "unchanged lines are not resent");
}

#[test]
fn modal_hides_the_background_then_brings_it_back() {
    let mut m = Memory::new(0);
    let main = vec![button("Open", "o"), edit("Name", "e", "x")];
    let first = m.observe(W, "w1", &window(main.clone()), &Query::default());
    let mut dialog = node(Role::Dialog, "Confirm", "d", vec![button("OK", "ok")]);
    dialog.flags = Flags::MODAL;
    let mut with_dialog = main.clone();
    with_dialog.push(dialog);
    let open = m.observe(W, "w1", &window(with_dialog), &since(&first.version));
    assert!(
        open.text.contains("dialog \"Confirm\" modal"),
        "{}",
        open.text
    );
    assert!(open.text.contains("(behind modal)"), "{}", open.text);
    assert!(
        open.removed.is_empty(),
        "hidden is not removed: {}",
        open.text
    );
    assert_eq!(open.hidden.len(), 2);
    let closed = m.observe(W, "w1", &window(main), &since(&open.version));
    assert_eq!(closed.back, open.hidden, "{}", closed.text);
}

#[test]
fn background_first_seen_behind_a_modal_is_sent_when_it_closes() {
    let mut m = Memory::new(0);
    let main = vec![button("Open", "o")];
    let mut dialog = node(Role::Dialog, "Confirm", "d", vec![button("OK", "ok")]);
    dialog.flags = Flags::MODAL;
    let mut with_dialog = main.clone();
    with_dialog.push(dialog);
    let first = m.observe(W, "w1", &window(with_dialog), &Query::default());
    assert!(!first.text.contains("\"Open\""), "{}", first.text);
    let o = m.observe(W, "w1", &window(main), &since(&first.version));
    assert!(o.text.contains("button \"Open\""), "{}", o.text);
}

#[test]
fn identity_survives_reorder_and_backend_key_churn() {
    let mut m = Memory::new(0);
    let a = window(vec![button("One", "1"), button("Two", "2")]);
    let first = m.observe(W, "w1", &a, &Query::default());
    let reordered = window(vec![button("Two", "2"), button("One", "1")]);
    let o = m.observe(W, "w1", &reordered, &since(&first.version));
    assert!(o.text.ends_with("no change"), "{}", o.text);
    // The app rebuilt its tree: every backend key changed.
    let rebuilt = window(vec![button("Two", "20"), button("One", "10")]);
    let o = m.observe(W, "w1", &rebuilt, &since(&o.version));
    assert!(o.text.ends_with("no change"), "{}", o.text);
}

#[test]
fn a_search_does_not_swallow_later_removals() {
    let mut m = Memory::new(0);
    let a = window(vec![button("Keep", "k"), button("Doomed", "d")]);
    let first = m.observe(W, "w1", &a, &Query::default());
    let doomed = ref_of(&first.text, "Doomed");
    let b = window(vec![button("Keep", "k")]);
    let found = m.observe(
        W,
        "w1",
        &b,
        &Query {
            q: Some("keep".into()),
            ..Default::default()
        },
    );
    assert!(m.line(W, doomed).is_none(), "lookup uses the latest read");
    let o = m.observe(W, "w1", &b, &since(&found.version));
    assert_eq!(o.removed, vec![doomed], "{}", o.text);
}

/// Replaying every delta over the first full state must reproduce what the
/// server believes the caller knows.
#[test]
fn deltas_replay_to_the_same_state() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }
    for seed in 1..200u64 {
        let mut rng = Rng(seed * 0x9E37_79B9);
        let mut m = Memory::new(seed);
        let mut elements: Vec<(u64, u64)> = (0..rng.next(12)).map(|i| (i, 0)).collect();
        let mut next_id = 100;
        let mut modal = false;
        let mut model: BTreeMap<u32, String> = BTreeMap::new();
        let mut hidden: BTreeMap<u32, String> = BTreeMap::new();
        let mut version = String::new();
        for _step in 0..25 {
            let mut children: Vec<Node> = elements
                .iter()
                .map(|(id, v)| edit(&format!("f{id}"), &format!("k{id}"), &v.to_string()))
                .collect();
            if modal {
                let mut d = node(Role::Dialog, "D", "dlg", vec![button("OK", "ok")]);
                d.flags = Flags::MODAL;
                children.push(d);
            }
            let budget = if rng.next(3) == 0 { 60 } else { 4000 };
            let query = Query {
                since: (!version.is_empty()).then(|| version.clone()),
                budget,
                ..Default::default()
            };
            let o = m.observe(W, "w1", &window(children), &query);
            if o.target == Target::Full {
                model.clear();
                hidden.clear();
            }
            for r in &o.removed {
                model.remove(r);
                hidden.remove(r);
            }
            for r in &o.hidden {
                if let Some(b) = model.remove(r) {
                    hidden.insert(*r, b);
                }
            }
            for r in &o.back {
                let b = hidden.remove(r).expect("back refers to a hidden ref");
                model.insert(*r, b);
            }
            for (r, b) in &o.printed {
                hidden.remove(r);
                model.insert(*r, b.clone());
            }
            version = o.version.clone();

            let truth = m.known_visible(W);
            for (r, body) in &truth {
                assert_eq!(
                    model.get(r),
                    Some(body),
                    "seed {seed}: ref {r} diverged\n{}",
                    o.text
                );
            }
            if budget == 4000 && o.target == Target::Delta {
                for r in model.keys() {
                    assert!(
                        truth.contains_key(r),
                        "seed {seed}: stale ref {r}\n{}",
                        o.text
                    );
                }
            }

            match rng.next(5) {
                0 => {
                    elements.push((next_id, 0));
                    next_id += 1;
                }
                1 if !elements.is_empty() => {
                    let i = rng.next(elements.len() as u64) as usize;
                    elements.remove(i);
                }
                2 if !elements.is_empty() => {
                    let i = rng.next(elements.len() as u64) as usize;
                    elements[i].1 += 1;
                }
                3 => modal = !modal,
                _ => {}
            }
        }
    }
}

#[test]
fn link_addresses_are_shown_only_for_the_link_asked_about() {
    let mut link = button("Rice", "2");
    link.role = Role::Link;
    link.value = Some("https://example.org/a/very/long/address".into());
    let root = window(vec![link]);
    let mut m = Memory::new(7);
    let o = m.observe(W, "w1", &root, &Query::default());
    assert!(o.text.contains("link \"Rice\""), "{}", o.text);
    assert!(!o.text.contains("example.org"), "{}", o.text);
    let r = ref_of(&o.text, "Rice");
    let asked = m.observe(
        W,
        "w1",
        &root,
        &Query {
            at: Some(r),
            ..Default::default()
        },
    );
    assert!(
        asked
            .text
            .contains("->https://example.org/a/very/long/address"),
        "{}",
        asked.text
    );
    // A link with no name has only its address to go by.
    let mut nameless = button("", "3");
    nameless.role = Role::Link;
    nameless.value = Some("https://example.org/picture".into());
    let other = Memory::new(8).observe(W, "w1", &window(vec![nameless]), &Query::default());
    assert!(other.text.contains("example.org/picture"), "{}", other.text);
    // Searching still finds it by its address.
    let found = m.observe(
        W,
        "w1",
        &root,
        &Query {
            q: Some("very/long".into()),
            ..Default::default()
        },
    );
    assert!(found.text.contains("link \"Rice\""), "{}", found.text);
}

#[test]
fn sentences_split_into_pieces_are_joined_even_off_screen() {
    let away = |mut node: Node| {
        node.flags = Flags::OFFSCREEN;
        node
    };
    let mut section = node(
        Role::Group,
        "Nutrition",
        "g",
        vec![
            away(text("A serving of", "1")),
            away(text("44 g", "2")),
            away(text("has 96 calories.", "3")),
        ],
    );
    section.flags = Flags::OFFSCREEN;
    let root = window(vec![section]);
    let o = Memory::new(7).observe(
        W,
        "w1",
        &root,
        &Query {
            q: Some("calories".into()),
            ..Default::default()
        },
    );
    assert!(
        o.text.contains("\"A serving of 44 g has 96 calories.\""),
        "{}",
        o.text
    );
}
