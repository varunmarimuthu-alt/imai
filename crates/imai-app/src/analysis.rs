// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What Imai works out about the photos of a folder: each photo's sharpness and clipping
//! (measured in the background by [`crate::sharpness`]), its burst and moment, its score
//! normalised per camera, its rank in its moment, and the first pass's suggestions. Kept in
//! Imai's data folder per folder, so a folder opened again is not measured again.

use std::collections::HashMap;

use imai_vision::assist::{self, Item, Marks};
use imai_vision::bursts::Split;

use crate::library::Photo;
use crate::sharpness::{Job, Measured, Scorer};

/// What the places are worked out from: photos, ready, gap in ms, measured, (suggest, by face).
type Key = (usize, bool, u64, usize, (bool, bool));

/// What a cache file says it holds; a cache from another measure or preview size is ignored.
const CACHE_VERSION: &str = "imai-analysis-2:tenengrad:1600";

/// The saved measurements of a folder: each photo's cache key ("rel|bytes|capture time", see
/// [`cache_key`]) to what was measured. Failures are not saved: a read that failed (a slow
/// card, a pulled reader) is tried again next time.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Cache {
    version: String,
    measured: HashMap<String, Measured>,
}

/// A photo's key in the saved measurements: its relative path, size and capture time, so a
/// different file with the same name and size (a reformatted card) is measured afresh.
fn cache_key(p: &Photo) -> String {
    let t = captured_seconds(p).map_or_else(String::new, |t| format!("{t:.3}"));
    format!("{}|{t}", crate::session::photo_id(p))
}

/// One photo's place in the folder's analysis.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Place {
    /// Its burst, if it is in one.
    pub burst: Option<usize>,
    /// Its moment (a single shot is a moment of its own).
    pub moment: usize,
    /// Why its moment starts here, if it does (not for a burst's first frame).
    pub split: Option<Split>,
    /// Score 0–100, normalised per camera.
    pub score: Option<u8>,
    /// Share of its moment's best measure, 0–100.
    pub of_best: Option<u8>,
    /// Its rank in its moment from 1 (sharpest), once measured.
    pub rank: Option<usize>,
    /// The first pass's marks.
    pub marks: Marks,
    /// How clear its face is ([`Analysis::clear`]).
    pub clear: Option<f64>,
}

/// The analysis of a folder.
pub struct Analysis {
    scorer: Scorer,
    /// What was measured, by photo id.
    measured: HashMap<usize, Option<Measured>>,
    /// From the cache file, by cache key, until the photos are known.
    cached: HashMap<String, Measured>,
    /// Places by index in the library's photos.
    places: Vec<Place>,
    /// Each moment's frames (indexes), in capture order.
    members: HashMap<usize, Vec<usize>>,
    /// Each burst's frames (indexes), in capture order.
    bursts: HashMap<usize, Vec<usize>>,
    /// How well the animal is in focus, by photo id, where that was measured; it then decides
    /// over the focus point's sharpness.
    animal: HashMap<usize, f64>,
    /// What `places` was worked out from: (photos, ready, gap in ms, measured, suggest).
    key: Option<Key>,
    /// What the scorer was last asked for: (current moment, current photo / stretch, photos,
    /// ready, moments known, the scorer running low).
    plan: Option<(usize, usize, usize, bool, usize, bool)>,
    /// New measurements not yet saved.
    pub dirty: bool,
    /// Counts each time places are worked out again.
    pub generation: u64,
    /// The first pass is on: suggested and soft frames are marked.
    pub suggest: bool,
    /// Animals are looked for: then nothing is said of a photo until its face was measured.
    pub by_face: bool,
    /// When places were last worked out.
    worked_out: std::time::Instant,
    /// The photos (count, metadata read) the saved measurements were last applied to.
    cache_applied: Option<(usize, bool)>,
}

/// The most photos handed to the scorer at once; it is given more as it runs low.
const PLAN_AHEAD: usize = 96;
/// How far the current photo may move before the scorer's order is planned again.
const PLAN_STRETCH: usize = 16;

/// How much clearer the best face must be than the next to be called the best. Closer than this,
/// frames look the same and the choice is the user's.
const LEAD: f64 = 0.03;

