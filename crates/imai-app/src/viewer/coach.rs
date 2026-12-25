// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the coach looks at in the open folder: the decided photos, or a fair share of them.

use std::sync::Arc;

use super::Viewer;
use crate::coach::assess::Job;
use crate::coach::report::{self, Report};
use crate::coach::{MOST, MOST_RAW};
use crate::library::Photo;
use crate::session;

/// Which photo a measurement belongs to. With the time, because cameras use names again and
/// uncompressed files are all of one size.
fn id(p: &Photo) -> String {
    let when = session::captured(p).unwrap_or_default();
    format!("{} {when}", session::photo_id(p))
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

impl Viewer {
    /// Photos picked or rejected.
    pub fn decided(&self) -> usize {
        let is = |p| self.cull.decision(p).is_some();
        self.lib.photos.iter().filter(|p| is(p)).count()
    }

    fn coached(&self) -> Vec<usize> {
        let photos = self.lib.photos.iter().enumerate();
        choose(
            photos
                .filter(|(_, p)| self.cull.decision(p).is_some())
                .map(|(i, p)| (i, id(p)))
                .collect(),
            MOST,
        )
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
            id: id(p),
            path: p.path.clone(),
            focus,
            raw,
        })
    }

    /// The photos still to measure.
    pub fn coach_jobs(&self) -> Vec<Job> {
        let chosen = self.coached();
        chosen
            .iter()
            .enumerate()
            .filter_map(|(n, &i)| self.coach_job(i, n < MOST_RAW))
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
        let mut chosen = self.coached();
        chosen.sort_unstable();
        #[allow(clippy::cast_possible_truncation)] // fractions
        let photos: Vec<report::Photo<'_>> = chosen
            .into_iter()
            .filter_map(|index| {
                let job = self.coach_job(index, false)?;
                let seen = *self.coach.get(&job.id)?;
                let focus = job.focus;
                Some(report::Photo {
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
