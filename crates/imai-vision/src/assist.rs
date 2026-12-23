// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The first pass and the last pass. Both only suggest: nothing is picked, rejected or copied
//! until the photographer says so.
//!
//! - **First pass**, before culling: in each moment the sharpest frame is *suggested*, and
//!   frames that are clearly soft are marked *soft*.
//! - **Last pass**, after culling: picks are checked for softness, a sharper pick of the same
//!   moment, and blown highlights; frames still undecided are listed.

use std::collections::HashMap;

/// A frame below this share of its moment's best measure is soft.
pub const SOFT_RATIO: f64 = 0.6;
/// A frame below this share of its camera's median measure is soft, wherever it is.
pub const SOFT_FLOOR: f64 = 0.25;
/// A pick with more than this share of blown highlights is flagged.
pub const CLIP_LIMIT: f64 = 0.02;

/// What the passes know about one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Item<'a> {
    /// Its moment.
    pub moment: usize,
    /// Its camera, for the folder-wide floor.
    pub camera: &'a str,
    /// Its sharpness measure ([`crate::Sharpness::key`]), `None` while unmeasured.
    pub key: Option<f64>,
}

/// The first pass's marks for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Marks {
    /// The sharpest frame of a moment of two or more, every frame measured, and not soft.
    pub suggested: bool,
    /// Clearly soft (see [`SOFT_RATIO`], [`SOFT_FLOOR`]).
    pub soft: bool,
}

/// Each camera's median measure.
fn medians<'a>(items: &[Item<'a>]) -> HashMap<&'a str, f64> {
    let mut by: HashMap<&str, Vec<f64>> = HashMap::new();
    for it in items {
        if let Some(k) = it.key {
            by.entry(it.camera).or_default().push(k);
        }
    }
    by.into_iter()
        .map(|(c, mut v)| {
            v.sort_by(f64::total_cmp);
            let n = v.len();
            let m = if n % 2 == 1 {
                v[n / 2]
            } else {
                f64::midpoint(v[n / 2 - 1], v[n / 2])
            };
            (c, m)
        })
        .collect()
}

/// Each moment's frames (indexes) and best measure, when every frame is measured.
fn moments(items: &[Item<'_>]) -> HashMap<usize, (Vec<usize>, Option<f64>)> {
    let mut m: HashMap<usize, (Vec<usize>, Option<f64>)> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        m.entry(it.moment)
            .or_insert_with(|| (Vec::new(), None))
            .0
            .push(i);
    }
    for (frames, best) in m.values_mut() {
        if frames.iter().all(|&i| items[i].key.is_some()) {
            *best = frames
                .iter()
                .filter_map(|&i| items[i].key)
                .max_by(f64::total_cmp);
        }
    }
    m
}

/// The first pass: marks for every frame.
pub fn first_pass(items: &[Item<'_>]) -> Vec<Marks> {
    let med = medians(items);
    let groups = moments(items);
    let mut out = vec![Marks::default(); items.len()];
    for (frames, best) in groups.values() {
        for &i in frames {
            let Some(k) = items[i].key else { continue };
            let floor = med.get(items[i].camera).is_some_and(|m| k < SOFT_FLOOR * m);
            let below_best = frames.len() > 1 && best.is_some_and(|b| k < SOFT_RATIO * b);
            out[i].soft = floor || below_best;
        }
        if frames.len() > 1
            && let Some(b) = best
            && let Some(&i) = frames.iter().find(|&&i| items[i].key == Some(*b))
            && !out[i].soft
        {
            out[i].suggested = true;
        }
    }
    out
}

/// A last-pass warning.
#[derive(Debug, Clone, PartialEq)]
pub enum Warning {
    /// Another pick of the same moment is sharper: that frame's index.
    SharperPickInMoment(usize),
    /// Picked, but soft against the camera's median.
    Soft,
    /// Picked, but much softer than its moment's best.
    SofterThanMomentBest,
    /// Picked with this share of blown highlights.
    Clipped(f64),
    /// Neither picked nor rejected.
    Undecided,
}

/// The last pass. `picked[i]` is the frame's decision (`Some(true)` picked, `Some(false)`
/// rejected, `None` undecided); `clipped[i]` its share of blown highlights when known. Returns
/// each frame's warnings.
pub fn last_pass(
    items: &[Item<'_>],
    picked: &[Option<bool>],
    clipped: &[Option<f64>],
) -> Vec<Vec<Warning>> {
    let med = medians(items);
    let groups = moments(items);
    let mut out = vec![Vec::new(); items.len()];
    for (frames, _) in groups.values() {
        let picks: Vec<usize> = frames
            .iter()
            .copied()
            .filter(|&i| picked.get(i) == Some(&Some(true)))
            .collect();
        let best_pick = picks
            .iter()
            .copied()
            .filter(|&i| items[i].key.is_some())
            .max_by(|&a, &b| {
                items[a]
                    .key
                    .unwrap_or(0.0)
                    .total_cmp(&items[b].key.unwrap_or(0.0))
                    .then(b.cmp(&a))
            });
        let best = frames
            .iter()
            .filter_map(|&i| items[i].key)
            .max_by(f64::total_cmp);
        for &i in &picks {
            if picks.len() > 1
                && let Some(bp) = best_pick
                && bp != i
                && items[i].key.is_some()
            {
                out[i].push(Warning::SharperPickInMoment(bp));
            }
            if let Some(k) = items[i].key {
                if med.get(items[i].camera).is_some_and(|m| k < SOFT_FLOOR * m) {
                    out[i].push(Warning::Soft);
                } else if frames.len() > 1 && best.is_some_and(|b| k < SOFT_RATIO * b) {
                    out[i].push(Warning::SofterThanMomentBest);
                }
            }
            if let Some(Some(c)) = clipped.get(i)
                && *c > CLIP_LIMIT
            {
                out[i].push(Warning::Clipped(*c));
            }
        }
        for &i in frames {
            if picked.get(i).copied().flatten().is_none() {
                out[i].push(Warning::Undecided);
            }
        }
    }
    out
}
