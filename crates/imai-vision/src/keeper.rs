// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which frame of a moment this photographer keeps, learned from the moments in which they kept
//! some frames and rejected others.
//!
//! Every kept frame is compared with every rejected one beside it (a logistic regression on the
//! difference), so what is learned is the choice itself, not how good the day was. It is tested
//! on moments it was not taught, against simply taking the sharpest face, and is only used once
//! it does better than that.

use std::collections::BTreeMap;

use crate::taste::{Example, Look};

/// What a frame is compared by: [`clues`].
const CLUES: usize = 7;
/// Moments with both a kept and a rejected frame, before anything is learned.
pub const MOMENTS: usize = 40;
/// Tested in this many parts.
const PARTS: usize = 5;
/// The most pairs taken from one moment.
const PAIRS: usize = 60;
/// How far beyond luck it must beat the sharpest face, in standard errors.
const BEYOND_LUCK: f32 = 1.3;
/// How sure it must be of one frame over the next to name it.
const SURE: f32 = 0.6;
/// Kept frames before their usual sharpness is known.
const KEPT: usize = 60;
/// This share of the kept frames may be less sharp than usual.
const UNUSUAL: usize = 20;

/// Every frame with something to compare, as numbers around zero.
type Clues = [f32; CLUES];
/// A kept frame less a rejected one of its moment, and what the pair counts.
type Pair = (Clues, f32);

/// The sharpness of the face, whether the eye is seen and how sharp it is, the light, the
/// framing, the size, and whether it does something.
fn clues(l: &Look) -> Clues {
    let at = |v: u8| f32::from(v.min(100)) / 50.0 - 1.0;
    let seen = if l[7] == 50 { -1.0 } else { 1.0 };
    [
        at(l[0]),
        seen,
        at(l[7]),
        at(l[1]),
        at(l[2]),
        at(l[3]),
        at(l[8].max(l[9])),
    ]
}

/// What was learned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keeper {
    weights: Clues,
    /// Moments learned from.
    pub moments: usize,
    /// In this share of the moments held back, its first choice was kept.
    pub right: f32,
    /// The same for the sharpest face.
    pub sharpest_right: f32,
    /// It beats the sharpest face by more than luck.
    better: bool,
    /// Hardly anything the photographer keeps has a less sharp face than this (0 to 100).
    pub usual: Option<u8>,
}

fn liking(w: &Clues, l: &Look) -> f32 {
    w.iter().zip(clues(l)).map(|(w, c)| w * c).sum()
}

#[allow(clippy::cast_precision_loss)] // some thousands
fn pairs(moment: &[&Example]) -> Vec<Pair> {
    let (kept, not): (Vec<&Example>, Vec<&Example>) = moment.iter().partition(|e| e.kept);
    let all = kept.len() * not.len();
    let every = all.div_ceil(PAIRS).max(1);
    let pairs = kept.iter().flat_map(|k| not.iter().map(move |n| (k, n)));
    // A moment counts once, however many frames it has.
    let counts = every as f32 / all.max(1) as f32;
    pairs
        .step_by(every)
        .map(|(k, n)| {
            let mut d = clues(&k.look);
            for (d, n) in d.iter_mut().zip(clues(&n.look)) {
                *d -= n;
            }
            (d, counts)
        })
        .collect()
}

fn fit(pairs: &[&Pair]) -> Clues {
    let all = pairs.iter().map(|p| p.1).sum::<f32>().max(1.0);
    let (mut w, mut v) = ([0.0f32; CLUES], [0.0f32; CLUES]);
    for _ in 0..300 {
        let mut g = [0.0f32; CLUES];
        for (d, counts) in pairs.iter().copied() {
            let x: f32 = w.iter().zip(d).map(|(w, d)| w * d).sum();
            let off = counts / (1.0 + x.exp());
            for (g, d) in g.iter_mut().zip(d) {
                *g += off * d;
            }
        }
        for k in 0..CLUES {
            // Held near nothing, so a few odd choices do not swing it.
            v[k] = 0.9 * v[k] + 0.1 * (g[k] / all - 0.01 * w[k]);
            w[k] += v[k];
        }
    }
    w
}

/// How often the frame that comes first by `key` was kept: where several share the first place,
/// their share.
#[allow(clippy::cast_precision_loss)] // a few frames
fn first_kept(moment: &[&Example], key: impl Fn(&Look) -> f32) -> f32 {
    let best = moment
        .iter()
        .map(|e| key(&e.look))
        .fold(f32::NEG_INFINITY, f32::max);
    let first: Vec<&&Example> = moment
        .iter()
        .filter(|e| best - key(&e.look) < 1e-4)
        .collect();
    first.iter().filter(|e| e.kept).count() as f32 / first.len().max(1) as f32
}

