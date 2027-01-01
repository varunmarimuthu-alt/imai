// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is known about the photo in words, and the shots for the session scorecard.

use std::collections::HashMap;

use super::Viewer;
use crate::session::{self, Decision};

impl Viewer {
    /// Takes in sharpness scores, regroups bursts when the photos change, and tells the scorer
    /// what matters most now: the current photo's burst, then the photos nearest to it.
    /// The facts for the session scorecard: every shown photo, its decision, settings, burst
    /// and sharpness.
    pub fn scorecard(&self) -> imai_cull::scorecard::Scorecard {
        imai_cull::scorecard::build(&self.shots(), self.lib.skipped.len())
    }

    /// Every shown photo's facts, for the scorecard and Field Notes.
    pub(crate) fn shots(&self) -> Vec<imai_cull::scorecard::Shot> {
        let mut sizes: HashMap<usize, usize> = HashMap::new();
        for b in self.analysis.places().iter().filter_map(|pl| pl.burst) {
            *sizes.entry(b).or_default() += 1;
        }
        self.lib
            .photos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let burst_id = self.analysis.place(i).and_then(|pl| pl.burst);
                let mut s = imai_cull::scorecard::Shot {
                    decision: self.cull.marks(p).decision,
                    burst_id,
                    burst_len: burst_id.and_then(|b| sizes.get(&b).copied()).unwrap_or(1),
                    pre_capture: p.meta.as_ref().is_some_and(|m| m.pre_capture),
                    sharpness: self.analysis.place(i).and_then(|pl| pl.score),
                    clipped: self.analysis.measured(p.id).flatten().map(|m| m.clip_hi),
                    captured_s: crate::analysis::captured_seconds(p),
                    ..Default::default()
                };
                if let Some(m) = p
                    .meta
                    .as_ref()
                    .and_then(|m| m.inspection.as_ref())
                    .map(|i| &i.metadata)
                {
                    s.lens.clone_from(&m.lens);
                    s.body = m.model.clone().or_else(|| m.make.clone());
                    s.focal_mm = m.focal_length_mm;
                    s.shutter_s = m.shutter_s;
                    s.aperture = m.aperture;
                    s.iso = m.iso;
                    s.ev = m.exposure_compensation_ev;
                    s.af_mode.clone_from(&m.af_area_mode);
                    s.hour = m.captured.as_ref().map(|t| t.hour);
                }
                s
            })
            .collect()
    }

    /// The Info panel's rows.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one row after another
    pub fn info_rows(&self) -> Vec<(&'static str, String)> {
        let Some(photo) = self.current() else {
            return Vec::new();
        };
        let mut rows = vec![("File", photo.rel.clone())];
        if self.cull.decision(photo) == Some(Decision::Pick)
            && let Some(e) = self.names.get(&session::photo_id(photo))
        {
            rows.push(("Name", e.info()));
        }
        let Some(i) = photo.meta.as_ref().and_then(|m| m.inspection.as_ref()) else {
            rows.push(("", "Reading…".to_owned()));
            return rows;
        };
        let m = &i.metadata;
        let camera = [m.make.as_deref(), m.model.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        if !camera.is_empty() {
            rows.push(("Camera", camera));
        }
        if let Some(l) = &m.lens {
            rows.push(("Lens", l.clone()));
        }
        let mut exp = Vec::new();
        if let Some(s) = m.shutter_s {
            exp.push(shutter_text(s));
        }
        if let Some(a) = m.aperture {
            exp.push(format!("f/{}", trim(a, 1)));
        }
        if let Some(iso) = m.iso {
            exp.push(format!("ISO {iso}"));
        }
        if let Some(ev) = m.exposure_compensation_ev
            && ev.abs() > 0.01
        {
            exp.push(format!("{ev:+.1} EV"));
        }
        if !exp.is_empty() {
            rows.push(("Exposure", exp.join(" · ")));
        }
        if let Some(f) = m.focal_length_mm {
            rows.push(("Focal length", format!("{} mm", trim(f, 0))));
        }
        if let Some(t) = &m.captured {
            rows.push(("Date", t.to_string()));
        }
        if let Some(g) = &m.gps {
            rows.push((
                "GPS",
                format!(
                    "{:.5}° {}, {:.5}° {}",
                    g.latitude.abs(),
                    if g.latitude >= 0.0 { "N" } else { "S" },
                    g.longitude.abs(),
                    if g.longitude >= 0.0 { "E" } else { "W" }
                ),
            ));
        }
        let focus = match (&m.af_area_mode, &m.focus) {
            (Some(mode), Some(_)) => format!("{mode} · point shown"),
            (Some(mode), None) => format!("{mode} · no point shown"),
            (None, Some(_)) => "Point shown".to_owned(),
            (None, None) => "Not recorded".to_owned(),
        };
        rows.push(("Focus", focus));
        let place = self.analysis.place(self.cur).cloned().unwrap_or_default();
        let measured = self.analysis.measured(photo.id);
        let sharp = match (place.score, measured) {
            _ if self.analysis.by_face => self.face_in_words(self.cur).to_owned(),
            (Some(s), Some(Some(mm))) => {
                let at = if mm.focus.is_some() {
                    "at the focus point"
                } else {
                    "sharpest part of the frame"
                };
                format!("{s} / 100 · {at}")
            }
            (_, Some(None)) => "Could not be measured".to_owned(),
            _ => "Measuring…".to_owned(),
        };
        if let Some((score, parts)) = self.quality(self.cur) {
            let names = ["sharpness", "light", "framing", "size"];
            let each = [
                parts.sharpness,
                Some(parts.light),
                parts.framing,
                parts.size,
            ];
            let words: Vec<String> = names
                .iter()
                .zip(each)
                .filter_map(|(n, v)| Some(format!("{n} {}", v?)))
                .collect();
            let on = if self.is_on_head(self.cur) {
                " (on the face)"
            } else {
                ""
            };
            rows.push(("Score", format!("{score} / 100{on} · {}", words.join(", "))));
        }
        if let Some(eye) = self.eye(self.cur).text() {
            rows.push(("Eye", eye.to_owned()));
        }
        let doing = crate::finder::doing_text(self.doing(self.cur));
        if !doing.is_empty() {
            rows.push(("Behaviour", doing));
        }
        rows.push(("Sharpness", sharp));
        let frames = self.analysis.moment_frames(self.cur);
        if frames.len() > 1 {
            let pos = frames.iter().position(|&j| j == self.cur).unwrap_or(0) + 1;
            let n = frames.len();
            let rank = match (place.rank, place.of_best) {
                _ if self.analysis.by_face && place.clear.is_none() => "comparing…".to_owned(),
                _ if self.analysis.by_face && place.clear == Some(0.0) => {
                    "no face to compare".to_owned()
                }
                _ if self.analysis.by_face => self.analysis.beside_the_best(self.cur).to_owned(),
                (Some(1), _) => "the sharpest".to_owned(),
                (Some(r), Some(b)) => format!("{} sharpest · {b} % of the best", ordinal(r)),
                (Some(r), None) => format!("{} sharpest", ordinal(r)),
                _ => "ranking…".to_owned(),
            };
            let mut text = format!("frame {pos} of {n} · {rank}");
            if place.marks.suggested {
                text.push_str(" · best in focus");
            } else if place.marks.soft {
                text.push_str(" · looks soft");
            }
            rows.push(("Moment", text));
        }
        let moments = self.analysis.burst_moments(self.cur);
        if !moments.is_empty() {
            let k = moments
                .iter()
                .position(|(m, _)| *m == place.moment)
                .unwrap_or(0)
                + 1;
            let frames: usize = moments.iter().map(|(_, f)| f.len()).sum();
            let after = place
                .split
                .map(|sp| format!(" · new moment after {}", sp.describe()))
                .unwrap_or_default();
            let best = match self.best_of_burst(self.cur) {
                // The suggested keeper has its own place beside this.
                _ if self.suggests => String::new(),
                Some(b) if b == self.cur && self.keeper.is_some() => {
                    " · ★ this one is most like those you keep".to_owned()
                }
                Some(b) if b == self.cur => " · this one is the best in focus".to_owned(),
                Some(b) => self
                    .lib
                    .photos
                    .get(b)
                    .map(|p| {
                        let what = if self.keeper.is_some() {
                            "★ most like those you keep"
                        } else {
                            "best in focus"
                        };
                        format!(" · {what}: {}", p.name)
                    })
                    .unwrap_or_default(),
                None => String::new(),
            };
            let text = format!(
                "moment {k} of {} · {frames} frames{after}{best}",
                moments.len()
            );
            rows.push(("Burst", text));
        }
        if let Some(Some(mm)) = measured
            && (mm.clip_hi >= 0.001 || mm.clip_lo >= 0.001)
        {
            rows.push((
                "Clipping",
                format!(
                    "{:.1} % blown · {:.1} % blocked (preview)",
                    mm.clip_hi * 100.0,
                    mm.clip_lo * 100.0
                ),
            ));
        }
        if let Some(c) = &m.raw_compression {
            rows.push(("Compression", c.clone()));
        }
        if let Some(pv) = &i.preview {
            let (w, h) = pv.upright_size(m.orientation);
            rows.push(("Preview", format!("{w} × {h}")));
        }
        if photo.sidecar.is_some() {
            let copied = if self.cull.copy_jpegs {
                "copied with the RAW"
            } else {
                "not copied, only the RAW is"
            };
            rows.push(("Its JPEG", copied.to_owned()));
        }
        rows
    }
}

/// 0.0005 → "1/2000 s"; 2.0 → "2 s".
pub fn shutter_text(s: f64) -> String {
    if s >= 0.3 {
        format!("{} s", trim(s, 1))
    } else {
        format!("1/{} s", (1.0 / s).round())
    }
}

/// A number without trailing zeros, to `places` decimals.
fn trim(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

/// 2 → "2nd", 3 → "3rd", 11 → "11th".
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_text() {
        assert_eq!(shutter_text(0.0005), "1/2000 s");
        assert_eq!(shutter_text(1.0 / 60.0), "1/60 s");
        assert_eq!(shutter_text(2.0), "2 s");
        assert_eq!(trim(6.3, 1), "6.3");
        assert_eq!(trim(8.0, 1), "8");
        assert_eq!(trim(600.0, 0), "600");
    }
}