/// Which of `clear`, the faces of a moment or burst ([`Analysis::clear`]), is clearly the
/// sharpest: sharp in itself, and by more than a hair.
pub fn clear_best(clear: &[f64]) -> Option<usize> {
    let best = (0..clear.len()).max_by(|&a, &b| clear[a].total_cmp(&clear[b]).then(b.cmp(&a)))?;
    let next = (0..clear.len())
        .filter(|&i| i != best)
        .map(|i| clear[i])
        .fold(0.0, f64::max);
    let sharp = clear[best] >= f64::from(imai_vision::clarity::HEAD_SHARP);
    (clear.len() > 1 && sharp && clear[best] - next >= LEAD).then_some(best)
}

/// Whether a face this clear is soft. 0 is no face at all.
fn is_soft(clear: f64) -> bool {
    clear > 0.0 && clear < f64::from(imai_vision::clarity::HEAD_SOFT)
}

/// How often places are worked out again while measurements stream in.
const RECOMPUTE_EVERY: std::time::Duration = std::time::Duration::from_millis(200);

impl Analysis {
    /// Starts with a scorer and the folder's saved measurements, if any.
    pub fn new(scorer: Scorer, saved: Option<&[u8]>) -> Self {
        let cached = saved
            .and_then(|b| serde_json::from_slice::<Cache>(b).ok())
            .filter(|c| c.version == CACHE_VERSION)
            .map(|c| c.measured)
            .unwrap_or_default();
        Self {
            scorer,
            measured: HashMap::new(),
            cached,
            places: Vec::new(),
            members: HashMap::new(),
            bursts: HashMap::new(),
            animal: HashMap::new(),
            key: None,
            plan: None,
            dirty: false,
            generation: 0,
            suggest: true,
            by_face: true,
            worked_out: std::time::Instant::now(),
            cache_applied: None,
        }
    }

    /// The card is back: what could not be read is measured after all.
    pub fn retry(&mut self) {
        self.measured.retain(|_, m| m.is_some());
        self.key = None;
        self.plan = None;
    }

    /// How many bursts there are.
    pub fn bursts(&self) -> usize {
        self.bursts.len()
    }

    /// The cache file's name for a folder.
    pub fn cache_name(root: &std::path::Path) -> String {
        crate::session::record_name(root).replace("session-", "analysis-")
    }

    /// The cache to save: every successful measurement of the folder's photos, by cache key.
    /// Once the folder is fully read, entries for files no longer there are dropped.
    pub fn cache_bytes(&mut self, photos: &[Photo], ready: bool) -> Vec<u8> {
        self.dirty = false;
        let mut measured = if ready {
            HashMap::new()
        } else {
            self.cached.clone()
        };
        for p in photos {
            if let Some(Some(m)) = self.measured.get(&p.id) {
                measured.insert(cache_key(p), *m);
            } else if let Some(m) = self.cached.get(&cache_key(p)) {
                measured.insert(cache_key(p), *m);
            }
        }
        let c = Cache {
            version: CACHE_VERSION.to_owned(),
            measured,
        };
        let out = serde_json::to_vec(&c).unwrap_or_default();
        self.cached = c.measured;
        out
    }

