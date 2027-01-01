//! What the caller has already been told about each window, so later reads can
//! send only what changed.
//!
//! Every observation gets a version id. A delta is produced only against a
//! version that is still held; otherwise the full state is sent and says why.

use crate::compact::{compact, Options};
use crate::model::{Flags, Node, Rect, Role};
use crate::refs::RefTable;
use crate::render::{self, Line};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;

pub const DEFAULT_BUDGET: usize = 1200;
const HISTORY: usize = 8;

#[derive(Clone, Debug)]
pub struct Query {
    pub since: Option<String>,
    /// Only elements whose name, value or role contains this text.
    pub q: Option<String>,
    /// Only this element and what is inside it, including off-screen items.
    pub at: Option<u32>,
    /// Approximate output token limit.
    pub budget: usize,
    /// List what Tab reaches, in order, with presses from the focus.
    pub tabs: bool,
}

impl Default for Query {
    fn default() -> Self {
        Query {
            since: None,
            q: None,
            at: None,
            budget: DEFAULT_BUDGET,
            tabs: false,
        }
    }
}

/// Which part of a window an observation covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Full,
    Delta,
    Search,
}

#[derive(Debug)]
pub struct Observation {
    pub text: String,
    pub version: String,
    pub target: Target,
    /// Lines printed with their content: (ref, body).
    pub printed: Vec<(u32, String)>,
    pub removed: Vec<u32>,
    pub hidden: Vec<u32>,
    pub back: Vec<u32>,
}

#[derive(Debug)]
struct Snapshot {
    id: String,
    lines: Vec<Line>,
    known: Known,
}

/// What the caller has been told: `Some(body)` is the content last sent for a
/// ref, `None` marks a new element that did not fit the budget and is still owed.
type Known = HashMap<u32, Option<String>>;

#[derive(Debug, Default)]
struct Window {
    refs: RefTable,
    history: VecDeque<Snapshot>,
    /// Every element of the latest read, used to resolve refs. After a search
    /// it includes off-screen elements.
    current: Vec<Line>,
    /// Where the latest read has something to see.
    taken: Vec<Rect>,
}

#[derive(Debug)]
pub struct Memory {
    counter: u64,
    windows: HashMap<u64, Window>,
}

const MOST_TAKEN: usize = 500;

fn taken(root: &Node) -> Vec<Rect> {
    // On a web page only the page itself: the largest document.
    fn page<'a>(node: &'a Node, best: &mut Option<&'a Node>) {
        let size = |n: &Node| i64::from(n.rect.w) * i64::from(n.rect.h);
        let larger = best.is_none_or(|b| size(node) > size(b));
        if node.role == Role::Document && !node.children.is_empty() && larger {
            *best = Some(node);
        }
        node.children.iter().for_each(|n| page(n, best));
    }
    fn gather(node: &Node, out: &mut Vec<Rect>) {
        let seen = !node.flags.has(Flags::OFFSCREEN) && !node.rect.is_empty();
        let inked = match node.role {
            Role::Text => node.children.is_empty() && !node.name.trim().is_empty(),
            Role::Link
            | Role::Button
            | Role::SplitButton
            | Role::Edit
            | Role::Combo
            | Role::Spinner
            | Role::Check
            | Role::Radio
            | Role::Tab
            | Role::MenuItem => true,
            _ => false,
        };
        if seen && inked && out.len() < MOST_TAKEN {
            let mut r = node.rect;
            // Its words are beside it, and browsers often leave them out.
            if matches!(node.role, Role::Check | Role::Radio) && r.w < 2 * r.h {
                r.w += r.h * (node.name.trim().chars().count().min(60) as i32 * 6 + 5) / 10;
            }
            out.push(r);
        }
        node.children.iter().for_each(|n| gather(n, out));
    }
    let (mut best, mut out) = (None, Vec::new());
    page(root, &mut best);
    gather(best.unwrap_or(root), &mut out);
    out
}

fn base36(mut n: u64) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

impl Memory {
    /// `seed` should differ between processes, so a version id from an earlier
    /// run is not mistaken for one of ours.
    pub fn new(seed: u64) -> Self {
        Memory {
            counter: 1296 + seed % 40_000,
            windows: HashMap::new(),
        }
    }