impl Keeper {
    /// Learns from `examples` (folder number, decision). `None` before there are [`MOMENTS`]
    /// with something to choose between.
    #[allow(clippy::cast_precision_loss)] // some thousands
    pub fn learn(examples: &[(usize, Example)]) -> Option<Self> {
        let mut moments: BTreeMap<(usize, usize), Vec<&Example>> = BTreeMap::new();
        for (f, e) in examples {
            moments.entry((*f, e.moment)).or_default().push(e);
        }
        moments.retain(|_, m| m.iter().any(|e| e.kept) && m.iter().any(|e| !e.kept));
        if moments.len() < MOMENTS {
            return None;
        }
        let moments: Vec<Vec<&Example>> = moments.into_values().collect();
        let each: Vec<Vec<Pair>> = moments.iter().map(|m| pairs(m)).collect();
        let mut gains = Vec::with_capacity(moments.len());
        let (mut mine, mut sharpest) = (0.0, 0.0);
        for held in 0..PARTS {
            let taught = each.iter().enumerate().filter(|(i, _)| i % PARTS != held);
            let w = fit(&taught.flat_map(|(_, p)| p).collect::<Vec<_>>());
            for m in moments.iter().skip(held).step_by(PARTS) {
                let a = first_kept(m, |l| liking(&w, l));
                let b = first_kept(m, |l| f32::from(l[0]));
                gains.push(a - b);
                (mine, sharpest) = (mine + a, sharpest + b);
            }
        }
        let n = gains.len() as f32;
        let mean = gains.iter().sum::<f32>() / n;
        let spread = (gains.iter().map(|g| (g - mean).powi(2)).sum::<f32>() / n).sqrt();
        Some(Self {
            weights: fit(&each.iter().flatten().collect::<Vec<_>>()),
            moments: moments.len(),
            right: mine / n,
            sharpest_right: sharpest / n,
            better: mean > 0.0 && mean * n.sqrt() >= BEYOND_LUCK * spread,
            usual: usual(examples),
        })
    }

    /// Whether it chooses better than the sharpest face does.
    pub fn is_ready(&self) -> bool {
        self.better
    }

    /// The frame the photographer would most likely keep, if one clearly is.
    pub fn choose(&self, frames: &[Look]) -> Option<usize> {
        let key = |i: &usize| liking(&self.weights, &frames[*i]);
        let best = (0..frames.len()).max_by(|a, b| key(a).total_cmp(&key(b)).then(b.cmp(a)))?;
        let next = (0..frames.len())
            .filter(|i| *i != best)
            .map(|i| key(&i))
            .fold(f32::NEG_INFINITY, f32::max);
        let sure = 1.0 / (1.0 + (next - key(&best)).exp());
        (frames.len() > 1 && sure >= SURE).then_some(best)
    }
}

/// How sharp the faces are that the photographer keeps, but for the few least sharp.
fn usual(examples: &[(usize, Example)]) -> Option<u8> {
    let mut kept: Vec<u8> = examples
        .iter()
        .filter(|(_, e)| e.kept && e.look[0] > 0)
        .map(|(_, e)| e.look[0])
        .collect();
    if kept.len() < KEPT {
        return None;
    }
    kept.sort_unstable();
    kept.get(kept.len() / UNUSUAL).copied()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;
    use crate::taste::FEATURES;

    /// Numbers that look like chance but are the same every time.
    struct Dice(u32);
    impl Dice {
        fn roll(&mut self, to: u32) -> u8 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            u8::try_from((self.0 >> 16) % to).unwrap()
        }
    }

    /// Moments of five sharp frames, of which `keeps` likes one best.
    fn choices(n: usize, mut keeps: impl FnMut(&Look) -> u32) -> Vec<(usize, Example)> {
        let mut d = Dice(5);
        let mut out = Vec::new();
        for moment in 0..n {
            let frames: Vec<Look> = (0..5)
                .map(|_| {
                    let mut l = [50; FEATURES];
                    l[0] = 70 + d.roll(31);
                    l[1] = d.roll(101);
                    l[7] = [50, 60, 100][usize::from(d.roll(3))];
                    l
                })
                .collect();
            let likes: Vec<u32> = frames.iter().map(&mut keeps).collect();
            let best = likes.iter().max().copied().unwrap();
            let at = likes.iter().position(|l| *l == best).unwrap();
            for (i, look) in frames.into_iter().enumerate() {
                let kept = i == at;
                out.push((moment / 30, Example { look, kept, moment }));
            }
        }
        out
    }

    #[test]
    fn it_learns_that_the_eye_decides_between_sharp_frames() {
        let eye = |l: &Look| u32::from(l[7] != 50) * 1000 + u32::from(l[0]);
        let k = Keeper::learn(&choices(200, eye)).unwrap();
        assert!(k.is_ready(), "{k:?}");
        assert!(k.right > k.sharpest_right + 0.1, "{k:?}");
        let (mut turned, mut looking) = ([50; FEATURES], [50; FEATURES]);
        turned[0] = 95;
        (looking[0], looking[7]) = (85, 100);
        assert_eq!(k.choose(&[turned, looking]), Some(1));
        assert_eq!(k.choose(&[looking, looking]), None, "no telling them apart");
        assert_eq!(k.choose(&[looking]), None);
        assert!((70..=90).contains(&k.usual.unwrap()), "{k:?}");
    }

    #[test]
    fn it_gives_way_where_the_sharpest_is_as_good_or_nothing_is() {
        let k = Keeper::learn(&choices(200, |l| u32::from(l[0]))).unwrap();
        assert!(!k.is_ready(), "the sharpest is what they keep: {k:?}");
        let mut d = Dice(77);
        let k = Keeper::learn(&choices(200, |_| u32::from(d.roll(200)))).unwrap();
        assert!(!k.is_ready(), "kept by a coin: {k:?}");
        assert_eq!(Keeper::learn(&choices(MOMENTS - 1, |_| 1)), None);
        // Moments kept or rejected whole say nothing about choosing.
        let mut whole = choices(200, |_| 1);
        for e in &mut whole {
            e.1.kept = e.1.moment % 2 == 0;
        }
        assert_eq!(Keeper::learn(&whole), None);
    }
}
