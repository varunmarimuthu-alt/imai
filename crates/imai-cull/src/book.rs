// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The marks book: each photo's decision, star rating and colour label, with undo and redo for
//! single actions and batches. Pure data, no disk access, so it lives on the UI thread and
//! answers instantly; the writer thread ([`crate::worker`]) makes the output folder match it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::xmp::Label;

/// A culling decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum Decision {
    /// Keep: copied to `Picks/`.
    Pick,
    /// Reject: copied to `Rejects/` only when the user asks for rejects to be copied.
    Reject,
}

/// Everything the user can set on a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Marks {
    /// Pick, reject, or unmarked (`None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// 0 (none) to 5 stars.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rating: u8,
    /// Colour label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if passes a reference
fn is_zero(v: &u8) -> bool {
    *v == 0
}

impl Marks {
    /// Nothing set.
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// The marks with one edit applied.
    #[must_use]
    pub fn with(mut self, edit: Edit) -> Self {
        match edit {
            Edit::Decide(d) => self.decision = d,
            Edit::Rate(r) => self.rating = r.min(5),
            Edit::Label(l) => self.label = l,
            Edit::Set(m) => self = m,
        }
        self
    }
}

/// One change to a photo's marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Pick, reject or unmark.
    Decide(Option<Decision>),
    /// 0–5 stars.
    Rate(u8),
    /// Set or clear the label.
    Label(Option<Label>),
    /// Replace all marks (used by undo and when restoring).
    Set(Marks),
}

/// Which file a photo is: its path relative to the opened folder, its size and, when known, its
/// capture time. A mark belongs to that file only: another card's `DSC_0001.NEF` at the same
/// path, with another size or time, starts unmarked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhotoKey {
    /// Relative path, `/`-separated.
    pub rel: String,
    /// Size in bytes.
    pub bytes: u64,
    /// Capture time as read from the file (`YYYY-MM-DDTHH:MM:SS`), if it has one.
    pub captured: Option<String>,
}

/// The key a photo is filed under: its relative path and size (`DCIM/DSC_0001.NEF|52428800`).
/// Two cards' `DSC_0001.NEF` at the same path have different sizes, so they never share an
/// entry, a ledger record or a copy.
pub fn photo_id(rel: &str, bytes: u64) -> String {
    format!("{rel}|{bytes}")
}

/// The relative path of a photo id (everything before the last `|`).
pub fn rel_of(id: &str) -> &str {
    match id.rsplit_once('|') {
        Some((rel, n)) if n.bytes().all(|b| b.is_ascii_digit()) && !n.is_empty() => rel,
        _ => id,
    }
}

/// Whether `id` is already a photo id rather than an older path-only key.
pub fn is_photo_id(id: &str) -> bool {
    rel_of(id).len() != id.len()
}

impl PhotoKey {
    /// The id this photo is filed under.
    pub fn id(&self) -> String {
        photo_id(&self.rel, self.bytes)
    }
}

/// What the book keeps for one photo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Size when marked.
    pub bytes: u64,
    /// Capture time when marked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured: Option<String>,
    /// The marks.
    #[serde(flatten)]
    pub marks: Marks,
}

impl Entry {
    fn matches(&self, key: &PhotoKey) -> bool {
        self.bytes == key.bytes
            && match (&self.captured, &key.captured) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
    }
}

/// Files entries kept under a path alone under `path|size`.
pub fn rekey<V: HasBytes>(map: BTreeMap<String, V>) -> BTreeMap<String, V> {
    map.into_iter()
        .map(|(k, v)| {
            if is_photo_id(&k) {
                (k, v)
            } else {
                (photo_id(&k, v.bytes()), v)
            }
        })
        .collect()
}

/// Something filed with the size of its photo.
pub trait HasBytes {
    /// The photo's size.
    fn bytes(&self) -> u64;
}

impl HasBytes for Entry {
    fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// One photo's change in an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The photo.
    pub key: PhotoKey,
    /// Marks before.
    pub before: Marks,
    /// Marks after.
    pub after: Marks,
}

/// One undoable step: a single key press, or a batch ("mark all shown as rejects").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// The changes, in order.
    pub changes: Vec<Change>,
}

/// The marks of every photo, with undo and redo.
#[derive(Debug, Clone, Default)]
pub struct Book {
    entries: BTreeMap<String, Entry>,
    undo: Vec<Action>,
    redo: Vec<Action>,
}

/// How many steps undo remembers.
pub const UNDO_DEPTH: usize = 1000;

impl Book {
    /// A book holding `entries` (from a session file), with nothing to undo. Entries filed
    /// under a path alone (older files) are filed under their photo id.
    pub fn from_entries(entries: BTreeMap<String, Entry>) -> Self {
        Self {
            entries: rekey(entries),
            ..Self::default()
        }
    }

