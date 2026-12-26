// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The first pass's confirmed rejects, the last pass's review, and filters by ISO, lens and
//! capture time.

use imai_cull::book::{Decision, Edit};
use imai_id::search::Doing;
use imai_vision::assist::{self, Item, Warning};

use super::Viewer;
use crate::library::Photo;
use crate::session;

/// Filters on top of the decision filter (Ctrl+F); empty shows every photo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facets {
    /// ISO from and to, inclusive.
    pub iso: Option<(u32, u32)>,
    /// This lens only.
    pub lens: Option<String>,
    /// Capture time from and to, in seconds (as [`crate::analysis::captured_seconds`]).
    pub time: Option<(f64, f64)>,
    /// Quality score from and to, inclusive. Photos without a score are not shown.
    pub score: Option<(u8, u8)>,
    /// Only photos in which the animal does this.
    pub doing: Option<Doing>,
    /// The weakest first, by score, instead of by capture time; those without a score last.
    pub weakest_first: bool,
}

impl Facets {
    /// Whether any filter is set.
    pub fn any(&self) -> bool {
        self.iso.is_some() || self.lens.is_some() || self.time.is_some() || self.by_notes()
    }

    /// Whether what is shown depends on what was measured for the scores.
    pub fn by_notes(&self) -> bool {
        self.score.is_some() || self.weakest_first || self.doing.is_some()
    }

    /// Whether a photo passes, but for its score and behaviour. A photo without the property passes only when that filter is
    /// off.
    pub fn matches(&self, p: &Photo) -> bool {
        let m = p
            .meta
            .as_ref()
            .and_then(|m| m.inspection.as_ref())
            .map(|i| &i.metadata);
        if let Some((lo, hi)) = self.iso
            && !m
                .and_then(|m| m.iso)
                .is_some_and(|v| (lo..=hi).contains(&v))
        {
            return false;
        }
        if let Some(l) = &self.lens
            && m.and_then(|m| m.lens.as_deref()) != Some(l.as_str())
        {
            return false;
        }
        if let Some((a, b)) = self.time
            && !crate::analysis::captured_seconds(p).is_some_and(|t| t >= a && t <= b)
        {
            return false;
        }
        true
    }
}

/// The folder's (lowest, highest ISO) and (first, last capture time), when recorded.
pub type Ranges = (Option<(u32, u32)>, Option<(f64, f64)>);

/// The last pass's review: picks that may need a second look, and photos still undecided.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Review {
    /// Each flagged pick (index), its name and its warnings in words, in filmstrip order.
    pub items: Vec<(usize, String, Vec<String>)>,
    /// Photos still undecided (indexes), in filmstrip order.
    pub undecided: Vec<usize>,
    /// The photos' sort generation when the review was made: a re-sort makes it stale.
    pub sort_generation: u64,
    /// How many photos each kind of warning flagged: (kind, count).
    pub counts: Vec<(&'static str, usize)>,
    /// Flagged picks shown at the end of the filmstrip.
    pub picks_last: bool,
}

impl Viewer {
    /// The first pass's items: moment, camera and measure of every photo.
    fn pass_items(&self) -> (Vec<String>, Vec<Option<f64>>) {
        let cameras = self
            .lib
            .photos
            .iter()
            .map(crate::analysis::camera)
            .collect();
        let keys = self
            .analysis
            .measured_by_index(&self.lib.photos)
            .into_iter()
            .map(|m| m.map(|m| m.key()))
            .collect();
        (cameras, keys)
    }

    /// Ctrl+Shift+A: rejects the frames the first pass marked soft that have no decision yet,
    /// as one undoable step. Until then they are only suggestions: nothing is copied.
    pub fn apply_first_pass(&mut self) {
        let edits: Vec<_> = (0..self.lib.photos.len())
            .filter(|&i| self.analysis.place(i).is_some_and(|p| p.marks.soft))
            .filter_map(|i| self.lib.photos.get(i))
            .filter(|p| self.cull.marks(p).decision.is_none())
            .map(|p| (session::key(p), Edit::Decide(Some(Decision::Reject))))
            .collect();
        let n = edits.len();
        if n == 0 {
            self.note = Some("First pass: no soft frames waiting".to_owned());
            return;
        }
        let all = self.all_photos();
        self.apply_edits(edits, &all);
        self.note = Some(format!(
            "Rejected {n} soft frame{} (Ctrl+Z undoes it)",
            if n == 1 { "" } else { "s" }
        ));
    }

