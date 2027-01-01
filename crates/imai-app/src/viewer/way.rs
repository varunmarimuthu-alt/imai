// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding the way: back to the photo being culled after a look elsewhere, and to the photos
//! that were passed over once the last one is reached.

use super::Viewer;
use crate::pipeline;

/// So many photos decided for the first time after a jump: the user culls on from there.
const SETTLED: u8 = 3;

/// Where the user came from and what was left behind.
#[derive(Debug, Default)]
pub(super) struct Way {
    /// The photo being culled (its id) when another was clicked in the filmstrip.
    back: Option<usize>,
    /// Photos decided for the first time since.
    fresh: u8,
    /// The last photo is behind the user and some before it are not decided: to be told.
    passed: bool,
    /// Only what was passed over comes up now.
    again: bool,
}

impl Viewer {
    /// To a photo clicked in the filmstrip, remembering the one being culled.
    pub fn go_aside(&mut self, i: usize) {
        if self.way.back.is_none() && i != self.cur {
            self.way.back = self.current().map(|p| p.id);
            self.way.fresh = 0;
        }
        self.go(i);
    }

    /// The photo the way back leads to.
    pub fn back(&self) -> Option<&crate::library::Photo> {
        let id = self.way.back?;
        self.lib.photos.iter().find(|p| p.id == id)
    }

    /// Back to the photo being culled. Shown even if the filter would hide it.
    pub fn go_back(&mut self) {
        let id = self.way.back.take();
        if let Some(i) = self.lib.photos.iter().position(|p| Some(p.id) == id) {
            self.go(i);
        }
    }

    /// The user is at another photo now.
    pub(super) fn arrived(&mut self) {
        if self.current().map(|p| p.id) == self.way.back {
            self.way.back = None;
        }
    }

    /// The photo shown is about to be decided, for the first time if `first`.
    pub(super) fn note_decision(&mut self, first: bool) {
        self.way.fresh = self.way.fresh.saturating_add(u8::from(first));
        if self.way.fresh >= SETTLED {
            self.way.back = None;
        }
    }

    fn is_undecided(&self, i: usize) -> bool {
        let photo = self.lib.photos.get(i);
        photo.is_some_and(|p| self.cull.marks(p).decision.is_none())
    }

    /// Where to go once `done` are decided. `next` is what comes after them; if nothing does,
    /// the user is told what was passed over.
    pub(super) fn onwards(&mut self, next: Option<usize>, done: &[usize]) -> Option<usize> {
        if !self.way.again {
            let left = |i: usize| !done.contains(&i) && self.is_undecided(i);
            self.way.passed = next.is_none() && (0..self.lib.photos.len()).any(left);
            return next;
        }
        let order = self.order().to_vec();
        let at = pipeline::position_in(&order, self.cur);
        let on = order[at.min(order.len())..].iter().chain(&order);
        let found = on
            .copied()
            .find(|&i| !done.contains(&i) && self.is_undecided(i));
        if found.is_none() {
            self.way.again = false;
        }
        found
    }

    /// How many photos were passed over, if the user is to be told now.
    pub fn passed_over(&self) -> Option<usize> {
        self.way
            .passed
            .then(|| self.lib.photos.len() - self.decided().1)
            .filter(|n| *n > 0)
    }

    /// The user was told: with `again`, the photos passed over come up now, one after another.
    pub fn answer_passed(&mut self, again: bool) {
        self.way.passed = false;
        if !again {
            return;
        }
        // Whatever the filter hides belongs to it.
        self.set_filter(crate::session::Filter::All);
        self.way.again = true;
        self.way.back = None;
        let order = self.order().to_vec();
        if let Some(i) = order.into_iter().find(|&i| self.is_undecided(i)) {
            self.go(i);
        }
    }
}
