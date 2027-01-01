// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Autopick: which frames to pick and reject when the photographer asks Imai to cull.
//!
//! The best frames of a moment are picked, by their score and how they compare in focus with
//! the others of the moment; the rest are rejected. It is careful in three ways:
//!
//! - a moment in which the photographer decided anything is left alone;
//! - a frame that could not be judged is left undecided;
//! - when no frame of a moment is good enough, its best one is left for the photographer:
//!   Autopick never throws away a whole moment.

use std::collections::BTreeMap;

/// What to pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Frames picked from a moment, at most.
    pub keep: u8,
    /// The lowest score picked.
    pub least: u8,
}

impl Default for Rules {
    fn default() -> Self {
        Self { keep: 1, least: 60 }
    }
}

impl Rules {
    /// Choices for [`Rules::keep`].
    pub const KEEP: (u8, u8) = (1, 5);
    /// Choices for [`Rules::least`].
    pub const LEAST: (u8, u8) = (40, 90);

    /// The same within the choices offered (a settings file can hold anything).
    #[must_use]
    pub fn sane(self) -> Self {
        Self {
            keep: self.keep.clamp(Self::KEEP.0, Self::KEEP.1),
            least: self.least.clamp(Self::LEAST.0, Self::LEAST.1),
        }
    }
}

/// One frame, in capture order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Its moment.
    pub moment: usize,
    /// Its score, if it could be judged.
    pub score: Option<u8>,
    /// The animal is sharp.
    pub sharp: bool,
    /// How well it is in focus, to compare within its moment.
    pub focus: f64,
    /// The photographer picked or rejected it.
    pub decided: bool,
}

/// What to do with a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Pick it.
    Pick,
    /// Reject it.
    Reject,
    /// Leave it to the photographer.
    Leave,
}

/// Points for being the best in focus of a moment, falling to none for the last.
const FOCUS: f64 = 10.0;

/// A choice for every frame.
pub fn choose(frames: &[Frame], rules: Rules) -> Vec<Choice> {
    let rules = rules.sane();
    let mut out = vec![Choice::Leave; frames.len()];
    let mut moments: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, f) in frames.iter().enumerate() {
        moments.entry(f.moment).or_default().push(i);
    }
    for all in moments.into_values() {
        if all.iter().any(|&i| frames[i].decided) {
            continue;
        }
        let mut judged: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&i| frames[i].score.is_some())
            .collect();
        judged.sort_by(|&a, &b| frames[b].focus.total_cmp(&frames[a].focus));
        #[allow(clippy::cast_precision_loss)] // frames of a burst
        let mut ranked: Vec<(f64, usize)> = judged
            .iter()
            .enumerate()
            .map(|(place, &i)| {
                let last = (judged.len() - 1).max(1) as f64;
                let focus = FOCUS * (1.0 - place as f64 / last);
                (f64::from(frames[i].score.unwrap_or(0)) + focus, i)
            })
            .collect();
        // The earlier frame first when two are alike.
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        // Neighbours in a burst look the same: further picks come from elsewhere in it.
        let apart = all.len() / (usize::from(rules.keep) * 2);
        let mut picked: Vec<usize> = Vec::new();
        for &(_, i) in &ranked {
            if picked.len() < usize::from(rules.keep)
                && frames[i].sharp
                && frames[i].score.is_some_and(|s| s >= rules.least)
                && picked.iter().all(|&p| i.abs_diff(p) > apart)
            {
                picked.push(i);
            }
        }
        for (place, &(_, i)) in ranked.iter().enumerate() {
            out[i] = if picked.contains(&i) {
                Choice::Pick
            } else if picked.is_empty() && place == 0 {
                Choice::Leave
            } else {
                Choice::Reject
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::Choice::{Leave, Pick, Reject};
    use super::*;

    fn frame(moment: usize, score: u8, focus: f64) -> Frame {
        Frame {
            moment,
            score: Some(score),
            sharp: score >= 50,
            focus,
            decided: false,
        }
    }

    #[test]
    fn the_best_of_a_moment_is_picked_and_focus_decides_between_equals() {
        let f = [
            frame(1, 90, 0.60),
            frame(1, 90, 0.66),
            frame(1, 88, 0.62),
            frame(2, 75, 0.55),
        ];
        assert_eq!(choose(&f, Rules::default()), [Reject, Pick, Reject, Pick]);
        // A clearly better photo wins over a hair more focus.
        let f = [frame(1, 95, 0.60), frame(1, 70, 0.61)];
        assert_eq!(choose(&f, Rules::default()), [Pick, Reject]);
    }

    #[test]
    fn no_whole_moment_is_thrown_away() {
        let f = [frame(1, 30, 0.3), frame(1, 41, 0.4), frame(2, 20, 0.2)];
        assert_eq!(choose(&f, Rules::default()), [Reject, Leave, Leave]);
    }

    #[test]
    fn a_moment_the_photographer_touched_is_left_alone() {
        let mut f = [frame(1, 90, 0.6), frame(1, 40, 0.3), frame(2, 90, 0.6)];
        f[1].decided = true;
        assert_eq!(choose(&f, Rules::default()), [Leave, Leave, Pick]);
    }

    #[test]
    fn what_cannot_be_judged_is_left() {
        let mut f = [frame(1, 90, 0.6), frame(1, 0, 0.0)];
        f[1].score = None;
        assert_eq!(choose(&f, Rules::default()), [Pick, Leave]);
        // A high score with a smeared animal is not picked.
        let mut f = [frame(1, 80, 0.6)];
        f[0].sharp = false;
        assert_eq!(choose(&f, Rules::default()), [Leave]);
    }

    #[test]
    fn further_picks_come_from_elsewhere_in_the_burst() {
        // Twenty alike, a little better in the middle.
        let f: Vec<Frame> = (0..20u32)
            .map(|i| frame(1, 90, 0.6 - f64::from(i.abs_diff(10)) / 1000.0))
            .collect();
        let rules = Rules { keep: 3, least: 60 };
        let picks: Vec<usize> = choose(&f, rules)
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == Pick)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(picks.len(), 3);
        assert!(picks.windows(2).all(|w| w[1] - w[0] > 3), "{picks:?}");
        // The number asked for is the most, whatever the settings file says.
        assert_eq!(
            Rules {
                keep: 0,
                least: 200
            }
            .sane(),
            Rules { keep: 1, least: 90 }
        );
    }
}