    pub fn latest(&self, window: u64) -> Option<&str> {
        self.windows
            .get(&window)?
            .history
            .back()
            .map(|s| s.id.as_str())
    }

    /// Every element of the latest read.
    pub fn lines(&self, window: u64) -> &[Line] {
        self.windows
            .get(&window)
            .map_or(&[][..], |w| w.current.as_slice())
    }

    /// The element currently behind a ref, if it still exists.
    pub fn line(&self, window: u64, r: u32) -> Option<&Line> {
        self.windows.get(&window)?.current.iter().find(|l| l.r == r)
    }

    /// For a ref that disappeared: a current element with the same role and name.
    pub fn suggest(&self, window: u64, r: u32) -> Option<u32> {
        let w = self.windows.get(&window)?;
        let old = w
            .history
            .iter()
            .rev()
            .find_map(|s| s.lines.iter().find(|l| l.r == r))?;
        let mut matches = w.current.iter().filter(|l| {
            !l.hidden && l.node.role == old.node.role && l.node.name == old.node.name && l.r != r
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first.r)
    }

    /// Content of every visible line the caller currently knows about.
    pub fn known_visible(&self, window: u64) -> BTreeMap<u32, String> {
        let Some(s) = self.windows.get(&window).and_then(|w| w.history.back()) else {
            return BTreeMap::new();
        };
        s.lines
            .iter()
            .filter(|l| !l.hidden && matches!(s.known.get(&l.r), Some(Some(_))))
            .map(|l| (l.r, l.body.clone()))
            .collect()
    }

    pub fn forget(&mut self, window: u64) {
        self.windows.remove(&window);
    }

    /// Updates what refs resolve to without reporting anything, so a batch of
    /// actions can follow the UI while the caller's baseline stays put.
    pub fn refresh(&mut self, window: u64, root: &Node) {
        let w = self.windows.entry(window).or_default();
        let wide = Options {
            include_offscreen: true,
            max_items: usize::MAX,
        };
        w.current = render::lines(&compact(root, &wide), &mut w.refs);
        w.taken = taken(root);
    }

    /// Where the window has words or controls, as it was last refreshed. From
    /// before pieces of text are joined, which keeps only the place of the first.
    pub fn taken(&self, window: u64) -> &[Rect] {
        self.windows.get(&window).map_or(&[], |w| &w.taken)
    }

    /// Like [`Memory::refresh`]; also a number that stands for what an
    /// observation would show, to compare with [`Memory::print_of`].
    pub fn refresh_print(&mut self, window: u64, root: &Node) -> u64 {
        let w = self.windows.entry(window).or_default();
        let now = print(&render::lines(
            &compact(root, &Options::default()),
            &mut w.refs,
        ));
        self.refresh(window, root);
        now
    }

    /// The same number for a version still held.
    pub fn print_of(&self, window: u64, version: &str) -> Option<u64> {
        let w = self.windows.get(&window)?;
        w.history
            .iter()
            .find(|s| s.id == version)
            .map(|s| print(&s.lines))
    }

    /// Expected Tab presses from the focused element to `r`, negative for
    /// Shift+Tab, by the order of Tab-reachable elements in the tree. An
    /// estimate: apps can order Tab differently.
    pub fn tab_distance(&self, window: u64, r: u32) -> Option<i32> {
        let w = self.windows.get(&window)?;
        tab_distance(&w.current, r)
    }

    /// Whether any current element's name or value contains `needle`.
    pub fn contains_text(&self, window: u64, needle: &str) -> bool {
        let needle = needle.to_lowercase();
        self.windows.get(&window).is_some_and(|w| {
            w.current.iter().filter(|l| !l.hidden).any(|l| {
                l.node.name.to_lowercase().contains(&needle)
                    || (!l.node.flags.has(crate::model::Flags::PASSWORD)
                        && l.node
                            .value
                            .as_deref()
                            .is_some_and(|v| v.to_lowercase().contains(&needle)))
            })
        })
    }

    /// Records a fresh read of a window and describes it as requested.
    pub fn observe(
        &mut self,
        window: u64,
        header: &str,
        root: &Node,
        query: &Query,
    ) -> Observation {
        self.counter += 1;
        let id = base36(self.counter);
        let w = self.windows.entry(window).or_default();
        let lines = render::lines(&compact(root, &Options::default()), &mut w.refs);

        let search = query.q.is_some() || query.at.is_some() || query.tabs;
        let (observation, baseline, known, current) = if search {
            let wide = Options {
                include_offscreen: true,
                max_items: usize::MAX,
            };
            let expanded = render::lines(&compact(root, &wide), &mut w.refs);
            let observation = if query.tabs {
                tab_order(header, &id, &expanded, query.budget)
            } else {
                find(header, &id, &expanded, query)
            };
            // A search shows a few lines. It must not become the new baseline,
            // or later deltas would miss what changed outside those lines.
            let (baseline, mut known) = match w.history.back() {
                Some(s) => (s.lines.clone(), s.known.clone()),
                None => (lines, Known::new()),
            };
            let covered: HashSet<u32> = baseline.iter().map(|l| l.r).collect();
            known.extend(
                observation
                    .printed
                    .iter()
                    .filter(|p| covered.contains(&p.0))
                    .map(|p| (p.0, Some(p.1.clone()))),
            );
            (observation, baseline, known, expanded)
        } else {
            let base = query
                .since
                .as_deref()
                .and_then(|v| w.history.iter().find(|s| s.id == v));
            let (observation, known) = match base {
                Some(base) => delta(header, &id, base, &lines, query.budget),
                None => {
                    let note = query
                        .since
                        .as_deref()
                        .map(|v| format!("base {v} not held, full state"));
                    full(header, &id, &lines, query.budget, note.as_deref())
                }
            };
            (observation, lines.clone(), known, lines)
        };

        w.current = current;
        w.history.push_back(Snapshot {
            id,
            lines: baseline,
            known,
        });
        while w.history.len() > HISTORY {
            w.history.pop_front();
        }
        observation
    }
}

/// Stands for what these lines say; differs when that does.
fn print(lines: &[Line]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for line in lines {
        (line.r, &line.body, line.hidden).hash(&mut hasher);
    }
    hasher.finish()
}

fn focus_note(lines: &[Line]) -> String {
    lines
        .iter()
        .find(|l| !l.hidden && l.node.flags.has(crate::model::Flags::FOCUSED))
        .map(|l| format!(" foc={}", l.r))
        .unwrap_or_default()
}

fn full(
    header: &str,
    id: &str,
    lines: &[Line],
    budget: usize,
    note: Option<&str>,
) -> (Observation, Known) {
    let visible: Vec<u32> = lines.iter().filter(|l| !l.hidden).map(|l| l.r).collect();
    let chosen = render::select(lines, &visible, budget);
    let mut text = format!("{header} v={id}{}", focus_note(lines));
    if let Some(note) = note {
        let _ = write!(text, " ({note})");
    }
    let mut printed = Vec::new();
    for line in lines.iter().filter(|l| chosen.contains(&l.r)) {
        text.push('\n');
        text.push_str(&line.text());
        printed.push((line.r, line.body.clone()));
    }
    let hidden: Vec<u32> = lines.iter().filter(|l| l.hidden).map(|l| l.r).collect();
    if !hidden.is_empty() {
        let _ = write!(text, "\nhidden {} (behind modal)", render::ranges(&hidden));
    }
    let omitted = visible.len() - chosen.len();
    if omitted > 0 {
        let _ = write!(
            text,
            "\n… {omitted} more lines (use q= or at=, or raise budget)"
        );
    }
    if lines.is_empty() {
        text.push_str("\n(no accessible elements; use look)");
    }
    let observation = Observation {
        text,
        version: id.to_string(),
        target: Target::Full,
        printed,
        removed: Vec::new(),
        hidden,
        back: Vec::new(),
    };
    let known = observation
        .printed
        .iter()
        .map(|(r, body)| (*r, Some(body.clone())))
        .collect();
    (observation, known)
}

fn delta(
    header: &str,
    id: &str,
    base: &Snapshot,
    lines: &[Line],
    budget: usize,
) -> (Observation, Known) {
    let before: HashMap<u32, &Line> = base.lines.iter().map(|l| (l.r, l)).collect();
    let now: HashMap<u32, &Line> = lines.iter().map(|l| (l.r, l)).collect();

    let seen = |r: u32| matches!(base.known.get(&r), Some(Some(_)));
    let mut upsert = Vec::new();
    let mut back = Vec::new();
    for line in lines.iter().filter(|l| !l.hidden) {
        let old = before.get(&line.r);
        match base.known.get(&line.r) {
            // Compare with what was sent, not with the last read: the element
            // may have changed while hidden or while it did not fit.
            Some(Some(sent)) => {
                if *sent != line.body {
                    upsert.push(line.r);
                } else if old.is_some_and(|o| o.hidden) {
                    back.push(line.r);
                }
            }
            Some(None) => upsert.push(line.r),
            None => {
                let news = match old {
                    None => true,
                    Some(o) => o.hidden || (o.body != line.body && line.priority == 0),
                };
                if news {
                    upsert.push(line.r);
                }
            }
        }
    }
    let mut removed = Vec::new();
    let mut hidden = Vec::new();
    for old in base.lines.iter().filter(|l| seen(l.r)) {
        match now.get(&old.r) {
            None => removed.push(old.r),
            Some(line) if line.hidden && !old.hidden => hidden.push(old.r),
            Some(_) => {}
        }
    }

    // When most of the window is new, a plain listing is shorter than a diff.
    let visible = lines.iter().filter(|l| !l.hidden).count();
    if upsert.len() > 10 && upsert.len() * 10 > visible * 6 {
        return full(header, id, lines, budget, Some("large change, full state"));
    }

    let chosen = render::select(lines, &upsert, budget);
    let mut text = format!("{header} v={}>{id}{}", base.id, focus_note(lines));
    let mut printed = Vec::new();
    for line in lines.iter().filter(|l| chosen.contains(&l.r)) {
        let new = !seen(line.r);
        let _ = write!(text, "\n{} {}", if new { '+' } else { '~' }, line.text());
        if let Some(parent) = line.parent {
            if new && !chosen.contains(&parent) {
                let _ = write!(text, " ^{parent}");
            }
        }
        printed.push((line.r, line.body.clone()));
    }
    if !removed.is_empty() {
        let _ = write!(text, "\n- {}", render::ranges(&removed));
    }
    if !hidden.is_empty() {
        let _ = write!(text, "\nhidden {} (behind modal)", render::ranges(&hidden));
    }
    if !back.is_empty() {
        let _ = write!(text, "\nback {}", render::ranges(&back));
    }
    let omitted = upsert.len() - chosen.len();
    if omitted > 0 {
        let _ = write!(text, "\n… {omitted} more changed lines (call state)");
    }
    if upsert.is_empty() && removed.is_empty() && hidden.is_empty() && back.is_empty() {
        text.push_str(" no change");
    }

    let mut known = base.known.clone();
    for (r, body) in &printed {
        known.insert(*r, Some(body.clone()));
    }
    // New elements that did not fit stay owed. Changed ones keep their old
    // entry, so the mismatch makes the next delta send them.
    for r in &upsert {
        if !chosen.contains(r) {
            known.entry(*r).or_insert(None);
        }
    }
    known.retain(|r, _| now.contains_key(r));
    let observation = Observation {
        text,
        version: id.to_string(),
        target: Target::Delta,
        printed,
        removed,
        hidden,
        back,
    };
    (observation, known)
}

fn find(header: &str, id: &str, lines: &[Line], query: &Query) -> Observation {
    let by_ref: HashMap<u32, &Line> = lines.iter().map(|l| (l.r, l)).collect();
    let inside = |line: &Line, root: u32| {
        let mut cursor = Some(line.r);
        while let Some(c) = cursor {
            if c == root {
                return true;
            }
            cursor = by_ref.get(&c).and_then(|l| l.parent);
        }
        false
    };
    let needle = query.q.as_deref().map(str::to_lowercase);
    let hits: Vec<u32> = lines
        .iter()
        .filter(|l| !l.hidden)
        .filter(|l| query.at.is_none_or(|root| inside(l, root)))
        .filter(|l| {
            needle.as_deref().is_none_or(|n| {
                l.node.name.to_lowercase().contains(n)
                    || l.node
                        .value
                        .as_deref()
                        .filter(|_| !l.node.flags.has(crate::model::Flags::PASSWORD))
                        .is_some_and(|v| v.to_lowercase().contains(n))
                    || l.node.role.label() == n
            })
        })
        .map(|l| l.r)
        .collect();

    // Matches first for the budget, then the ancestors that locate them.
    let mut chosen = render::select(lines, &hits, query.budget);
    let matched = chosen.len();
    let mut ancestors = Vec::new();
    for r in &chosen {
        let mut cursor = by_ref.get(r).and_then(|l| l.parent);
        while let Some(c) = cursor {
            ancestors.push(c);
            cursor = by_ref.get(&c).and_then(|l| l.parent);
        }
    }
    chosen.extend(ancestors);

    let mut text = format!("{header} v={id}");
    let mut printed = Vec::new();
    for line in lines.iter().filter(|l| chosen.contains(&l.r)) {
        text.push('\n');
        text.push_str(&line.text());
        if query.at == Some(line.r) {
            if let Some(target) = render::link_target(&line.node) {
                let _ = write!(text, " ->{}", render::clean(target, 600));
            }
        }
        printed.push((line.r, line.body.clone()));
    }
    if hits.is_empty() {
        match query.at {
            Some(r) if !by_ref.contains_key(&r) => {
                let _ = write!(text, "\nref {r} no longer exists");
            }
            _ => text.push_str("\nno match"),
        }
    } else if hits.len() > matched {
        let _ = write!(
            text,
            "\n… {} more matches (narrow q= or raise budget)",
            hits.len() - matched
        );
    }
    Observation {
        text,
        version: id.to_string(),
        target: Target::Search,
        printed,
        removed: Vec::new(),
        hidden: Vec::new(),
        back: Vec::new(),
    }
}

/// Elements Tab can reach, in tree order. Hidden ones are left out: Tab stays
/// inside an open dialog. Items of lists, trees, tables, menus and tab strips
/// are reached with the arrow keys once their container has focus.
fn reachable(lines: &[Line]) -> Vec<&Line> {
    use crate::model::{Flags, Role};
    lines
        .iter()
        .filter(|l| !l.hidden && l.node.flags.has(Flags::FOCUSABLE))
        .filter(|l| !l.node.flags.has(Flags::DISABLED))
        .filter(|l| {
            !matches!(
                l.node.role,
                Role::Item | Role::Row | Role::Node | Role::Cell | Role::MenuItem | Role::Tab
            ) || l.node.flags.has(Flags::FOCUSED)
        })
        .collect()
}

fn tab_distance(lines: &[Line], r: u32) -> Option<i32> {
    let order = reachable(lines);
    let to = order.iter().position(|l| l.r == r)? as i32;
    let from = order
        .iter()
        .position(|l| l.node.flags.has(crate::model::Flags::FOCUSED))
        .map_or(-1, |i| i as i32);
    Some(to - from)
}

fn tab_order(header: &str, id: &str, lines: &[Line], budget: usize) -> Observation {
    let order = reachable(lines);
    let focused = order
        .iter()
        .position(|l| l.node.flags.has(crate::model::Flags::FOCUSED));
    let mut text = format!(
        "{header} v={id} (Tab order, presses from focus; estimates: `tab <ref>` goes there and checks)"
    );
    if focused.is_none() {
        text.push_str(
            "\nnothing has focus yet, so counts may be one short; `tab <ref>` checks and corrects",
        );
    }
    let mut printed = Vec::new();
    let mut used = 0;
    // Nearest first, so a tight budget keeps what is cheapest to reach.
    let mut chosen: Vec<(i32, &Line)> = order
        .iter()
        .enumerate()
        .map(|(i, l)| (i as i32 - focused.map_or(-1, |f| f as i32), *l))
        .collect();
    chosen.sort_by_key(|(d, _)| d.abs());
    let mut kept = Vec::new();
    for (d, line) in chosen {
        let cost = render::tokens(&line.body) + 2;
        if used + cost > budget {
            break;
        }
        used += cost;
        kept.push((d, line));
    }
    let left = order.len() - kept.len();
    kept.sort_by_key(|(d, _)| *d);
    for (d, line) in kept {
        let _ = write!(text, "\n{d:+} {} {}", line.r, line.body);
        printed.push((line.r, line.body.clone()));
    }
    if order.is_empty() {
        text.push_str("\nnothing here is reachable with Tab");
    } else if left > 0 {
        let _ = write!(text, "\n… {left} more (raise budget)");
    }
    Observation {
        text,
        version: id.to_string(),
        target: Target::Search,
        printed,
        removed: Vec::new(),
        hidden: Vec::new(),
        back: Vec::new(),
    }
}
