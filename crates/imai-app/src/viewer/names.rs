// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The picks to name, grouped by moment.

use std::collections::HashMap;
use std::sync::Arc;

use imai_cull::book::Decision;

use super::Viewer;
use crate::naming::{Entry, Name, Outcome, Task};
use crate::session;

/// The picks of one moment. They get one name, unless the user has given some of them another:
/// then each name is a row, and those without one are a row of their own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// The picks (indexes), sharpest first.
    pub frames: Vec<usize>,
    /// Their ids, in the same order.
    pub ids: Vec<String>,
}

/// The rows and what they were worked out from.
pub(super) type CachedRows = Option<([u64; 4], Arc<Vec<Row>>)>;

impl Viewer {
    /// The picks by moment, in the filmstrip's order of time. Photos hidden by a setting are
    /// not picks the user can see, so they are left out.
    pub fn name_rows(&mut self) -> Arc<Vec<Row>> {
        let key = [
            self.cull.generation,
            self.analysis.generation,
            self.sort_generation,
            self.names.generation,
        ];
        if let Some((k, rows)) = &self.rows
            && *k == key
        {
            return Arc::clone(rows);
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut by_moment: HashMap<usize, usize> = HashMap::new();
        for (i, p) in self.lib.photos.iter().enumerate() {
            if self.cull.decision(p) != Some(Decision::Pick) {
                continue;
            }
            // Not worked out yet: a row of its own.
            let at = match self.analysis.place(i) {
                Some(place) => *by_moment.entry(place.moment).or_insert(rows.len()),
                None => rows.len(),
            };
            if at == rows.len() {
                rows.push(Row::default());
            }
            rows[at].frames.push(i);
        }
        let mut rows: Vec<Row> = rows.into_iter().flat_map(|r| self.by_name(r)).collect();
        for r in &mut rows {
            r.frames.sort_by_key(|&i| {
                self.analysis
                    .place(i)
                    .and_then(|p| p.rank)
                    .unwrap_or(usize::MAX)
            });
            r.ids = r
                .frames
                .iter()
                .filter_map(|&i| self.lib.photos.get(i))
                .map(session::photo_id)
                .collect();
        }
        let rows = Arc::new(rows);
        self.rows = Some((key, Arc::clone(&rows)));
        rows
    }

    /// Splits a moment whose photos the user has given different names (a larger burst gap can
    /// join two moments that were named apart).
    fn by_name(&self, row: Row) -> Vec<Row> {
        // The name the user gave a photo; or that it is none of the others', and has none yet.
        let mut parts: Vec<(Option<Option<&Name>>, Row)> = Vec::new();
        for &i in &row.frames {
            let name = self
                .lib
                .photos
                .get(i)
                .and_then(|p| self.names.get(&session::photo_id(p)))
                .filter(|e| e.confirmed.is_some() || e.apart)
                .map(|e| e.confirmed.as_ref());
            match parts.iter_mut().find(|(n, _)| *n == name) {
                Some((_, r)) => r.frames.push(i),
                None => parts.push((
                    name,
                    Row {
                        frames: vec![i],
                        ids: Vec::new(),
                    },
                )),
            }
        }
        if parts.iter().filter(|(n, _)| n.is_some()).count() < 2 {
            return vec![row];
        }
        parts.into_iter().map(|(_, r)| r).collect()
    }

    /// The moments not named yet, those that could not be read last time included (or all,
    /// `again`), ready for a run. Confirmed ones are left.
    pub fn name_tasks(&mut self, again: bool) -> Vec<Task> {
        let rows = self.name_rows();
        rows.iter()
            .filter(|r| match self.names.of_moment(&r.ids) {
                None => true,
                Some(e) => e.confirmed.is_none() && (again || e.outcome == Outcome::Unreadable),
            })
            .map(|r| Task {
                ids: r.ids.clone(),
                paths: r
                    .frames
                    .iter()
                    .filter_map(|&i| self.lib.photos.get(i))
                    .map(|p| p.path.clone())
                    .collect(),
            })
            .collect()
    }

    /// The rows the user has yet to name: Imai is not sure of them, or never looked.
    pub fn unnamed_rows(&mut self) -> Vec<usize> {
        let rows = self.name_rows();
        let open = |r: &Row| {
            let e = self.names.of_moment(&r.ids);
            e.is_none_or(|e| e.confirmed.is_none() && e.outcome != Outcome::Sure)
        };
        (0..rows.len()).filter(|&i| open(&rows[i])).collect()
    }

    /// Whether there are picks that were never looked at for a name.
    pub fn has_unlooked(&mut self) -> bool {
        let rows = self.name_rows();
        rows.iter().any(|r| self.names.of_moment(&r.ids).is_none())
    }

    /// Keepers picked since the shoot was sorted.
    pub fn new_picks(&mut self) -> Vec<usize> {
        let rows = self.name_rows();
        let all = rows.iter().flat_map(|r| r.frames.iter().zip(&r.ids));
        let mut new: Vec<usize> = all
            .filter(|(_, id)| self.names.is_unsettled(id))
            .map(|(&i, _)| i)
            .collect();
        new.sort_unstable();
        new
    }

    /// Everything kept was looked at and filed: from now on, other picks are new.
    pub fn settle_names(&mut self) {
        if self.has_unlooked() {
            return;
        }
        let rows = self.name_rows();
        let ids = rows.iter().flat_map(|r| r.ids.iter().cloned()).collect();
        self.names.settle(ids);
    }

    /// Whether photo `i` is a keeper that came after the shoot was sorted.
    pub fn is_new(&self, i: usize) -> bool {
        let p = self.lib.photos.get(i);
        p.is_some_and(|p| self.names.is_new(&session::photo_id(p)))
    }

    /// The row of the photo shown, if it is a pick.
    pub fn name_row_here(&mut self) -> Option<usize> {
        let cur = self.cur;
        self.name_rows()
            .iter()
            .position(|r| r.frames.contains(&cur))
    }

    /// Goes to a row's sharpest pick.
    pub fn go_to_name_row(&mut self, row: usize) {
        if let Some(&i) = self.name_rows().get(row).and_then(|r| r.frames.first()) {
            self.go(i);
        }
    }

    /// The next row up or down from the photo shown.
    pub fn step_name_row(&mut self, down: bool) {
        let rows = self.name_rows();
        let to = match rows.iter().position(|r| r.frames.contains(&self.cur)) {
            Some(i) if down => i + 1,
            Some(i) => i.saturating_sub(1),
            // Not on a pick: the nearest one that way.
            None if down => rows
                .iter()
                .position(|r| r.frames.iter().all(|&f| f > self.cur))
                .unwrap_or(rows.len()),
            None => rows
                .iter()
                .rposition(|r| r.frames.iter().all(|&f| f < self.cur))
                .unwrap_or(0),
        };
        self.go_to_name_row(to.min(rows.len().saturating_sub(1)));
    }

    /// Gives the shown photo's moment a name, and goes on to the next one that needs a look.
    pub fn confirm_name(&mut self, name: Name) {
        let rows = self.name_rows();
        let Some(at) = self.name_row_here() else {
            return;
        };
        self.names.confirm(&rows[at].ids, Some(name));
        let needs = |r: &Row| self.names.of_moment(&r.ids).is_some_and(Entry::to_check);
        let next = rows
            .iter()
            .enumerate()
            .cycle()
            .skip(at + 1)
            .take(rows.len())
            .find(|(_, r)| needs(r))
            .and_then(|(_, r)| r.frames.first().copied());
        // By photo: naming may have joined two rows.
        if let Some(i) = next {
            self.go(i);
        }
    }

    /// Confirms every sure suggestion as it is. Returns how many moments.
    pub fn confirm_sure_names(&mut self) -> usize {
        let mut n = 0;
        for r in self.name_rows().iter() {
            let Some(e) = self.names.of_moment(&r.ids) else {
                continue;
            };
            if e.confirmed.is_none()
                && let Some(name) = e.name().cloned()
            {
                self.names.confirm(&r.ids, Some(name));
                n += 1;
            }
        }
        n
    }

    /// The picks whose copies are not in the folder their name asks for. Moments not named yet
    /// are left where they are.
    pub fn to_sort(&mut self) -> Vec<(usize, String)> {
        let rows = self.name_rows();
        rows.iter()
            .filter_map(|r| {
                let e = self.names.of_moment(&r.ids)?;
                Some((r, e.folder()))
            })
            .flat_map(|(r, folder)| {
                r.frames
                    .iter()
                    .zip(&r.ids)
                    // Another spelling is the same folder.
                    .filter(|(_, id)| {
                        self.cull
                            .folders
                            .get(*id)
                            .is_none_or(|now| now.to_lowercase() != folder.to_lowercase())
                    })
                    .map(|(&i, _)| (i, folder.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Puts the copies of the named picks into their species folders in the output.
    pub fn sort_named(&mut self) -> bool {
        let items: Vec<_> = self
            .to_sort()
            .into_iter()
            .filter_map(|(i, folder)| Some((self.lib.photos.get(i)?, folder)))
            .map(|(p, folder)| (session::source(p), self.cull.marks(p), Some(folder)))
            .collect();
        tracing::info!(
            op = "sort",
            photos = items.len(),
            "sorting into species folders"
        );
        self.cull.sort(items)
    }

    /// Takes every sorted pick out of the species folders again.
    pub fn unsort(&mut self) -> bool {
        let items: Vec<_> = self
            .lib
            .photos
            .iter()
            .filter(|p| self.cull.folders.contains_key(&session::photo_id(p)))
            .map(|p| (session::source(p), self.cull.marks(p), None))
            .collect();
        self.cull.sort(items)
    }
}
