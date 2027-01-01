// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What this photographer keeps and rejects, learned from their own decisions.
//!
//! A small logistic regression over what Imai measures in a photo. It is tested on decisions it
//! was not taught (whole moments are held back), and that test also sets how sure it must be
//! before it picks or rejects. Where it is not sure, the photo stays the photographer's. Like
//! [`crate::autopick`], it leaves moments alone in which anything was decided, and never throws
//! away a whole moment.

use std::collections::BTreeMap;

use crate::autopick::Choice;

/// What is known about a frame, each 0 to 100.
pub const FEATURES: usize = 11;
/// One frame's [`FEATURES`]: sharpness, light, framing, size, its place in its moment by focus
/// (100 the best), the best in focus, sharp, the eye (0 soft, 50 not seen, 60 seen but no telling
/// how sharp, 100 sharp), in flight, doing something else, alone in its moment.
pub type Look = [u8; FEATURES];

/// A decision to learn from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Example {
    /// What the frame was like.
    #[serde(rename = "x")]
    pub look: Look,
    /// Kept, not rejected.
    #[serde(rename = "k")]
    pub kept: bool,
    /// Its moment, by a number of its own among all examples of its folder.
    #[serde(rename = "m")]
    pub moment: usize,
}

/// Decisions before anything is learned, and how many of each kind.
pub const ENOUGH: usize = 200;
/// Of each kind.
pub const OF_EACH: usize = 40;
/// Tested in this many parts.
const PARTS: usize = 5;
/// Of the photos it would pick, this share must have been kept.
const PICKS_RIGHT: f32 = 0.80;
/// Of the photos it would reject, at most this share may have been kept.
const KEEPERS_LOST: f32 = 0.04;
/// Decisions a limit must rest on.
const RESTS_ON: usize = 20;

/// What was learned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taste {
    weights: [f32; FEATURES],
    base: f32,
    /// Picked from here up, if it can tell keepers well enough.
    pick: Option<f32>,
    /// Rejected up to here, if it can tell rejects well enough.
    reject: Option<f32>,
    /// Decisions learned from.
    pub from: usize,
    /// The share of held-back decisions it would have made itself, 0 to 1.
    pub covers: f32,
    /// Of those, the share it would have made as the photographer did.
    pub right: f32,
}

fn dot(w: &[f32; FEATURES], look: &Look) -> f32 {
    w.iter().zip(look).map(|(w, v)| w * at(*v)).sum()
}

/// 0 to 100 around zero, -1 to 1.
fn at(v: u8) -> f32 {
    f32::from(v.min(100)) / 50.0 - 1.0
}

#[allow(clippy::cast_precision_loss)] // some thousands of decisions
fn share(n: usize, of: usize) -> f32 {
    if of == 0 { 0.0 } else { n as f32 / of as f32 }
}

fn fit<'a>(examples: &(impl Iterator<Item = &'a Example> + Clone)) -> ([f32; FEATURES], f32) {
    #[allow(clippy::cast_precision_loss)] // some thousands
    let n = examples.clone().count().max(1) as f32;
    let (mut w, mut b) = ([0.0f32; FEATURES], 0.0f32);
    // Gradient descent with momentum: the problem is small and has one best answer.
    let (mut vw, mut vb) = ([0.0f32; FEATURES], 0.0f32);
    for _ in 0..400 {
        let (mut gw, mut gb) = ([0.0f32; FEATURES], 0.0f32);
        for e in examples.clone() {
            let p = 1.0 / (1.0 + (-(dot(&w, &e.look) + b)).exp());
            let off = p - f32::from(u8::from(e.kept));
            for (g, v) in gw.iter_mut().zip(&e.look) {
                *g += off * at(*v);
            }
            gb += off;
        }
        for k in 0..FEATURES {
            // Held near nothing, so a few odd decisions do not swing it.
            vw[k] = 0.9 * vw[k] - 0.1 * (gw[k] / n + 0.003 * w[k]);
            w[k] += vw[k];
        }
        vb = 0.9 * vb - 0.1 * gb / n;
        b += vb;
    }
    (w, b)
}

impl Taste {
    /// Learns from `examples` (folder number, decision). `None` before there are [`ENOUGH`].
    pub fn learn(examples: &[(usize, Example)]) -> Option<Self> {
        let kept = examples.iter().filter(|e| e.1.kept).count();
        if examples.len() < ENOUGH || kept < OF_EACH || examples.len() - kept < OF_EACH {
            return None;
        }
        // Whole moments are held back: frames of one look alike.
        let part = |f: usize, e: &Example| (f.wrapping_mul(31) + e.moment) % PARTS;
        let mut tested: Vec<(f32, bool)> = Vec::with_capacity(examples.len());
        for held in 0..PARTS {
            let taught = examples.iter().filter(|(f, e)| part(*f, e) != held);
            let (w, b) = fit(&taught.map(|e| &e.1));
            tested.extend(
                examples
                    .iter()
                    .filter(|(f, e)| part(*f, e) == held)
                    .map(|(_, e)| (dot(&w, &e.look) + b, e.kept)),
            );
        }
        tested.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (reject, pick) = limits(&tested);
        let picks = tested.iter().filter(|t| pick.is_some_and(|p| t.0 >= p));
        let rejects = tested.iter().filter(|t| reject.is_some_and(|r| t.0 <= r));
        let decided = picks.clone().count() + rejects.clone().count();
        let right = picks.filter(|t| t.1).count() + rejects.filter(|t| !t.1).count();
        let (weights, base) = fit(&examples.iter().map(|e| &e.1));
        Some(Self {
            weights,
            base,
            pick,
            reject,
            from: examples.len(),
            covers: share(decided, tested.len()),
            right: share(right, decided),
        })
    }