    /// Takes in new measurements, works out bursts, moments, ranks and suggestions again when
    /// something changed, and tells the scorer what to measure next. Returns true if anything
    /// changed. `gap` is the burst gap in seconds.
    pub fn tick(&mut self, photos: &[Photo], ready: bool, cur: usize, gap: f64) -> bool {
        let mut changed = false;
        for (id, m) in self.scorer.poll() {
            self.measured.insert(id, m);
            self.dirty = true;
        }
        // Saved measurements for photos now known (once per change in the photos).
        let photos_key = (photos.len(), ready);
        if !self.cached.is_empty() && self.cache_applied != Some(photos_key) {
            self.cache_applied = Some(photos_key);
            for p in photos {
                if !self.measured.contains_key(&p.id)
                    && let Some(m) = self.cached.get(&cache_key(p))
                {
                    self.measured.insert(p.id, Some(*m));
                }
            }
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a few seconds
        let gap_ms = (gap * 1000.0).round() as u64;
        let key = (
            photos.len(),
            ready,
            gap_ms,
            self.measured.len(),
            (self.suggest, self.by_face),
        );
        // While measurements stream in, work things out again at most every 200 ms: about
        // 2 ms for 5,000 photos in a release build, but no need to do it for every photo.
        let only_measured = self
            .key
            .is_some_and(|k| (k.0, k.1, k.2, k.4) == (key.0, key.1, key.2, key.4));
        let due = !only_measured || self.worked_out.elapsed() >= RECOMPUTE_EVERY;
        if self.key != Some(key) && due {
            self.key = Some(key);
            self.work_out(photos, ready, gap);
            self.worked_out = std::time::Instant::now();
            changed = true;
        }
        // Plan again when the current moment changes, the current photo moves a stretch, or the
        // scorer runs low: not on every key press (planning sorts every unmeasured photo).
        let here = self.places.get(cur).map_or(usize::MAX, |p| p.moment);
        let low = self.scorer.queued() < PLAN_AHEAD / 4;
        let plan = (
            here,
            cur / PLAN_STRETCH,
            photos.len(),
            ready,
            self.members.len(),
            low,
        );
        if self.plan != Some(plan) {
            self.plan = Some(plan);
            self.ask(photos, cur);
        }
        changed
    }

    fn work_out(&mut self, photos: &[Photo], ready: bool, gap: f64) {
        let frames: Vec<Option<imai_vision::Frame>> = if ready {
            photos.iter().map(frame).collect()
        } else {
            vec![None; photos.len()]
        };
        let bursts = imai_vision::group_bursts(&frames, gap);
        let (moment, split) = imai_vision::moments(&frames, gap);
        let cameras: Vec<String> = photos.iter().map(camera).collect();
        let m: Vec<Option<Measured>> = photos
            .iter()
            .map(|p| self.measured.get(&p.id).copied().flatten())
            .collect();
        let keys: Vec<Option<f64>> = m.iter().map(|x| x.map(|x| x.key())).collect();
        let scores = imai_vision::normalise(
            &cameras
                .iter()
                .zip(&keys)
                .map(|(c, k)| (c.as_str(), *k))
                .collect::<Vec<_>>(),
        );
        let items: Vec<Item<'_>> = (0..photos.len())
            .map(|i| Item {
                moment: moment[i],
                camera: &cameras[i],
                key: keys[i],
            })
            .collect();
        // Where animals are looked for, only a face says anything: the sharpest part of a frame
        // may be the ground.
        let marks = if self.suggest && !self.by_face {
            assist::first_pass(&items)
        } else {
            vec![Marks::default(); items.len()]
        };
        let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, mi) in moment.iter().enumerate() {
            members.entry(*mi).or_default().push(i);
        }
        let mut places: Vec<Place> = (0..photos.len())
            .map(|i| Place {
                burst: bursts[i],
                moment: moment[i],
                split: split[i],
                score: scores[i],
                of_best: None,
                rank: None,
                marks: marks[i],
                clear: None,
            })
            .collect();
        for frames in members.values() {
            let ks: Vec<Option<f64>> = frames.iter().map(|&i| keys[i]).collect();
            let best = ks.iter().flatten().copied().fold(f64::NAN, f64::max);
            for (pos, r) in imai_vision::rank(&ks).into_iter().enumerate() {
                let i = frames[r];
                if let Some(k) = keys[i] {
                    places[i].rank = Some(pos + 1);
                    if best > 0.0 {
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let pct = (100.0 * (k / best).sqrt()).round().clamp(0.0, 100.0) as u8;
                        places[i].of_best = Some(pct);
                    }
                }
            }
        }
        for frames in members.values() {
            self.best_in_focus(photos, frames, &mut places);
        }
        self.places = places;
        self.members = members;
        self.bursts.clear();
        for (i, p) in self.places.iter().enumerate() {
            if let Some(b) = p.burst {
                self.bursts.entry(b).or_default().push(i);
            }
        }
        self.generation += 1;
    }

