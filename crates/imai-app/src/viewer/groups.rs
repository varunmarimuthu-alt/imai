// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling group by group. A group is a burst (photos taken within the burst gap of each other),
//! or a single shot. The filmstrip shows every photo, the group in hand lit and each group under
//! its own heading; once every frame of a group is decided, the next group begins, at its first
//! frame.

use std::ops::Range;

use super::Viewer;
use crate::pipeline;
use crate::session::Decision;

/// Where the user is among the groups, for the status bar. All count from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupPlace {
    /// This group.
    pub group: usize,
    /// How many there are.
    pub groups: usize,
    /// This photo in the group.
    pub photo: usize,
    /// Photos in the group.
    pub photos: usize,
}

/// A group as the filmstrip heads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heading {
    /// Its places in the filmstrip.
    pub at: Range<usize>,
    /// Its photos without a decision.
    pub open: usize,
    /// Its picked photos.
    pub picked: usize,
    /// The photo shown is in it.
    pub here: bool,
}

impl Heading {
    /// In words: "Burst of 24 · 5 left".
    pub fn text(&self) -> String {
        let n = self.at.len();
        let what = if n == 1 {
            "Single".to_owned()
        } else {
            format!("Burst of {n}")
        };
        match self.open {
            0 => format!("{what} · {} kept", self.picked),
            o if o == n => what,
            o => format!("{what} · {o} left"),
        }
    }
}

impl Viewer {
    /// The groups, as runs of the shown order.
    pub fn groups(&mut self) -> Vec<Range<usize>> {
        let order = self.order().to_vec();
        let burst = |i: usize| self.analysis.place(i).and_then(|p| p.burst);
        let mut out: Vec<Range<usize>> = Vec::new();
        for (at, &i) in order.iter().enumerate() {
            let joins = at > 0 && burst(i).is_some() && burst(i) == burst(order[at - 1]);
            match out.last_mut() {
                Some(r) if joins => r.end = at + 1,
                _ => out.push(at..at + 1),
            }
        }
        out
    }

    /// The group of the photo shown (of where it would be, if the filter hides it).
    fn group_here(&mut self, groups: &[Range<usize>]) -> usize {
        let cur = self.cur;
        let at = pipeline::position_in(self.order(), cur);
        groups
            .iter()
            .position(|r| r.contains(&at))
            .unwrap_or(groups.len().saturating_sub(1))
    }

    pub(super) fn is_open(&self, i: usize) -> bool {
        let photo = self.lib.photos.get(i);
        photo.is_some_and(|p| self.cull.marks(p).decision.is_none())
    }

    /// The best frame of photo `i`'s group in focus: the one with the star.
    pub fn star(&self, i: usize) -> Option<usize> {
        if self.suggests {
            // One thing is called the best, and it is the one suggested.
            let here = self.keep.star()?;
            return self
                .analysis
                .burst_frames(i)
                .contains(&here)
                .then_some(here);
        }
        self.best_of_burst(i)
            .or_else(|| match self.analysis.burst_moments(i).as_slice() {
                [_] => self.analysis.suggested_in(i),
                _ => None,
            })
    }

    /// The photo a group begins with: its first without a decision, so that none is passed over.
    fn entry(&self, frames: &[usize]) -> Option<usize> {
        let open = frames.iter().copied().find(|&i| self.is_open(i));
        open.or_else(|| frames.first().copied())
    }

    /// Where to go once `done` are decided: the next open frame of this group, then its earlier
    /// ones, then the next group with something open. `None` at the end; what was passed over in
    /// earlier groups is told then ([`Self::onwards`]).
    pub(super) fn after_in_groups(&mut self, done: &[usize]) -> Option<usize> {
        let groups = self.groups();
        let here = self.group_here(&groups);
        let order = self.order().to_vec();
        let cur = self.cur;
        let open = |i: usize| self.is_open(i) && !done.contains(&i);
        let frames = order.get(groups.get(here)?.clone())?;
        let after = frames.iter().skip_while(|&&i| i != cur).skip(1);
        if let Some(&i) = after.chain(frames).find(|&&i| open(i)) {
            return Some(i);
        }
        for r in &groups[here + 1..] {
            let frames = &order[r.clone()];
            if frames.iter().any(|&i| open(i)) {
                return self.entry(frames);
            }
        }
        None
    }

    /// Goes to the next group, or the one before.
    pub fn step_group(&mut self, on: bool) {
        let groups = self.groups();
        let here = self.group_here(&groups);
        let to = if on {
            Some(here + 1)
        } else {
            here.checked_sub(1)
        };
        let Some(r) = to.and_then(|t| groups.get(t)).cloned() else {
            return;
        };
        let frames = self.order()[r].to_vec();
        if let Some(i) = self.entry(&frames) {
            self.go(i);
        }
    }

    /// The photo the next group opens at, to have it ready.
    pub(super) fn next_group_opens_at(&mut self) -> Option<usize> {
        let groups = self.groups();
        let here = self.group_here(&groups);
        let r = groups.get(here + 1)?.clone();
        let frames = self.order()[r].to_vec();
        self.entry(&frames)
    }

    /// Where the photo shown is among the groups.
    pub(super) fn find_group_place(&mut self) -> Option<GroupPlace> {
        let groups = self.groups();
        let here = self.group_here(&groups);
        let r = groups.get(here)?.clone();
        let cur = self.cur;
        let photo = self.order()[r.clone()].iter().position(|&i| i == cur)?;
        Some(GroupPlace {
            group: here + 1,
            groups: groups.len(),
            photo: photo + 1,
            photos: r.len(),
        })
    }

    /// The groups as the filmstrip heads them; none unless culling group by group.
    pub fn headings(&mut self) -> Vec<Heading> {
        if !self.by_group {
            return Vec::new();
        }
        let groups = self.groups();
        let here = self.group_here(&groups);
        let order = self.order().to_vec();
        let mut out = Vec::with_capacity(groups.len());
        for (g, at) in groups.into_iter().enumerate() {
            let mut heading = Heading {
                here: g == here,
                ..Heading::default()
            };
            for &i in &order[at.clone()] {
                let photo = self.lib.photos.get(i);
                match photo.and_then(|p| self.cull.decision(p)) {
                    Some(Decision::Pick) => heading.picked += 1,
                    Some(Decision::Reject) => {}
                    None => heading.open += 1,
                }
            }
            heading.at = at;
            out.push(heading);
        }
        out
    }
}
