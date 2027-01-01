// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What Imai thought of each photo next to what the user decided, for the culling log
//! (docs/LOGGING.md): the log that says where Imai's judgement can be improved. File names only;
//! no folders, dates, GPS positions or serial numbers.

use std::time::Duration;

use serde_json::{Value, json};

use super::Viewer;
use super::notes::id;
use crate::session::Decision;

/// How long photos took to be on screen after the user went to them.
#[derive(Debug, Default)]
pub(super) struct Waits {
    /// Whether the current photo's was taken.
    pub(super) taken: bool,
    all: Vec<Duration>,
}

/// How a photo came to its decision.
#[derive(Debug, Clone, Copy)]
pub(crate) struct How {
    /// Its number in the order of deciding, from 1.
    nth: usize,
    /// "key", "mouse" or "group" (K: this one kept, the rest rejected).
    by: &'static str,
    /// Milliseconds on screen before; none for the other frames of a group.
    looked_ms: Option<u64>,
    /// Whether it had the star then; none when the group had none yet.
    star: Option<bool>,
}

/// Waits kept: a few sessions' worth.
const MOST: usize = 20_000;

impl Waits {
    pub(super) fn add(&mut self, d: Duration) {
        self.taken = true;
        if self.all.len() < MOST {
            self.all.push(d);
        }
    }

    /// In milliseconds: half, nine of ten and all of them were at most this.
    fn summary(&self) -> Value {
        let mut v = self.all.clone();
        v.sort_unstable();
        let at = |part: usize| {
            v.len()
                .checked_sub(1)
                .and_then(|last| v.get(last * part / 100))
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        };
        json!({"photos": v.len(), "half": at(50), "nine_of_ten": at(90), "slowest": at(100)})
    }
}

/// Rounded, so a line stays short.
fn short(v: impl Into<f64>) -> f64 {
    (v.into() * 1000.0).round() / 1000.0
}

impl Viewer {
    /// Notes how photo `i` is being decided.
    pub(super) fn remember(&mut self, i: usize, how: &'static str) {
        let Some(id) = self.lib.photos.get(i).map(|p| p.id) else {
            return;
        };
        let looked = (i == self.cur).then(|| self.looked_at_for().as_millis());
        let h = How {
            nth: self.trail.values().map(|h| h.nth).max().unwrap_or(0) + 1,
            by: how,
            looked_ms: looked.map(|ms| u64::try_from(ms).unwrap_or(u64::MAX)),
            star: self.star(i).map(|s| s == i),
        };
        self.trail.insert(id, h);
    }

    /// Notes how long a frame of the window took.
    pub(crate) fn drew(&mut self, took: Duration) {
        self.frames.0 += 1;
        self.frames.1 += u64::from(took > Duration::from_millis(33));
        self.frames.2 = self.frames.2.max(took);
    }

    /// The lines for this folder: one for the session, one for each decided photo.
    pub fn cull_log(&self) -> Vec<Value> {
        let (kept, decided) = self.decided();
        if decided == 0 {
            return Vec::new();
        }
        let mut out = vec![json!({
            "op": "session",
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "processors": std::thread::available_parallelism().map_or(0, usize::from),
            "photos": self.len(),
            "decided": decided,
            "kept": kept,
            "scored": self.scored().0,
            "skipped": self.lib.skipped.len(),
            "weights": self.weights,
            "ms_until_shown": self.waits.summary(),
            "by_group": self.by_group,
            "star_by": if self.keeper.is_some() { "you" } else { "sharpness" },
            "burst_view": self.burst_view,
            "suggests": self.suggests,
            "mouse": self.mouse_culls,
            "undone": self.undone,
            "bursts": self.analysis.bursts(),
            "burst_gap_s": self.burst_gap,
            "window": {"frames": self.frames.0, "over_33_ms": self.frames.1,
                "slowest_ms": u64::try_from(self.frames.2.as_millis()).unwrap_or(u64::MAX)},
        })];
        let shots = self.shots();
        for (i, (p, s)) in self.lib.photos.iter().zip(&shots).enumerate() {
            let Some(d) = s.decision else { continue };
            let id = id(p);
            let place = self.analysis.place(i);
            let a = self.notes.get(&id);
            let name = self.names.get(&id);
            let focus = p
                .meta
                .as_ref()
                .and_then(|m| m.inspection.as_ref())
                .and_then(|m| m.metadata.focus.as_ref());
            let how = self.trail.get(&p.id);
            out.push(json!({
                "op": "photo",
                "nth": how.map(|h| h.nth),
                "by": how.map(|h| h.by),
                "looked_ms": how.and_then(|h| h.looked_ms),
                "star": how.and_then(|h| h.star),
                "burst": place.and_then(|p| p.burst),
                "file": p.name,
                "you": if d == Decision::Pick { "pick" } else { "reject" },
                "autopick": self.is_auto(i),
                "score": self.quality(i).map(|q| q.0),
                "sharpness": self.quality(i).and_then(|q| q.1.sharpness),
                "verdict": a.map(|a| a.verdict),
                "eye": a.map(|a| a.eye),
                "behaviour": a.and_then(|a| a.doing).map(crate::finder::doing_text),
                "on_face": a.map(|a| a.on_head),
                "face": a.and_then(|a| a.head).map(|h| h.map(short)),
                "face_sure": a.map(|a| short(a.head_sure)),
                "animal": a.and_then(|a| a.animal).map(|b| b.map(short)),
                "focus": a.and_then(|a| a.focus).map(short),
                "face_clear": a.and_then(|a| a.closer).map(short),
                // Where the user put the Close-up, to teach Imai where faces are.
                "face_shown": self.notes.told_face(&super::notes::id(p)).is_some(),
                "centred_at": self.hands.get(&p.id).map(|h| [h.at.x, h.at.y].map(short)),
                "raw_read": a.and_then(|a| a.room).map(|r| r.1),
                "suggested": self.keep.was_suggested(p.id),
                "could_be_suggested": a.and_then(super::keep::is_sound).map(short),
                "moment": place.map(|p| p.moment),
                "rank": place.and_then(|p| p.rank),
                "best_in_focus": self.analysis.suggested_in(i) == Some(i),
                "camera": s.body,
                "lens": s.lens,
                "mm": s.focal_mm,
                "shutter_s": s.shutter_s.map(|v| (v * 1e6).round() / 1e6),
                "aperture": s.aperture,
                "iso": s.iso,
                "af_mode": s.af_mode,
                "focus_point": focus.is_some(),
                "pre_capture": s.pre_capture,
                "name": name.and_then(|n| n.guesses.first()).map(|g| {
                    json!({"guess": g.name.common, "percent": g.percent})
                }),
                "name_confirmed": name.and_then(|n| n.confirmed.as_ref()).map(|n| &n.common),
            }));
        }
        out
    }
}