    /// Ranks a moment by how sharp the faces are, once that is known of every frame, and
    /// suggests its best if there clearly is one.
    fn best_in_focus(&self, photos: &[Photo], frames: &[usize], places: &mut [Place]) {
        for &i in frames {
            places[i].clear = self.animal.get(&photos[i].id).copied();
            places[i].marks.soft |= self.suggest && places[i].clear.is_some_and(is_soft);
        }
        let keys: Option<Vec<f64>> = frames.iter().map(|&i| places[i].clear).collect();
        let Some(keys) = keys.filter(|k| k.len() > 1 && k.iter().any(|v| *v > 0.0)) else {
            return;
        };
        let best = clear_best(&keys).filter(|_| self.suggest);
        let keys: Vec<Option<f64>> = keys.into_iter().map(Some).collect();
        for (pos, r) in imai_vision::rank(&keys).into_iter().enumerate() {
            let place = &mut places[frames[r]];
            place.rank = Some(pos + 1);
            place.of_best = None;
            place.marks.suggested = best == Some(r);
        }
    }

    /// Photo `i`'s face beside the sharpest of its moment, in words. Frames too close to tell
    /// apart are not ranked.
    pub fn beside_the_best(&self, i: usize) -> &'static str {
        let mine = self.clear(i).unwrap_or(0.0);
        let frames = self.moment_frames(i);
        let best = frames
            .iter()
            .filter_map(|&j| self.clear(j))
            .fold(0.0, f64::max);
        if self.places.get(i).is_some_and(|p| p.marks.suggested) {
            "the sharpest"
        } else if best - mine < LEAD {
            "as sharp as the best"
        } else {
            "less sharp than the best"
        }
    }

    /// How clear the face in photo `i` is ([`imai_vision::clarity::head`]), 0 without one,
    /// `None` until its whole moment was looked at.
    pub fn clear(&self, i: usize) -> Option<f64> {
        self.places.get(i)?.clear
    }

    /// Takes how well the animal is in focus in each photo, by its id.
    pub fn set_animal(&mut self, keys: HashMap<usize, f64>) {
        if self.animal != keys {
            self.animal = keys;
            self.key = None;
        }
    }

    /// Every moment's frames, in capture order.
    pub fn moments(&self) -> impl Iterator<Item = &Vec<usize>> {
        self.members.values()
    }

    /// Asks the scorer for every unmeasured photo: the current moment first, then by distance.
    fn ask(&self, photos: &[Photo], cur: usize) {
        let here = self.places.get(cur).map(|p| p.moment);
        let mut idx: Vec<usize> = (0..photos.len())
            .filter(|&i| {
                let p = &photos[i];
                !self.measured.contains_key(&p.id)
                    && p.meta
                        .as_ref()
                        .and_then(|m| m.inspection.as_ref())
                        .is_some()
            })
            .collect();
        idx.sort_by_key(|&i| {
            let same = here.is_some() && self.places.get(i).map(|p| p.moment) == here;
            (!same, i.abs_diff(cur))
        });
        let jobs = idx
            .into_iter()
            .take(PLAN_AHEAD)
            .map(|i| {
                let p = &photos[i];
                let focus = p
                    .meta
                    .as_ref()
                    .and_then(|m| m.inspection.as_ref())
                    .and_then(|ins| ins.metadata.focus.as_ref())
                    .map(|f| (f.x, f.y, f.width, f.height));
                Job {
                    id: p.id,
                    path: p.path.clone(),
                    focus,
                }
            })
            .collect();
        self.scorer.want(jobs);
    }

    /// Works everything out again on the next tick (the photos were re-sorted).
    pub fn invalidate(&mut self) {
        self.key = None;
        self.plan = None;
        self.cache_applied = None;
    }

    /// Makes the measuring wait while a photo to look at is decoded.
    pub fn hold(&self, on: bool) {
        self.scorer.hold(on);
    }

    /// Sets what was measured for a photo, as if the scorer had (tests, and a photo measured
    /// again).
    #[doc(hidden)]
    pub fn set_measured(&mut self, id: usize, m: Option<Measured>) {
        self.measured.insert(id, m);
        self.key = None;
        self.dirty = true;
    }

    /// Measurements arrived that are not yet worked into the places (ask for a repaint).
    pub fn pending(&self) -> bool {
        self.key.is_some_and(|k| k.3 != self.measured.len())
    }

    /// Every photo has been measured (or failed) and worked into the places.
    pub fn complete(&self) -> bool {
        !self.places.is_empty() && !self.pending() && self.measured.len() >= self.places.len()
    }

    /// A photo's place (by index), once worked out.
    pub fn place(&self, i: usize) -> Option<&Place> {
        self.places.get(i)
    }

    /// What was measured for a photo (by its id): `None` not yet, `Some(None)` could not be.
    pub fn measured(&self, id: usize) -> Option<Option<Measured>> {
        self.measured.get(&id).copied()
    }

    /// The frames of photo `i`'s moment, in capture order (just `i` for a single shot).
    pub fn moment_frames(&self, i: usize) -> Vec<usize> {
        self.places
            .get(i)
            .and_then(|p| self.members.get(&p.moment))
            .cloned()
            .unwrap_or_else(|| vec![i])
    }

    /// The frames of photo `i`'s burst, in capture order (empty for a single shot).
    pub fn burst_frames(&self, i: usize) -> Vec<usize> {
        let burst = self.places.get(i).and_then(|p| p.burst);
        burst
            .and_then(|b| self.bursts.get(&b))
            .cloned()
            .unwrap_or_default()
    }

    /// The moments of photo `i`'s burst, in order: (moment, its frames).
    pub fn burst_moments(&self, i: usize) -> Vec<(usize, Vec<usize>)> {
        let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
        for j in self.burst_frames(i) {
            let m = self.places[j].moment;
            match out.last_mut() {
                Some((lm, v)) if *lm == m => v.push(j),
                _ => out.push((m, vec![j])),
            }
        }
        out
    }

    /// The suggested frame of photo `i`'s moment, if there is one.
    pub fn suggested_in(&self, i: usize) -> Option<usize> {
        self.moment_frames(i)
            .into_iter()
            .find(|&j| self.places.get(j).is_some_and(|p| p.marks.suggested))
    }

    /// Whether every frame of photo `i`'s moment is measured.
    pub fn moment_measured(&self, i: usize) -> bool {
        self.moment_frames(i)
            .iter()
            .all(|&j| self.places.get(j).is_some_and(|p| p.rank.is_some()))
    }

    /// Every place, by index (for the passes and the scorecard).
    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// Each photo's measurement by index, for the last pass.
    pub fn measured_by_index(&self, photos: &[Photo]) -> Vec<Option<Measured>> {
        photos
            .iter()
            .map(|p| self.measured.get(&p.id).copied().flatten())
            .collect()
    }
}