    /// Takes in entries this book does not have yet (from the output folder's session), keeping
    /// the undo history. Entries the book already has win; `cleared` ids (unmarked here since)
    /// are not taken.
    pub fn absorb(
        &mut self,
        entries: BTreeMap<String, Entry>,
        cleared: &std::collections::BTreeSet<String>,
    ) {
        for (id, e) in rekey(entries) {
            if !cleared.contains(&id) {
                self.entries.entry(id).or_insert(e);
            }
        }
    }

    /// Every entry, by relative path.
    pub fn entries(&self) -> &BTreeMap<String, Entry> {
        &self.entries
    }

    /// The marks for a photo (empty if it is unmarked or is a different file now).
    pub fn marks(&self, key: &PhotoKey) -> Marks {
        self.entries
            .get(&key.id())
            .filter(|e| e.matches(key))
            .map(|e| e.marks)
            .unwrap_or_default()
    }

    /// Applies one edit to each photo as one undoable action. Photos whose marks do not change
    /// are left out; returns the changes (empty if nothing changed, and then nothing is added
    /// to the undo list).
    pub fn apply(&mut self, edits: impl IntoIterator<Item = (PhotoKey, Edit)>) -> Vec<Change> {
        let mut changes = Vec::new();
        for (key, edit) in edits {
            let before = self.marks(&key);
            let after = before.with(edit);
            if before != after {
                self.set(&key, after);
                changes.push(Change { key, before, after });
            }
        }
        if !changes.is_empty() {
            self.undo.push(Action {
                changes: changes.clone(),
            });
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        changes
    }

    /// Undoes the last action; returns its changes reversed (before and after swapped), or
    /// `None` if there is nothing to undo.
    pub fn undo(&mut self) -> Option<Vec<Change>> {
        let action = self.undo.pop()?;
        let reversed: Vec<Change> = action
            .changes
            .iter()
            .rev()
            .map(|c| Change {
                key: c.key.clone(),
                before: c.after,
                after: c.before,
            })
            .collect();
        for c in &reversed {
            self.set(&c.key, c.after);
        }
        self.redo.push(action);
        Some(reversed)
    }

    /// Redoes the last undone action; returns its changes, or `None`.
    pub fn redo(&mut self) -> Option<Vec<Change>> {
        let action = self.redo.pop()?;
        for c in &action.changes {
            self.set(&c.key, c.after);
        }
        let changes = action.changes.clone();
        self.undo.push(action);
        Some(changes)
    }

    /// Whether there is something to undo / redo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is something to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn set(&mut self, key: &PhotoKey, marks: Marks) {
        if marks.is_empty() {
            self.entries.remove(&key.id());
        } else {
            self.entries.insert(
                key.id(),
                Entry {
                    bytes: key.bytes,
                    captured: key.captured.clone(),
                    marks,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(rel: &str) -> PhotoKey {
        PhotoKey {
            rel: rel.into(),
            bytes: 10,
            captured: Some("2026-12-01T06:00:00".into()),
        }
    }

    #[test]
    fn undo_and_redo_single_and_batch() {
        let mut b = Book::default();
        b.apply([(key("a"), Edit::Decide(Some(Decision::Pick)))]);
        b.apply([(key("a"), Edit::Rate(4))]);
        b.apply([
            (key("a"), Edit::Decide(Some(Decision::Reject))),
            (key("b"), Edit::Decide(Some(Decision::Reject))),
        ]);
        assert_eq!(b.marks(&key("b")).decision, Some(Decision::Reject));
        b.undo();
        assert_eq!(b.marks(&key("a")).decision, Some(Decision::Pick));
        assert_eq!(b.marks(&key("b")), Marks::default());
        b.undo();
        assert_eq!(b.marks(&key("a")).rating, 0);
        b.redo();
        b.redo();
        assert_eq!(b.marks(&key("a")).rating, 4);
        assert_eq!(b.marks(&key("b")).decision, Some(Decision::Reject));
        assert!(b.redo().is_none());
        // A new action clears redo.
        b.undo();
        b.apply([(key("c"), Edit::Label(Some(Label::Red)))]);
        assert!(!b.can_redo());
    }

    #[test]
    fn a_different_file_at_the_same_path_is_unmarked() {
        let mut b = Book::default();
        b.apply([(key("a"), Edit::Decide(Some(Decision::Pick)))]);
        let mut other = key("a");
        other.captured = Some("2026-12-02T06:00:00".into());
        assert_eq!(b.marks(&other), Marks::default());
        other.captured = None;
        other.bytes = 11;
        assert_eq!(b.marks(&other), Marks::default());
    }

    #[test]
    fn no_op_edits_are_not_undo_steps() {
        let mut b = Book::default();
        assert_eq!(b.apply([(key("a"), Edit::Decide(None))]), Vec::new());
        assert!(!b.can_undo());
    }
}
