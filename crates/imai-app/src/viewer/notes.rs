// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What Field Notes looks at in the open folder: the decided photos, or a fair share of them;
//! every photo's quality score, the best in focus of each moment, and Autopick.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use imai_cull::book::{Decision, Edit, PhotoKey};
use imai_vision::autopick::{self, Choice, Frame, Rules};
use imai_vision::clarity::Verdict;
use imai_vision::keeper::Keeper;
use imai_vision::quality::Parts;
use imai_vision::taste::{Example, Look, Taste};

use super::Viewer;
use crate::library::Photo;
use crate::notes::assess::{Job, More};
use crate::notes::report::{self, Assessed, Eye, Report};
use crate::notes::{MOST, MOST_RAW};
use crate::session;

/// Which photo a measurement belongs to. With the time, because cameras use names again and
/// uncompressed files are all of one size.
pub(crate) fn id(p: &Photo) -> String {
    let when = session::captured(p).unwrap_or_default();
    format!("{} {when}", session::photo_id(p))
}

/// The same from a photo's key.
fn key_id(k: &PhotoKey) -> String {
    format!("{} {}", k.id(), k.captured.as_deref().unwrap_or_default())
}

/// Sixty-four bits of an id (FNV-1a, then mixed), the same on every run and computer.
fn draw(id: &str) -> u64 {
    let h = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let h = (h ^ (h >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^ (h >> 33)
}

/// At most `most` photos, drawn by lot, so every share on the page is that of the whole
/// session. The lot hangs on the photo itself: after more culling mostly the same are drawn
/// again, and few are left to measure.
pub(super) fn choose(mut ids: Vec<(usize, String)>, most: usize) -> Vec<usize> {
    ids.sort_by_cached_key(|(_, id)| draw(id));
    ids.truncate(most);
    ids.into_iter().map(|(i, _)| i).collect()
}

/// In so many of the next photos the face is looked for before anything else is measured, so the
/// Close-up is on it when they come up.
const LEAD: usize = 24;
/// A photo behind the one shown is as urgent as one this many times as far ahead.
const BEHIND: usize = 4;

/// So much less sharp ([`crate::analysis::Place::clear`]) hardly shows.
const NEARLY_AS_SHARP: f64 = 0.06;

/// What the learner is told about a photo by itself; its place in the moment is left out.
fn look(a: &Assessed) -> Look {
    let parts = a.parts();
    let yes = |b: bool| if b { 100 } else { 0 };
    let doing = a.doing.unwrap_or(0);
    let flight = imai_id::search::Doing::Flight.bit();
    let eye = match (a.eye_sharp(), a.eye.at()) {
        (Some(sharp), _) => yes(sharp),
        (None, Some(_)) => 60,
        (None, None) => 50,
    };
    [
        parts.sharpness.unwrap_or(0),
        parts.light,
        parts.framing.unwrap_or(50),
        parts.size.unwrap_or(0),
        0,
        0,
        yes(a.verdict == Verdict::Sharp),
        eye,
        yes(doing & flight != 0),
        yes(doing & !flight != 0),
        0,
    ]
}

impl Viewer {
    /// Photos picked, and photos picked or rejected. Asked for many times a frame, so counted
    /// only when marks or the photos change.
    pub fn decided(&self) -> (usize, usize) {
        let key = (self.cull.generation, self.lib.photos.len(), self.ready);
        if let Some((k, n)) = self.decided.get()
            && k == key
        {
            return n;
        }
        let photos = self.lib.photos.iter();
        let n = photos
            .filter_map(|p| self.cull.decision(p))
            .fold((0, 0), |n, d| {
                (n.0 + usize::from(d == Decision::Pick), n.1 + 1)
            });
        self.decided.set(Some((key, n)));
        n
    }

    /// Every decided photo once they are all measured (in the background, for their scores),
    /// else a fair share of them.
    fn noted(&self) -> Vec<usize> {
        let photos = self.lib.photos.iter().enumerate();
        let decided: Vec<(usize, String)> = photos
            .filter(|(_, p)| self.cull.decision(p).is_some())
            .map(|(i, p)| (i, id(p)))
            .collect();
        let all = decided.iter().all(|(_, id)| self.notes.get(id).is_some());
        choose(decided, if all { usize::MAX } else { MOST })
    }

    /// Scores by these weights from now on.
    pub fn set_weights(&mut self, weights: [u32; 4]) {
        if self.weights != weights {
            self.weights = weights;
            // Everything worked out from the scores is out of date.
            self.notes.generation += 1;
        }
    }

    /// Photos decided by Autopick. Counted again only when marks or its choices change.
    pub fn autopicked(&self) -> usize {
        if self.notes.autos() == 0 {
            return 0;
        }
        let photos = self.lib.photos.len();
        let key = (self.cull.generation, photos, self.notes.autos());
        if let Some((k, n)) = self.autopicked.get()
            && k == key
        {
            return n;
        }
        let n = (0..photos).filter(|&i| self.is_auto(i)).count();
        self.autopicked.set(Some((key, n)));
        n
    }

    fn notes_job(&self, i: usize, raw: bool) -> Option<Job> {
        let p = self.lib.photos.get(i)?;
        let focus = p
            .meta
            .as_ref()
            .and_then(|m| m.inspection.as_ref())
            .and_then(|m| m.metadata.focus.as_ref())
            .map(|f| (f.x, f.y));
        let id = id(p);
        Some(Job {
            told: self.notes.told_face(&id),
            id,
            path: p.path.clone(),
            moment: self.analysis.place(i).map_or(usize::MAX - i, |a| a.moment),
            focus,
            raw,
            more: None,
            quick: false,
        })
    }

    /// The decided photos still to measure for Field Notes, and how many there are in all.
    pub fn notes_jobs(&mut self) -> (Arc<Vec<Job>>, usize) {
        let key = [
            self.notes.generation,
            self.cull.generation,
            self.sort_generation,
            self.names.generation,
        ];
        if let Some((k, jobs, all)) = &self.notes_todo
            && *k == key
        {
            return (Arc::clone(jobs), *all);
        }
        let chosen = self.noted();
        let jobs: Vec<Job> = chosen
            .iter()
            .enumerate()
            .filter_map(|(n, &i)| self.notes_job(i, n < MOST_RAW))
            .filter(|j| self.notes.wants(j))
            .map(|j| Job {
                // Measured already for its score: only the RAW data is missing.
                more: self.notes.get(&j.id).map(|a| (*a, More::Room)),
                ..j
            })
            .collect();
        // Those picked since the shoot was sorted are looked at one by one, whatever was drawn,
        // and before anything else.
        let new: Vec<usize> = self.new_picks();
        let mut all = chosen.len();
        let mut first = Vec::new();
        for i in new {
            let Some(j) = self.notes_job(i, false) else {
                continue;
            };
            all += usize::from(!chosen.contains(&i));
            let seen = self.notes.get(&j.id).copied();
            if self.notes.is_unreadable(&j.id) {
                continue;
            }
            match seen {
                None => first.push(j),
                Some(a) if !a.closer_tried => first.push(Job {
                    more: Some((a, More::Closer)),
                    ..j
                }),
                Some(_) => {}
            }
        }
        first.extend(
            jobs.into_iter()
                .filter(|j| !first.iter().any(|f| f.id == j.id))
                .collect::<Vec<_>>(),
        );
        let jobs = Arc::new(first);
        self.notes_todo = Some((key, Arc::clone(&jobs), all));
        (jobs, all)
    }

    /// What is still to measure for the scores of the whole folder: from the photo shown
    /// outwards, and the best frames of each burst again at full size.
    pub fn score_jobs(&self) -> Vec<Job> {
        let mut out: Vec<((u8, usize, usize), Job)> = Vec::new();
        // The user goes forward: what comes next is needed long before what is behind.
        let far = |i: usize| match i.checked_sub(self.cur) {
            Some(n) => n,
            None => (self.cur - i).saturating_mul(BEHIND),
        };
        let soon = |i: usize| i >= self.cur && i - self.cur <= LEAD;
        for frames in self.analysis.moments() {
            let near = frames.iter().map(|&i| far(i)).min().unwrap_or(usize::MAX);
            let jobs: Vec<(usize, Job)> = frames
                .iter()
                .filter_map(|&i| Some((i, self.notes_job(i, false)?)))
                .collect();
            let before = out.len();
            out.extend(
                jobs.iter()
                    .filter(|(_, j)| self.notes.wants(j))
                    // The photo shown first and those about to be, then their neighbours.
                    .map(|(i, j)| {
                        let j = Job {
                            quick: true,
                            ..j.clone()
                        };
                        if soon(*i) {
                            ((0, far(*i), 0), j)
                        } else {
                            ((2, near, far(*i)), j)
                        }
                    }),
            );
            if out.len() > before {
                continue;
            }
            let seen: Vec<((usize, &Job), Assessed)> = jobs
                .iter()
                .filter_map(|(i, j)| Some(((*i, j), *self.notes.get(&j.id)?)))
                .collect();
            let stage = if near <= LEAD { 1 } else { 2 };
            for ((_, j), a) in seen {
                if !a.closer_tried && !self.notes.is_unreadable(&j.id) {
                    let more = Some((a, More::Closer));
                    out.push(((stage, near, usize::MAX), Job { more, ..j.clone() }));
                }
            }
        }
        out.sort_by_key(|j| j.0);
        out.into_iter().map(|j| j.1).collect()
    }

    /// Whether a face is still to be looked for in the photo shown or one of the next few.
    pub fn faces_wanted_soon(&self) -> bool {
        let next = self.lib.photos.iter().skip(self.cur).take(LEAD + 1);
        next.map(id)
            .any(|id| self.notes.get(&id).is_none() && !self.notes.is_unreadable(&id))
    }

    /// Changes when there may be something new to score.
    pub fn scored_key(&self) -> [u64; 5] {
        [
            self.cull.generation,
            self.notes.generation,
            self.analysis.generation,
            self.sort_generation,
            self.lib.photos.len() as u64,
        ]
    }

    /// Photos scored (or not readable), and all.
    pub fn scored(&self) -> (usize, usize) {
        let photos = self.lib.photos.iter();
        let done = photos.filter(|p| {
            let id = id(p);
            self.notes.get(&id).is_some() || self.notes.is_unreadable(&id)
        });
        (done.count(), self.lib.photos.len())
    }

    /// How many photos had the second, slower look at full size.
    pub fn looked_closer_at(&self) -> usize {
        let photos = self.lib.photos.iter();
        let seen = photos.filter_map(|p| self.notes.get(&id(p)));
        seen.filter(|a| a.closer_tried).count()
    }

    /// Nothing is left to score.
    pub fn scores_complete(&self) -> bool {
        self.ready
            && self.notes.is_ready()
            && self.analysis.complete()
            && self.score_jobs().is_empty()
    }

    /// How well each measured photo (by [`Photo::id`]) is in focus, to compare within its
    /// moment.
    pub(super) fn focus_keys(&self) -> HashMap<usize, f64> {
        let mut out = HashMap::new();
        for frames in self.analysis.moments() {
            let photos: Vec<(&Photo, String)> = frames
                .iter()
                .filter_map(|&i| self.lib.photos.get(i))
                .map(|p| (p, id(p)))
                .collect();
            let seen: Vec<(usize, Assessed)> = photos
                .iter()
                .filter_map(|(p, id)| Some((p.id, *self.notes.get(id)?)))
                .collect();
            // Once the face of every frame was looked at in full size, and not before.
            let known = |(p, id): &(&Photo, String)| {
                self.notes.is_unreadable(id)
                    || seen
                        .iter()
                        .any(|(s, a)| *s == p.id && (a.closer_tried || a.animal.is_none()))
            };
            if !photos.iter().all(known) {
                continue;
            }
            for (p, _) in &photos {
                let a = seen.iter().find(|(s, _)| *s == p.id);
                let clear = a.and_then(|(_, a)| a.closer);
                out.insert(p.id, clear.map_or(0.0, f64::from));
            }
        }
        out
    }

    /// A photo's quality score and its parts, once measured.
    pub fn quality(&self, i: usize) -> Option<(u8, Parts)> {
        let parts = self.notes.get(&id(self.lib.photos.get(i)?))?.parts();
        Some((parts.score_by(self.weights)?, parts))
    }

    /// The head in photo `i`, if it was found: middle and half its size, as fractions of the
    /// frame ([`Assessed::head`]).
    pub fn head(&self, i: usize) -> Option<[f32; 3]> {
        self.notes.get(&id(self.lib.photos.get(i)?))?.head
    }

    /// All that was measured in photo `i`.
    pub fn assessed(&self, i: usize) -> Option<Assessed> {
        self.notes.get(&id(self.lib.photos.get(i)?)).copied()
    }

    /// What is known about the eye in photo `i`.
    pub fn eye(&self, i: usize) -> Eye {
        let seen = self.lib.photos.get(i).and_then(|p| self.notes.get(&id(p)));
        seen.map_or(Eye::Unknown, |a| a.eye)
    }

    /// What the animal in photo `i` does ([`imai_id::search::Doing::bit`]s).
    pub fn doing(&self, i: usize) -> u8 {
        let seen = self.lib.photos.get(i).and_then(|p| self.notes.get(&id(p)));
        seen.and_then(|a| a.doing).unwrap_or(0)
    }

    /// What can be said about how sharp the animal's face in photo `i` is.
    pub fn face_in_words(&self, i: usize) -> &'static str {
        let Some(a) = self.assessed(i) else {
            return "measuring…";
        };
        match (a.closer, a.verdict) {
            _ if a.animal.is_none() => "no animal found",
            _ if !a.closer_tried => "measuring…",
            (None, _) => "no face to judge",
            (Some(_), Verdict::Sharp) if self.is_below_usual(&a) => {
                "the face is sharp, but less than you usually keep"
            }
            (Some(_), Verdict::Sharp) => "the face is sharp",
            (Some(_), Verdict::Unknown) => "not sure, look at the Close-up",
            (Some(_), Verdict::SubjectMoved) => "the face is soft: the animal moved",
            (Some(_), Verdict::CameraShake) => "the face is soft: the camera moved",
            (Some(_), Verdict::FocusMiss) => "the face is soft: the focus is elsewhere",
            (Some(_), Verdict::Soft) => "the face is soft",
        }
    }

    fn is_below_usual(&self, a: &Assessed) -> bool {
        let sharp = a.parts().sharpness;
        sharp.zip(self.usual).is_some_and(|(s, u)| s < u)
    }

    /// Whether photo `i`'s sharpness was measured on the head.
    pub fn is_on_head(&self, i: usize) -> bool {
        self.lib
            .photos
            .get(i)
            .and_then(|p| self.notes.get(&id(p)))
            .is_some_and(|a| a.closer.is_some() || a.on_head)
    }

    /// Whether Autopick decided a photo and the user has not since.
    pub fn is_auto(&self, i: usize) -> bool {
        self.lib.photos.get(i).is_some_and(|p| {
            self.notes.auto(&id(p)).is_some_and(|picked| {
                self.cull.decision(p)
                    == Some(if picked {
                        Decision::Pick
                    } else {
                        Decision::Reject
                    })
            })
        })
    }

    /// Applies the user's own edits as one undoable step: what they decide is no longer
    /// Autopick's.
    pub(super) fn apply_edits(&mut self, edits: Vec<(PhotoKey, Edit)>, all: &[Photo]) {
        for (k, e) in &edits {
            if matches!(e, Edit::Decide(_)) {
                self.notes.clear_auto(&key_id(k));
            }
        }
        self.cull.apply(edits, all);
        let decided = self.decided().1;
        self.tempo.note(Instant::now(), decided);
    }

    /// Photos were decided or taken back in another way: not the user's pace.
    pub(super) fn skip_tempo(&mut self) {
        let decided = self.decided().1;
        self.tempo.skip(Instant::now(), decided);
    }

    /// The frame of photo `i`'s burst to look at first, if one stands out: the one the user
    /// would most likely keep, once that is learned ([`Keeper`]), else the one with the
    /// sharpest face.
    pub fn best_of_burst(&self, i: usize) -> Option<usize> {
        let frames = self.analysis.burst_frames(i);
        match &self.keeper {
            Some(k) => self
                .likely_kept(k, &frames)
                .or_else(|| self.sharpest_of(&frames)),
            None => self.sharpest_of(&frames),
        }
    }

    /// Of these frames, all of them good, the one the user would most likely keep; `None` until
    /// that is learned, or if none stands out.
    pub(super) fn liked_best(&self, frames: &[usize]) -> Option<usize> {
        self.likely_kept(self.keeper.as_ref()?, frames)
    }

    /// The frame of `frames` the user would most likely keep. Only among sharp faces hardly less
    /// sharp than the sharpest: what they like never makes up for a softer photo.
    fn likely_kept(&self, k: &Keeper, frames: &[usize]) -> Option<usize> {
        let seen: Option<Vec<(usize, Assessed, f64)>> = frames
            .iter()
            .map(|&j| Some((j, self.assessed(j)?, self.analysis.clear(j)?)))
            .collect();
        let mut seen = seen?;
        let sharpest = seen.iter().map(|s| s.2).fold(0.0, f64::max);
        seen.retain(|s| s.1.verdict == Verdict::Sharp && sharpest - s.2 <= NEARLY_AS_SHARP);
        let looks: Vec<Look> = seen.iter().map(|s| look(&s.1)).collect();
        seen.get(k.choose(&looks)?).map(|s| s.0)
    }

    fn sharpest_of(&self, frames: &[usize]) -> Option<usize> {
        let clear: Option<Vec<f64>> = frames.iter().map(|&j| self.analysis.clear(j)).collect();
        let best = crate::analysis::clear_best(&clear?)?;
        frames.get(best).copied()
    }

    /// Passes on how well the animal is in focus, at most once a second while it streams in.
    pub(super) fn focus_tick(&mut self, ctx: &egui::Context) {
        let from = [self.notes.generation, self.analysis.generation];
        if let Some((f, at)) = self.focus_from {
            if f == from {
                return;
            }
            if at.elapsed() < Duration::from_secs(1) && self.notes.is_running() {
                ctx.request_repaint_after(Duration::from_secs(1));
                return;
            }
        }
        self.focus_from = Some((from, Instant::now()));
        let keys = self.focus_keys();
        self.analysis.set_animal(keys);
    }

    /// What the learner is told about every photo; `None` for one not measured, or in a moment
    /// that is not measured to the end.
    fn looks(&self) -> Vec<Option<Look>> {
        let keys = self.focus_keys();
        let mut out = vec![None; self.lib.photos.len()];
        for frames in self.analysis.moments() {
            let seen: Option<Vec<(usize, Assessed, f64)>> = frames
                .iter()
                .map(|&i| {
                    let p = self.lib.photos.get(i)?;
                    let a = *self.notes.get(&id(p))?;
                    if !a.closer_tried && a.animal.is_some() {
                        return None;
                    }
                    Some((i, a, keys.get(&p.id).copied().unwrap_or(0.0)))
                })
                .collect();
            let Some(mut seen) = seen else { continue };
            seen.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
            let last = seen.len() - 1;
            for (place, (i, a, _)) in seen.iter().enumerate() {
                let rank = ((last - place) * 100)
                    .checked_div(last)
                    .and_then(|r| u8::try_from(r).ok())
                    .unwrap_or(100);
                let mut look = look(a);
                look[4] = rank;
                look[5] = if place == 0 { 100 } else { 0 };
                look[10] = if last == 0 { 100 } else { 0 };
                out[*i] = Some(look);
            }
        }
        out
    }

    /// The user's own decisions so far, to learn from. Autopick's are not theirs.
    pub fn decisions(&self) -> Vec<Example> {
        let looks = self.looks();
        self.lib
            .photos
            .iter()
            .enumerate()
            .zip(looks)
            .filter_map(|((i, p), look)| {
                let kept = self.cull.decision(p)? == Decision::Pick;
                (!self.is_auto(i)).then_some(Example {
                    look: look?,
                    kept,
                    moment: self.analysis.place(i)?.moment,
                })
            })
            .collect()
    }

    /// This shoot, as a number: another card in the same drive is another shoot.
    pub fn shoot_key(&self) -> String {
        let first = self.lib.photos.iter().filter_map(session::captured).min();
        let name = format!("{} {}", self.lib.root.display(), first.unwrap_or_default());
        format!("{:016x}", draw(&name))
    }

    /// What Autopick would do, by photo: as the user would, once that is `taste`, else by
    /// `rules`.
    pub fn autopick_plan(&self, rules: Rules, taste: Option<&Taste>) -> Vec<Choice> {
        if let Some(t) = taste {
            let frames: Vec<(usize, Option<Look>, bool)> = self
                .lib
                .photos
                .iter()
                .zip(self.looks())
                .enumerate()
                .map(|(i, (p, look))| {
                    let place = self.analysis.place(i);
                    let moment = place.map_or(usize::MAX - i, |a| a.moment);
                    (moment, look, self.cull.decision(p).is_some())
                })
                .collect();
            return t.choose(&frames);
        }
        let keys = self.focus_keys();
        let frames: Vec<Frame> = self
            .lib
            .photos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let seen = self.notes.get(&id(p));
                Frame {
                    // A photo not placed yet stands alone.
                    moment: self.analysis.place(i).map_or(usize::MAX - i, |a| a.moment),
                    score: seen.and_then(|a| a.parts().score_by(self.weights)),
                    sharp: seen.is_some_and(|a| a.verdict == Verdict::Sharp),
                    focus: keys.get(&p.id).copied().unwrap_or(0.0),
                    decided: self.cull.decision(p).is_some(),
                }
            })
            .collect();
        autopick::choose(&frames, rules)
    }

    /// Autopick: picks and rejects by [`Viewer::autopick_plan`], as one undoable step. Returns how many of each.
    pub fn autopick(&mut self, rules: Rules, taste: Option<&Taste>) -> (usize, usize) {
        let plan = self.autopick_plan(rules, taste);
        let mut edits = Vec::new();
        let mut auto = Vec::new();
        for (p, c) in self.lib.photos.iter().zip(plan) {
            let d = match c {
                Choice::Pick => Decision::Pick,
                Choice::Reject => Decision::Reject,
                Choice::Leave => continue,
            };
            edits.push((session::key(p), Edit::Decide(Some(d))));
            auto.push((id(p), d == Decision::Pick));
        }
        let picked = auto.iter().filter(|a| a.1).count();
        let counts = (picked, auto.len() - picked);
        self.notes.set_auto(auto);
        let all = self.all_photos();
        self.cull.apply(edits, &all);
        self.skip_tempo();
        counts
    }

    /// The report on what is measured so far; worked out again only when something changed.
    pub fn notes_report(&mut self) -> Arc<Report> {
        let key = [
            self.notes.generation,
            self.cull.generation,
            self.analysis.generation,
            self.sort_generation,
        ];
        if let Some((k, r)) = &self.notes_report
            && *k == key
        {
            return Arc::clone(r);
        }
        let shots = self.shots();
        let mut chosen = self.noted();
        chosen.sort_unstable();
        #[allow(clippy::cast_possible_truncation)] // fractions
        let photos: Vec<report::Photo<'_>> = chosen
            .into_iter()
            .filter_map(|index| {
                let job = self.notes_job(index, false)?;
                let seen = *self.notes.get(&job.id)?;
                let focus = job.focus;
                Some(report::Photo {
                    index,
                    moment: self
                        .analysis
                        .place(index)
                        .map_or(usize::MAX - index, |a| a.moment),
                    auto: self.is_auto(index),
                    shot: &shots[index],
                    focus: focus.map(|(x, y)| (x as f32, y as f32)),
                    seen,
                })
            })
            .collect();
        let mut r = report::build(&photos, self.weights);
        r.summary.day = self
            .lib
            .photos
            .iter()
            .filter_map(session::captured)
            .min()
            .map(|t| t.chars().take(10).collect())
            .unwrap_or_default();
        (r.summary.kept, r.summary.decided) = self.decided();
        let r = Arc::new(r);
        self.notes_report = Some((key, Arc::clone(&r)));
        r
    }

    /// Example photos to decode for the lessons.
    pub fn notes_pictures(&self, r: &Report) -> Vec<(usize, Job, Option<[f32; 4]>)> {
        r.lessons
            .iter()
            .flat_map(|l| &l.examples)
            .filter(|i| !self.notes.pictures.contains_key(i))
            .filter_map(|&i| {
                let job = self.notes_job(i, false)?;
                let animal = self.notes.get(&job.id).and_then(|a| a.animal);
                Some((i, job, animal))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::choose;

    #[test]
    fn a_large_session_is_drawn_from_fairly_and_a_small_one_looked_at_whole() {
        let ids = |r: std::ops::Range<usize>| -> Vec<(usize, String)> {
            r.map(|i| (i, format!("100NCZ_8/DSC_{i:04}.NEF 25000000")))
                .collect()
        };
        let mut all = choose(ids(0..9), 400);
        all.sort_unstable();
        assert_eq!(all, (0..9).collect::<Vec<_>>());
        // The first tenth kept: about a tenth of those drawn, so the shares stay true.
        let many = choose(ids(0..4000), 400);
        assert_eq!(many.len(), 400);
        let kept = many.iter().filter(|i| **i < 400).count();
        assert!((25..=55).contains(&kept), "{kept}");
        // Some more culled: mostly the same photos.
        let more = choose(ids(0..4400), 400);
        let same = more.iter().filter(|i| many.contains(i)).count();
        assert!(same > 340, "{same}");
    }
}