/// A photo's camera: model and serial, so two bodies are kept apart.
pub fn camera(p: &Photo) -> String {
    p.meta
        .as_ref()
        .and_then(|m| m.inspection.as_ref())
        .map(|i| {
            format!(
                "{} {}",
                i.metadata.model.as_deref().unwrap_or(""),
                i.metadata.serial.as_deref().unwrap_or("")
            )
        })
        .unwrap_or_default()
}

/// A photo's capture time in seconds, when known.
pub fn captured_seconds(p: &Photo) -> Option<f64> {
    let t = p
        .meta
        .as_ref()?
        .inspection
        .as_ref()?
        .metadata
        .captured
        .as_ref()?;
    Some(imai_vision::seconds(
        i64::from(t.year),
        u32::from(t.month),
        u32::from(t.day),
        (u32::from(t.hour), u32::from(t.minute), u32::from(t.second)),
        t.nanos,
    ))
}

/// What grouping needs to know about a photo.
fn frame(p: &Photo) -> Option<imai_vision::Frame> {
    let meta = p.meta.as_ref()?;
    let m = &meta.inspection.as_ref()?.metadata;
    Some(imai_vision::Frame {
        camera: camera(p),
        t: captured_seconds(p)?,
        pre_capture: meta.pre_capture,
        focus_at: m.focus.as_ref().map(|f| (f.x, f.y)),
    })
}
