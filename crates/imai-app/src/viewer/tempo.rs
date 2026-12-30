// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! How fast the user culls, and so about how long the rest takes. Pauses do not count.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A longer time between two decisions is a pause: only this much of it counts.
const PAUSE: Duration = Duration::from_secs(45);
/// Decisions looked back on: the last ones say most about those to come.
const BACK: usize = 60;
/// Before anything is said: photos decided, and the time spent on them.
const FROM: (usize, Duration) = (20, Duration::from_secs(45));

/// The photos decided so far, and how long they took.
#[derive(Debug, Default)]
pub(super) struct Tempo {
    /// When something was last decided, and how many photos were then.
    last: Option<(Instant, usize)>,
    /// Time spent, and photos decided in it.
    steps: VecDeque<(Duration, usize)>,
}

impl Tempo {
    /// The folder now has `decided` photos decided.
    pub(super) fn note(&mut self, now: Instant, decided: usize) {
        if let Some((at, before)) = self.last
            && decided > before
        {
            let took = now.saturating_duration_since(at).min(PAUSE);
            self.steps.push_back((took, decided - before));
            if self.steps.len() > BACK {
                self.steps.pop_front();
            }
        }
        // Taking back or changing a decision takes time too: it counts with the next one.
        if self.last.is_none_or(|(_, before)| decided > before) {
            self.last = Some((now, decided));
        } else if let Some((_, before)) = &mut self.last {
            *before = decided;
        }
    }

    /// Something else decided photos (Autopick): they say nothing about the user's pace.
    pub(super) fn skip(&mut self, now: Instant, decided: usize) {
        self.last = Some((now, decided));
    }

    /// How long `left` more photos take, once that can be told.
    #[allow(clippy::cast_precision_loss)] // thousands of photos
    pub(super) fn time_for(&self, left: usize) -> Option<Duration> {
        let photos: usize = self.steps.iter().map(|s| s.1).sum();
        let spent: Duration = self.steps.iter().map(|s| s.0).sum();
        (photos >= FROM.0 && spent >= FROM.1)
            .then(|| spent.div_f64(photos as f64).mul_f64(left as f64))
    }
}

/// "about 40 min": no finer than it can be known.
pub(super) fn about(t: Duration) -> String {
    let minutes = t.as_secs().div_ceil(60);
    match minutes {
        0 | 1 => "about a minute".to_owned(),
        2..=10 => format!("about {minutes} min"),
        11..=57 => format!("about {} min", (minutes + 2) / 5 * 5),
        _ => {
            let quarters = (minutes + 7) / 15;
            let (h, m) = (quarters / 4, quarters % 4 * 15);
            if m == 0 {
                format!("about {h} h")
            } else {
                format!("about {h} h {m} min")
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn the_time_left_follows_the_pace_and_leaves_pauses_out() {
        let mut t = Tempo::default();
        let mut now = Instant::now();
        t.note(now, 100);
        assert_eq!(t.time_for(1000), None);
        // Three seconds a photo, with a lunch in the middle.
        for i in 1..=60 {
            now += Duration::from_secs(if i == 30 { 3600 } else { 3 });
            t.note(now, 100 + i);
        }
        let got = t.time_for(1000).unwrap().as_secs();
        assert!((3000..4000).contains(&got), "{got}");
        // A burst of ten at once: faster from now on.
        for i in 1..=60 {
            now += Duration::from_secs(5);
            t.note(now, 160 + 10 * i);
        }
        assert_eq!(t.time_for(1000).unwrap().as_secs(), 500);
        // Autopick decides hundreds at once: nothing changes.
        t.skip(now, 2000);
        assert_eq!(t.time_for(1000).unwrap().as_secs(), 500);
        // Taken back and decided again: one photo, the time of both.
        now += Duration::from_secs(4);
        t.note(now, 1999);
        now += Duration::from_secs(4);
        t.note(now, 2000);
        assert_eq!(t.steps.back(), Some(&(Duration::from_secs(8), 1)));
    }

    #[test]
    fn the_time_is_told_no_finer_than_it_is_known() {
        let say = |s| about(Duration::from_secs(s));
        assert_eq!(say(20), "about a minute");
        assert_eq!(say(300), "about 5 min");
        assert_eq!(say(41 * 60), "about 40 min");
        assert_eq!(say(58 * 60), "about 1 h");
        assert_eq!(say(80 * 60), "about 1 h 15 min");
        assert_eq!(say(7 * 3600), "about 7 h");
    }
}
