// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the coach looks at in the open folder: the decided photos, or a fair share of them.

use std::sync::Arc;

use imai_cull::book::Decision;

use super::Viewer;
use crate::coach::assess::Job;
use crate::coach::report::{self, Photo, Report};
use crate::coach::{MOST, MOST_RAW};
use crate::session;

/// `n` of `v`, evenly spread, in order.
fn spread(v: &[usize], n: usize) -> Vec<usize> {
    if v.len() <= n {
        return v.to_vec();
    }
    (0..n).map(|i| v[i * v.len() / n]).collect()
}

/// At most `most` photos: kept and rejected ones half and half when there are more, each
/// spread over the session.
pub(super) fn choose(kept: &[usize], rejected: &[usize], most: usize) -> Vec<usize> {
    let half = most / 2;
    let k = kept
        .len()
        .min(half.max(most.saturating_sub(rejected.len())));
    let mut out = spread(kept, k);
    out.extend(spread(rejected, most - k));
    out.sort_unstable();
    out
}

impl Viewer {
    /// Photos picked or rejected.
    pub fn decided(&self) -> usize {
        let is = |p| self.cull.decision(p).is_some();
        self.lib.photos.iter().filter(|p| is(p)).count()
    }

    fn coached(&self) -> Vec<usize> {
        let with = |d: Decision| -> Vec<usize> {
            self.lib
                .photos
                .iter()
                .enumerate()
                .filter(|(_, p)| self.cull.decision(p) == Some(d))
                .map(|(i, _)| i)
                .collect()
        };
        choose(&with(Decision::Pick), &with(Decision::Reject), MOST)
    }

    fn coach_job(&self, i: usize, raw: bool) -> Option<Job> {
        let p = self.lib.photos.get(i)?;
        let focus = p
            .meta
            .as_ref()
            .and_then(|m| m.inspection.as_ref())
            .and_then(|m| m.metadata.focus.as_ref())
            .map(|f| (f.x, f.y));
        Some(Job {
            id: session::photo_id(p),
            path: p.path.clone(),
            focus,
            raw,
        })
    }

    /// The photos still to measure.
    pub fn coach_jobs(&self) -> Vec<Job> {
        let chosen = self.coached();
        let raw = chosen.len().div_ceil(MOST_RAW).max(1);
        chosen
            .iter()
            .enumerate()
            .filter_map(|(n, &i)| self.coach_job(i, n % raw == 0))
            .filter(|j| self.coach.wants(&j.id))
            .collect()
    }

    /// The report on what is measured so far; worked out again only when something changed.
    pub fn coach_report(&mut self) -> Arc<Report> {
        let key = [
            self.coach.generation,
            self.cull.generation,
            self.analysis.generation,
            self.sort_generation,
        ];
        if let Some((k, r)) = &self.coach_report
            && *k == key
        {
            return Arc::clone(r);
        }
        let shots = self.shots();
        #[allow(clippy::cast_possible_truncation)] // fractions
        let photos: Vec<Photo<'_>> = self
            .lib
            .photos
            .iter()
            .enumerate()
            .filter(|(_, p)| self.cull.decision(p).is_some())
            .filter_map(|(index, p)| {
                let seen = *self.coach.get(&session::photo_id(p))?;
                let focus = self.coach_job(index, false)?.focus;
                Some(Photo {
                    index,
                    shot: &shots[index],
                    focus: focus.map(|(x, y)| (x as f32, y as f32)),
                    seen,
                })
            })
            .collect();
        let mut r = report::build(&photos);
        r.summary.day = self
            .lib
            .photos
            .iter()
            .filter_map(session::captured)
            .min()
            .map(|t| t.chars().take(10).collect())
            .unwrap_or_default();
        let r = Arc::new(r);
        self.coach_report = Some((key, Arc::clone(&r)));
        r
    }

    /// Example photos to decode for the lessons.
    pub fn coach_pictures(&self, r: &Report) -> Vec<(usize, Job, Option<[f32; 4]>)> {
        r.lessons
            .iter()
            .flat_map(|l| &l.examples)
            .filter(|i| !self.coach.pictures.contains_key(i))
            .filter_map(|&i| {
                let job = self.coach_job(i, false)?;
                let animal = self.coach.get(&job.id).and_then(|a| a.animal);
                Some((i, job, animal))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::choose;

    #[test]
    fn a_large_session_is_looked_at_evenly_and_a_small_one_whole() {
        let v = |a: usize, b: usize| (a..b).collect::<Vec<_>>();
        assert_eq!(choose(&v(0, 5), &v(5, 9), 400), v(0, 9));
        let many = choose(&v(0, 1000), &v(1000, 4000), 400);
        assert_eq!(many.len(), 400);
        assert_eq!(many.iter().filter(|i| **i < 1000).count(), 200);
        assert!(many.contains(&0) && many.iter().any(|i| *i > 3900));
        // Few keepers: all of them, and the rest from the rejects.
        let few = choose(&v(0, 30), &v(30, 2000), 400);
        assert_eq!(
            (few.len(), few.iter().filter(|i| **i < 30).count()),
            (400, 30)
        );
        let few = choose(&v(0, 2000), &v(2000, 2010), 400);
        assert_eq!(
            (few.len(), few.iter().filter(|i| **i >= 2000).count()),
            (400, 10)
        );
    }
}