    /// Ctrl+L: checks the decisions. Picks softer than another pick of their moment, soft
    /// picks, picks with blown highlights, and photos still undecided.
    pub fn last_pass(&mut self) -> Review {
        let (cameras, keys) = self.pass_items();
        let items: Vec<Item<'_>> = (0..self.lib.photos.len())
            .map(|i| Item {
                moment: self.analysis.place(i).map_or(usize::MAX - i, |p| p.moment),
                camera: &cameras[i],
                key: keys[i],
            })
            .collect();
        let picked: Vec<Option<bool>> = self
            .lib
            .photos
            .iter()
            .map(|p| match self.cull.marks(p).decision {
                Some(Decision::Pick) => Some(true),
                Some(Decision::Reject) => Some(false),
                None => None,
            })
            .collect();
        let clipped: Vec<Option<f64>> = self
            .analysis
            .measured_by_index(&self.lib.photos)
            .into_iter()
            .map(|m| m.map(|m| m.clip_hi))
            .collect();
        let mut warnings = assist::last_pass(&items, &picked, &clipped);
        // The ranks know better once the animal itself was measured.
        let rank = |i: usize| self.analysis.place(i).and_then(|p| p.rank);
        for (i, w) in warnings.iter_mut().enumerate() {
            w.retain(|w| match w {
                Warning::SharperPickInMoment(j) => {
                    rank(i).zip(rank(*j)).is_none_or(|(me, other)| me > other)
                }
                _ => true,
            });
        }
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        let mut count = |k: &'static str| match counts.iter_mut().find(|(n, _)| *n == k) {
            Some((_, c)) => *c += 1,
            None => counts.push((k, 1)),
        };
        let order = self.order().to_vec();
        let mut out = Vec::new();
        let mut undecided = Vec::new();
        for i in order {
            let w = &warnings[i];
            let eye_missed = picked[i] == Some(true) && self.eye(i).is_missed();
            if w.is_empty() && !eye_missed {
                continue;
            }
            if !eye_missed && w.iter().all(|x| *x == Warning::Undecided) {
                count("undecided");
                undecided.push(i);
                continue;
            }
            let mut words: Vec<String> = w
                .iter()
                .map(|x| {
                    let (kind, text) = match x {
                        Warning::SharperPickInMoment(j) => (
                            "softer than another pick of its moment",
                            format!(
                                "another pick of this moment is sharper ({})",
                                self.lib.photos.get(*j).map_or("", |p| p.name.as_str())
                            ),
                        ),
                        Warning::Soft => ("soft", "picked but looks soft".to_owned()),
                        Warning::SofterThanMomentBest => (
                            "much softer than its moment's best",
                            "picked but much softer than the moment's best".to_owned(),
                        ),
                        Warning::Clipped(c) => (
                            "blown highlights",
                            format!("picked with {:.1} % blown highlights", c * 100.0),
                        ),
                        Warning::Undecided => ("undecided", "undecided".to_owned()),
                    };
                    count(kind);
                    text
                })
                .collect();
            if eye_missed {
                count("soft eye");
                words.push("the eye is soft, while another part of the face is sharper".into());
            }
            let name = self
                .lib
                .photos
                .get(i)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            out.push((i, name, words));
        }
        Review {
            items: out,
            undecided,
            sort_generation: self.sort_generation,
            counts,
            picks_last: false,
        }
    }

    /// Shows the review's flagged picks at the end of the filmstrip, or puts them back.
    pub fn set_flagged_last(&mut self, review: &Review, on: bool) {
        self.flagged_last.clear();
        if on {
            for (i, _, _) in &review.items {
                let picked = self
                    .lib
                    .photos
                    .get(*i)
                    .is_some_and(|p| self.cull.marks(p).decision == Some(Decision::Pick));
                if picked {
                    self.flagged_last.insert(*i);
                }
            }
        }
    }

    /// The folder's ranges and lenses for the filters, worked out once per sort.
    pub fn facet_ranges(&mut self) -> (Ranges, Vec<String>) {
        if self.facet_ranges.is_none() || !self.ready {
            self.facet_ranges = Some((self.ranges(), self.lenses()));
        }
        self.facet_ranges.clone().unwrap_or_default()
    }

    /// The lenses in the folder, most used first (for the filter).
    pub fn lenses(&self) -> Vec<String> {
        let mut n: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for p in &self.lib.photos {
            if let Some(l) = p
                .meta
                .as_ref()
                .and_then(|m| m.inspection.as_ref())
                .and_then(|i| i.metadata.lens.clone())
            {
                *n.entry(l).or_default() += 1;
            }
        }
        let mut v: Vec<(String, usize)> = n.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().map(|(l, _)| l).collect()
    }

    /// The ISO and capture-time range of the folder, for the filter: ((lowest, highest ISO),
    /// (first, last capture)).
    pub fn ranges(&self) -> Ranges {
        let isos = self
            .lib
            .photos
            .iter()
            .filter_map(|p| p.meta.as_ref()?.inspection.as_ref()?.metadata.iso);
        let iso = isos.clone().min().zip(isos.max());
        let times = self
            .lib
            .photos
            .iter()
            .filter_map(crate::analysis::captured_seconds);
        let time = times.clone().reduce(f64::min).zip(times.reduce(f64::max));
        (iso, time)
    }

    /// Sets the ISO, lens and time filters, staying on the current photo if it is shown.
    pub fn set_facets(&mut self, f: Facets) {
        self.facets = f;
        self.reorder();
        let filter = self.filter;
        self.set_filter(filter);
    }
}