    /// Whether it knows enough to pick and reject by.
    pub fn is_ready(&self) -> bool {
        self.pick.is_some() && self.reject.is_some()
    }

    /// How much the photographer would like a frame, to compare frames.
    pub fn liking(&self, look: &Look) -> f32 {
        dot(&self.weights, look) + self.base
    }

    /// A choice for every frame: its moment, what it is like (`None`: not measured) and whether
    /// the photographer decided it.
    pub fn choose(&self, frames: &[(usize, Option<Look>, bool)]) -> Vec<Choice> {
        let mut out = vec![Choice::Leave; frames.len()];
        let mut moments: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, f) in frames.iter().enumerate() {
            moments.entry(f.0).or_default().push(i);
        }
        for all in moments.into_values() {
            if all.iter().any(|&i| frames[i].2) {
                continue;
            }
            let mut best: Option<(f32, usize)> = None;
            let mut picked = false;
            for &i in &all {
                let Some(look) = &frames[i].1 else { continue };
                let l = self.liking(look);
                if best.is_none_or(|b| l > b.0) {
                    best = Some((l, i));
                }
                if self.pick.is_some_and(|p| l >= p) {
                    out[i] = Choice::Pick;
                    picked = true;
                } else if self.reject.is_some_and(|r| l <= r) {
                    out[i] = Choice::Reject;
                }
            }
            if let Some((_, i)) = best.filter(|_| !picked) {
                out[i] = Choice::Leave;
            }
        }
        out
    }
}

/// From where down to reject and from where up to pick, from held-back decisions in order.
fn limits(tested: &[(f32, bool)]) -> (Option<f32>, Option<f32>) {
    let mut reject = None;
    let mut kept = 0;
    for (n, t) in tested.iter().enumerate() {
        kept += usize::from(t.1);
        if n + 1 >= RESTS_ON && share(kept, n + 1) <= KEEPERS_LOST {
            reject = Some(t.0);
        }
    }
    let mut pick = None;
    let mut kept = 0;
    for (n, t) in tested.iter().rev().enumerate() {
        kept += usize::from(t.1);
        if n + 1 >= RESTS_ON && share(kept, n + 1) >= PICKS_RIGHT {
            pick = Some(t.0);
        }
    }
    // Where they would meet (someone who keeps nearly all, or nothing), neither goes past the
    // other.
    match (reject, pick) {
        (Some(r), Some(p)) if r >= p => {
            let mid = f32::midpoint(r, p);
            (Some(mid - f32::EPSILON), Some(mid))
        }
        both => both,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    /// Numbers that look like chance but are the same every time.
    struct Dice(u32);
    impl Dice {
        fn roll(&mut self, to: u32) -> u8 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            u8::try_from((self.0 >> 16) % to).unwrap()
        }
    }

    fn frame(d: &mut Dice) -> Look {
        let mut l = [50; FEATURES];
        for v in &mut l[..5] {
            *v = d.roll(101);
        }
        l[8] = if d.roll(4) == 0 { 100 } else { 0 };
        l
    }

    /// Moments of four; `keeps` says which are kept.
    fn decisions(n: usize, keeps: impl Fn(&Look) -> bool) -> Vec<(usize, Example)> {
        let mut d = Dice(7);
        (0..n)
            .map(|i| {
                let look = frame(&mut d);
                let e = Example {
                    look,
                    kept: keeps(&look),
                    moment: i / 4,
                };
                (i / 400, e)
            })
            .collect()
    }

    #[test]
    fn it_learns_what_this_photographer_likes() {
        // One keeps sharp birds, the other birds in flight whatever the sharpness.
        let sharp = Taste::learn(&decisions(1200, |l| l[0] > 70)).unwrap();
        let flight = Taste::learn(&decisions(1200, |l| l[8] == 100)).unwrap();
        for t in [sharp, flight] {
            assert!(t.is_ready(), "{t:?}");
            assert!(t.right > 0.9 && t.covers > 0.6, "{t:?}");
        }
        let (mut a, mut b) = ([50; FEATURES], [50; FEATURES]);
        (a[0], a[8]) = (95, 0);
        (b[0], b[8]) = (20, 100);
        assert!(sharp.liking(&a) > sharp.liking(&b));
        assert!(flight.liking(&b) > flight.liking(&a));
        let f = |l| (1, Some(l), false);
        assert_eq!(sharp.choose(&[f(a), f(b)]), [Choice::Pick, Choice::Reject]);
    }

    #[test]
    fn decisions_without_a_pattern_teach_it_to_leave_photos_alone() {
        // Kept by a coin that has nothing to do with the photo.
        let mut d = Dice(99);
        let mut e = decisions(1200, |_| false);
        for x in &mut e {
            x.1.kept = d.roll(2) == 0;
        }
        let t = Taste::learn(&e).unwrap();
        assert!(!t.is_ready(), "{t:?}");
        assert!(t.covers < 0.1, "{t:?}");
    }

    #[test]
    fn it_waits_for_enough_and_never_throws_a_moment_away() {
        assert_eq!(Taste::learn(&decisions(150, |l| l[0] > 50)), None);
        assert_eq!(Taste::learn(&decisions(900, |_| true)), None, "no rejects");
        let t = Taste::learn(&decisions(1200, |l| l[0] > 70)).unwrap();
        let (mut bad, mut worse) = ([50; FEATURES], [50; FEATURES]);
        bad[0] = 10;
        worse[0] = 0;
        let choices = t.choose(&[
            (1, Some(worse), false),
            (1, Some(bad), false),
            (1, None, false),
            // Begun by the photographer: left alone.
            (2, Some(worse), false),
            (2, Some(bad), true),
        ]);
        let mut want = [Choice::Leave; 5];
        want[0] = Choice::Reject;
        assert_eq!(choices, want);
    }
}
