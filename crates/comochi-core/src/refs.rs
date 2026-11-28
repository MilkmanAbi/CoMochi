//! Small integer references that stay attached to the same element across
//! re-reads, and are never handed to a different element afterwards.

use crate::model::Role;
use std::collections::{HashMap, HashSet};

/// How an element can be recognised again.
#[derive(Clone, Debug)]
pub struct Identity {
    /// Backend identity (UIA RuntimeId); may be empty.
    pub key: String,
    /// Hash of position and labels, for when the backend identity changes.
    pub fingerprint: u64,
    pub role: Role,
}

#[derive(Debug)]
struct Entry {
    key: String,
    fingerprint: u64,
    role: Role,
    seen: u64,
}

/// Entries unseen for this many reads are forgotten.
const KEEP_GENERATIONS: u64 = 64;

#[derive(Debug, Default)]
pub struct RefTable {
    last: u32,
    generation: u64,
    by_key: HashMap<String, u32>,
    by_fingerprint: HashMap<u64, Vec<u32>>,
    entries: HashMap<u32, Entry>,
}

impl RefTable {
    /// Returns one ref per identity, in order.
    pub fn assign(&mut self, ids: &[Identity]) -> Vec<u32> {
        self.generation += 1;
        let mut out = vec![0u32; ids.len()];
        let mut claimed = HashSet::new();

        // 1. Same backend identity and same kind of control.
        for (i, id) in ids.iter().enumerate() {
            if id.key.is_empty() {
                continue;
            }
            if let Some(&r) = self.by_key.get(&id.key) {
                let same_role = self.entries.get(&r).is_some_and(|e| e.role == id.role);
                if same_role && claimed.insert(r) {
                    out[i] = r;
                }
            }
        }

        // 2. Backend identity changed (or absent): match by fingerprint, but
        //    only when there is exactly one possible predecessor, and that
        //    predecessor is not still present under its old identity.
        let present: HashSet<&str> = ids.iter().map(|i| i.key.as_str()).collect();
        for (i, id) in ids.iter().enumerate() {
            if out[i] != 0 {
                continue;
            }
            let Some(candidates) = self.by_fingerprint.get(&id.fingerprint) else {
                continue;
            };
            let mut matches = candidates.iter().copied().filter(|r| {
                !claimed.contains(r)
                    && self.entries.get(r).is_some_and(|e| {
                        e.role == id.role
                            && (e.key.is_empty()
                                || e.key == id.key
                                || !present.contains(e.key.as_str()))
                    })
            });
            if let (Some(r), None) = (matches.next(), matches.next()) {
                claimed.insert(r);
                out[i] = r;
            }
        }

        // 3. Everything else is new.
        for slot in out.iter_mut() {
            if *slot == 0 {
                self.last += 1;
                *slot = self.last;
            }
        }

        for (i, id) in ids.iter().enumerate() {
            self.remember(out[i], id);
        }
        self.forget_old();
        out
    }

    fn remember(&mut self, r: u32, id: &Identity) {
        if let Some(old) = self.entries.get(&r) {
            if old.key != id.key && self.by_key.get(&old.key) == Some(&r) {
                self.by_key.remove(&old.key);
            }
            if old.fingerprint != id.fingerprint {
                if let Some(list) = self.by_fingerprint.get_mut(&old.fingerprint) {
                    list.retain(|&x| x != r);
                }
            }
        }
        if !id.key.is_empty() {
            self.by_key.insert(id.key.clone(), r);
        }
        let list = self.by_fingerprint.entry(id.fingerprint).or_default();
        if !list.contains(&r) {
            list.push(r);
        }
        self.entries.insert(
            r,
            Entry {
                key: id.key.clone(),
                fingerprint: id.fingerprint,
                role: id.role,
                seen: self.generation,
            },
        );
    }

    fn forget_old(&mut self) {
        let now = self.generation;
        let stale: Vec<u32> = self
            .entries
            .iter()
            .filter(|(_, e)| now - e.seen > KEEP_GENERATIONS)
            .map(|(&r, _)| r)
            .collect();
        for r in stale {
            if let Some(e) = self.entries.remove(&r) {
                if self.by_key.get(&e.key) == Some(&r) {
                    self.by_key.remove(&e.key);
                }
                if let Some(list) = self.by_fingerprint.get_mut(&e.fingerprint) {
                    list.retain(|&x| x != r);
                }
            }
        }
    }
}
