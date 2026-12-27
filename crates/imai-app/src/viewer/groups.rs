// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling group by group. A group is a burst (photos taken within the burst gap of each other),
//! or a single shot. The filmstrip shows the frames of the group in hand and one stack for each
//! other group, so that what comes next is in sight; once every frame of a group is decided, the
//! next group opens by itself, at its best frame.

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

/// A group that is not open, as the filmstrip shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stack {
    /// Its photos.
    pub photos: usize,
    /// Those without a decision.
    pub open: usize,
    /// Those picked.
    pub picked: usize,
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

    fn is_open(&self, i: usize) -> bool {
        let photo = self.lib.photos.get(i);
        photo.is_some_and(|p| self.cull.marks(p).decision.is_none())
    }

    /// The best frame of photo `i`'s group in focus: the one with the star.
    pub fn star(&self, i: usize) -> Option<usize> {
        self.best_of_burst(i)
            .or_else(|| match self.analysis.burst_moments(i).as_slice() {
                [_] => self.analysis.suggested_in(i),
                _ => None,
            })
    }

    /// The photo a group opens at: its best if that is not decided, else the first that is not.
    fn entry(&self, frames: &[usize]) -> Option<usize> {
        let first = *frames.first()?;
        let star = self.star(first).filter(|s| frames.contains(s));
        star.filter(|&s| self.is_open(s))
            .or_else(|| frames.iter().copied().find(|&i| self.is_open(i)))
            .or(star)
            .or(Some(first))
    }

    /// Where to go once `done` are decided: the next open frame of this group, then its earlier
    /// ones, then the next group with something open. `None` when everything is decided.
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
        let others = groups[here + 1..].iter().chain(&groups[..here]);
        for r in others {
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

    /// What the filmstrip shows: photos, and for each closed group of several one photo with
    /// what stands behind it. Also which group is open.
    pub fn strip(&mut self) -> (Vec<(usize, Option<Stack>)>, usize) {
        let order = self.order().to_vec();
        if !self.by_group {
            return (order.into_iter().map(|i| (i, None)).collect(), 0);
        }
        let groups = self.groups();
        let here = self.group_here(&groups);
        let mut out = Vec::new();
        for (g, r) in groups.iter().enumerate() {
            let frames = &order[r.clone()];
            if g == here || frames.len() < 2 {
                out.extend(frames.iter().map(|&i| (i, None)));
                continue;
            }
            let mut stack = Stack {
                photos: frames.len(),
                ..Stack::default()
            };
            let mut kept = None;
            for &i in frames {
                let photo = self.lib.photos.get(i);
                match photo.and_then(|p| self.cull.marks(p).decision) {
                    Some(Decision::Pick) => {
                        stack.picked += 1;
                        kept = kept.or(Some(i));
                    }
                    Some(Decision::Reject) => {}
                    None => stack.open += 1,
                }
            }
            // Once decided, what was kept of it is shown; before that, its best.
            let front = kept.filter(|_| stack.open == 0);
            let front = front
                .or_else(|| self.star(frames[0]).filter(|s| frames.contains(s)))
                .unwrap_or(frames[0]);
            out.push((front, Some(stack)));
        }
        (out, here + 1)
    }
}
