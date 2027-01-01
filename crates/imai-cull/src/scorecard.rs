// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The session scorecard: what was kept and what was rejected, side by side by lens, body,
//! focal length, shutter speed, aperture, ISO, exposure compensation, AF-area mode, burst,
//! pre-capture, time of day and sharpness, with plain findings. Pure arithmetic on facts the
//! caller gathers; nothing here reads or writes files.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::book::Decision;

/// The fewest decided photos (picked or rejected) a group needs before a finding names it.
pub const MIN_GROUP: usize = 20;
/// The fewest decided photos in the session before any finding is made.
pub const MIN_SESSION: usize = 40;
/// How far, in percentage points, a group's keeper rate must be from the session's to be named.
pub const MIN_GAP_POINTS: f64 = 15.0;
/// The most findings shown.
pub const MAX_FINDINGS: usize = 8;

/// What is known about one photo. Every field but `decision` may be missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    /// Picked, rejected, or not decided.
    pub decision: Option<Decision>,
    /// The lens, as the camera names it.
    pub lens: Option<String>,
    /// The body: make and model.
    pub body: Option<String>,
    /// Focal length in mm.
    pub focal_mm: Option<f64>,
    /// Shutter time in seconds.
    pub shutter_s: Option<f64>,
    /// f-number.
    pub aperture: Option<f64>,
    /// ISO.
    pub iso: Option<u32>,
    /// Exposure compensation in EV.
    pub ev: Option<f64>,
    /// AF-area mode, as the camera names it.
    pub af_mode: Option<String>,
    /// Frames in its burst; 1 for a single shot.
    pub burst_len: usize,
    /// Which burst (any number unique to it), for counting bursts.
    pub burst_id: Option<usize>,
    /// A pre-capture (pre-release) frame.
    pub pre_capture: bool,
    /// Capture time in seconds (any epoch), for the time span.
    pub captured_s: Option<f64>,
    /// Local hour of capture, 0–23.
    pub hour: Option<u8>,
    /// Sharpness at the focus point, 0–100.
    pub sharpness: Option<u8>,
    /// Share of the frame with blown highlights, 0–1.
    pub clipped: Option<f64>,
}

/// Counts for one group of photos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    /// Picked.
    pub kept: usize,
    /// Rejected.
    pub rejected: usize,
    /// Not decided.
    pub unmarked: usize,
}

impl Counts {
    fn add(&mut self, d: Option<Decision>) {
        match d {
            Some(Decision::Pick) => self.kept += 1,
            Some(Decision::Reject) => self.rejected += 1,
            None => self.unmarked += 1,
        }
    }

    /// Picked or rejected.
    pub fn decided(&self) -> usize {
        self.kept + self.rejected
    }

    /// Kept as a share of those decided, 0–100; `None` if none is decided.
    #[allow(clippy::cast_precision_loss)] // photo counts are far below 2^52
    pub fn keeper_rate(&self) -> Option<f64> {
        let d = self.decided();
        (d > 0).then(|| self.kept as f64 * 100.0 / d as f64)
    }
}

/// One row of a breakdown: a group (a lens, "1/1000 s", "ISO 800") and its counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// The group's name.
    pub group: String,
    /// Its counts.
    #[serde(flatten)]
    pub counts: Counts,
}

/// One breakdown: kept against rejected by one property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakdown {
    /// The property ("Lens", "Shutter speed").
    pub by: String,
    /// Its groups, in a natural order (fast to slow, low to high, most photos first for
    /// names); photos without the property are left out.
    pub rows: Vec<Row>,
}

/// The session's totals.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    /// Photos shown for culling.
    pub photos: usize,
    /// Bursts of two frames or more.
    pub bursts: usize,
    /// Kept, rejected and unmarked.
    #[serde(flatten)]
    pub counts: Counts,
    /// Kept as a share of those decided, 0–100.
    pub keeper_rate: Option<f64>,
    /// Files skipped when the folder was read (videos, broken or unsupported files).
    pub skipped: usize,
    /// Seconds from the first capture to the last.
    pub span_s: Option<f64>,
}

/// The scorecard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scorecard {
    /// Totals.
    pub totals: Totals,
    /// Kept against rejected, property by property.
    pub breakdowns: Vec<Breakdown>,
    /// Plain findings with their counts, largest gap first; empty below [`MIN_SESSION`].
    pub findings: Vec<String>,
}

/// A group's name and its sort key.
pub type Group = (String, i64);
/// How a breakdown finds a photo's group.
type GroupOf = fn(&Shot) -> Option<Group>;

/// Builds the scorecard.
pub fn build(shots: &[Shot], skipped: usize) -> Scorecard {
    let mut counts = Counts::default();
    for s in shots {
        counts.add(s.decision);
    }
    let mut bursts: Vec<usize> = shots
        .iter()
        .filter(|s| s.burst_len >= 2)
        .filter_map(|s| s.burst_id)
        .collect();
    bursts.sort_unstable();
    bursts.dedup();
    let times = shots.iter().filter_map(|s| s.captured_s);
    let span_s = times
        .clone()
        .reduce(f64::min)
        .zip(times.reduce(f64::max))
        .map(|(a, b)| b - a);
    let totals = Totals {
        photos: shots.len(),
        bursts: bursts.len(),
        keeper_rate: counts.keeper_rate(),
        counts,
        skipped,
        span_s,
    };

    let props: [(&str, GroupOf, bool); 13] = [
        ("Lens", |s| named(s.lens.as_deref()), true),
        ("Body", |s| named(s.body.as_deref()), true),
        ("Focal length", |s| s.focal_mm.map(focal_band), false),
        (
            "Shutter speed",
            |s| s.shutter_s.and_then(shutter_stop),
            false,
        ),
        ("Aperture", |s| s.aperture.and_then(aperture_group), false),
        ("ISO", |s| s.iso.map(iso_stop), false),
        ("Exposure compensation", |s| s.ev.map(ev_third), false),
        ("AF-area mode", |s| named(s.af_mode.as_deref()), true),
        ("Burst", |s| Some(burst_group(s.burst_len)), false),
        (
            "Pre-capture",
            |s| Some(pre_capture_group(s.pre_capture)),
            false,
        ),
        ("Time of day", |s| s.hour.map(time_of_day), false),
        ("Sharpness", |s| s.sharpness.map(sharpness_band), false),
        ("Blown highlights", |s| s.clipped.map(clipped_band), false),
    ];
    let mut breakdowns = Vec::new();
    for (by, key, by_count) in props {
        let mut rows: Vec<(Group, Counts)> = Vec::new();
        for s in shots {
            let Some(g) = key(s) else { continue };
            if let Some((_, c)) = rows.iter_mut().find(|(k, _)| k.0 == g.0) {
                c.add(s.decision);
            } else {
                let mut c = Counts::default();
                c.add(s.decision);
                rows.push((g, c));
            }
        }
        if by_count {
            rows.sort_by(|a, b| {
                let n = |c: &Counts| c.decided() + c.unmarked;
                n(&b.1).cmp(&n(&a.1)).then_with(|| a.0.0.cmp(&b.0.0))
            });
        } else {
            rows.sort_by_key(|(g, _)| g.1);
        }
        breakdowns.push(Breakdown {
            by: by.to_owned(),
            rows: rows
                .into_iter()
                .map(|((group, _), counts)| Row { group, counts })
                .collect(),
        });
    }
    let findings = findings(&totals, &breakdowns);
    Scorecard {
        totals,
        breakdowns,
        findings,
    }
}

/// Groups whose keeper rate is far from the session's, with their counts. Facts only: "kept
/// 3 of 25", never advice.
fn findings(totals: &Totals, breakdowns: &[Breakdown]) -> Vec<String> {
    let Some(overall) = totals.keeper_rate else {
        return Vec::new();
    };
    if totals.counts.decided() < MIN_SESSION {
        return Vec::new();
    }
    let mut found: Vec<(f64, String)> = Vec::new();
    for b in breakdowns {
        // A property with one group says nothing about the others.
        if b.rows.iter().filter(|r| r.counts.decided() > 0).count() < 2 {
            continue;
        }
        for r in &b.rows {
            let c = &r.counts;
            let Some(rate) = c.keeper_rate() else {
                continue;
            };
            if c.decided() < MIN_GROUP || (rate - overall).abs() < MIN_GAP_POINTS {
                continue;
            }
            let more = if rate > overall { "more" } else { "fewer" };
            found.push((
                (rate - overall).abs(),
                format!(
                    "{}, {}: {} of {} kept ({:.0} %), {more} than the session's {:.0} %.",
                    b.by,
                    r.group,
                    c.kept,
                    c.decided(),
                    rate,
                    overall
                ),
            ));
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found
        .into_iter()
        .take(MAX_FINDINGS)
        .map(|(_, s)| s)
        .collect()
}

/// A name from the file (lens, body, AF-area mode). One starting with `=`, `+`, `-` or `@` gets
/// a leading `'`, so a spreadsheet opening the CSV never runs it as a formula.
fn named(s: Option<&str>) -> Option<Group> {
    let s = s?.trim();
    if s.is_empty() {
        return None;
    }
    let s = if s.starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    Some((s, 0))
}

/// A focal length's band and its order.
#[allow(clippy::cast_possible_truncation)] // focal lengths are far below i64::MAX
pub fn focal_band(mm: f64) -> Group {
    const BANDS: [(f64, &str); 6] = [
        (100.0, "under 100 mm"),
        (200.0, "100–199 mm"),
        (400.0, "200–399 mm"),
        (600.0, "400–599 mm"),
        (800.0, "600–799 mm"),
        (f64::INFINITY, "800 mm and longer"),
    ];
    let i = BANDS.iter().position(|(top, _)| mm < *top).unwrap_or(5);
    (BANDS[i].1.to_owned(), i64::try_from(i).unwrap_or(0))
}

/// To the nearest whole stop, fastest first: "1/2000 s", … "1/60 s or slower".
#[allow(clippy::cast_possible_truncation)] // log2 of a shutter time is small
pub fn shutter_stop(t: f64) -> Option<Group> {
    if !(t.is_finite() && t > 0.0) {
        return None;
    }
    // Stops faster than 1 s: 1/1000 s is about 10.
    let stops = (1.0 / t).log2().round() as i64;
    let g = match stops {
        s if s >= 12 => ("1/4000 s or faster".to_owned(), -12),
        s if s <= 6 => ("1/60 s or slower".to_owned(), -6),
        s => {
            // The marked speeds: 1/2000, 1/1000, 1/500, 1/250, 1/125.
            let denom = [125, 250, 500, 1000, 2000][usize::try_from(s - 7).unwrap_or(0)];
            (format!("1/{denom} s"), -s)
        }
    };
    Some(g)
}

/// f-numbers as the camera shows them, to one decimal.
#[allow(clippy::cast_possible_truncation)] // f-numbers are small
fn aperture_group(f: f64) -> Option<Group> {
    (f.is_finite() && f > 0.0).then(|| {
        let tenths = (f * 10.0).round() as i64;
        let text = if tenths % 10 == 0 {
            format!("f/{}", tenths / 10)
        } else {
            format!("f/{}.{}", tenths / 10, tenths % 10)
        };
        (text, tenths)
    })
}

/// To the nearest whole stop: ISO 100, 200, 400, … 12 800 and higher.
#[allow(clippy::cast_possible_truncation)] // log2 of an ISO is small
pub fn iso_stop(iso: u32) -> Group {
    let stops = (f64::from(iso.max(1)) / 100.0).log2().round() as i64;
    let stops = stops.clamp(0, 7);
    let v = 100u32 << stops;
    let text = if stops == 7 {
        format!("ISO {} and higher", group_thousands(v))
    } else {
        format!("ISO {}", group_thousands(v))
    };
    (text, stops)
}

fn group_thousands(v: u32) -> String {
    if v >= 10_000 {
        format!("{} {:03}", v / 1000, v % 1000)
    } else {
        v.to_string()
    }
}

/// To the nearest third of a stop: "-0.7 EV", "0 EV", "+1.3 EV".
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // a few stops
fn ev_third(ev: f64) -> Group {
    let thirds = (ev * 3.0).round() as i64;
    let v = thirds as f64 / 3.0;
    let text = if thirds == 0 {
        "0 EV".to_owned()
    } else {
        format!("{v:+.1} EV")
    };
    (text, thirds)
}

fn burst_group(n: usize) -> Group {
    match n {
        0 | 1 => ("single shot".to_owned(), 0),
        2..=5 => ("burst of 2–5".to_owned(), 1),
        6..=20 => ("burst of 6–20".to_owned(), 2),
        _ => ("burst of 21 or more".to_owned(), 3),
    }
}

fn pre_capture_group(pre: bool) -> Group {
    if pre {
        ("pre-capture frames".to_owned(), 1)
    } else {
        ("other frames".to_owned(), 0)
    }
}

fn time_of_day(h: u8) -> Group {
    match h {
        0..=6 => ("before 7:00".to_owned(), 0),
        7..=9 => ("7:00–10:00".to_owned(), 1),
        10..=14 => ("10:00–15:00".to_owned(), 2),
        15..=17 => ("15:00–18:00".to_owned(), 3),
        _ => ("18:00 and later".to_owned(), 4),
    }
}

/// Blown highlights: none to speak of, a little, or more than the last pass flags.
fn clipped_band(c: f64) -> Group {
    if c < 0.005 {
        ("under 0.5 %".to_owned(), 0)
    } else if c <= 0.02 {
        ("0.5–2 %".to_owned(), 1)
    } else {
        ("over 2 %".to_owned(), 2)
    }
}

fn sharpness_band(v: u8) -> Group {
    let b = i64::from(v.min(99) / 20);
    let lo = b * 20;
    let hi = if b == 4 { 100 } else { lo + 19 };
    (format!("{lo}–{hi}"), b)
}

impl Scorecard {
    /// A CSV of every breakdown, one row per group: `breakdown,group,kept,rejected,unmarked,
    /// keeper_rate`, after the totals.
    pub fn to_csv(&self) -> String {
        let t = &self.totals;
        let mut out = String::from("breakdown,group,kept,rejected,unmarked,keeper_rate\n");
        let rate = |r: Option<f64>| r.map(|r| format!("{r:.1}")).unwrap_or_default();
        let _ = writeln!(
            out,
            "Totals,all photos,{},{},{},{}",
            t.counts.kept,
            t.counts.rejected,
            t.counts.unmarked,
            rate(t.keeper_rate)
        );
        for b in &self.breakdowns {
            for r in &b.rows {
                let _ = writeln!(
                    out,
                    "{},{},{},{},{},{}",
                    csv_field(&b.by),
                    csv_field(&r.group),
                    r.counts.kept,
                    r.counts.rejected,
                    r.counts.unmarked,
                    rate(r.counts.keeper_rate())
                );
            }
        }
        out
    }

    /// The whole scorecard as pretty JSON.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }
}

/// Quotes a field when it holds a comma, quote or line break. (Names from files are guarded
/// against formulas where they are made, in `named`.)
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)] // tests; rates chosen to be exact
mod tests {
    use super::*;

    fn shot(d: Option<Decision>) -> Shot {
        Shot {
            decision: d,
            burst_len: 1,
            ..Shot::default()
        }
    }

    #[test]
    fn groups_match_hand_worked_values() {
        assert_eq!(shutter_stop(1.0 / 2000.0).unwrap().0, "1/2000 s");
        assert_eq!(shutter_stop(1.0 / 1600.0).unwrap().0, "1/2000 s");
        assert_eq!(shutter_stop(1.0 / 1250.0).unwrap().0, "1/1000 s");
        assert_eq!(shutter_stop(1.0 / 320.0).unwrap().0, "1/250 s");
        assert_eq!(shutter_stop(1.0 / 8000.0).unwrap().0, "1/4000 s or faster");
        assert_eq!(shutter_stop(1.0 / 30.0).unwrap().0, "1/60 s or slower");
        assert_eq!(shutter_stop(0.0), None);
        assert_eq!(iso_stop(800).0, "ISO 800");
        assert_eq!(iso_stop(1000).0, "ISO 800");
        assert_eq!(iso_stop(1250).0, "ISO 1600");
        assert_eq!(iso_stop(64).0, "ISO 100");
        assert_eq!(iso_stop(25_600).0, "ISO 12 800 and higher");
        assert_eq!(ev_third(-0.7).0, "-0.7 EV");
        assert_eq!(ev_third(1.0).0, "+1.0 EV");
        assert_eq!(ev_third(0.1).0, "0 EV");
        assert_eq!(aperture_group(6.3).unwrap().0, "f/6.3");
        assert_eq!(aperture_group(8.0).unwrap().0, "f/8");
        assert_eq!(focal_band(600.0).0, "600–799 mm");
        assert_eq!(focal_band(840.0).0, "800 mm and longer");
        assert_eq!(sharpness_band(100).0, "80–100");
        assert_eq!(sharpness_band(39).0, "20–39");
        assert_eq!(time_of_day(6).0, "before 7:00");
        assert_eq!(burst_group(12).0, "burst of 6–20");
        assert_eq!(clipped_band(0.001).0, "under 0.5 %");
        assert_eq!(clipped_band(0.02).0, "0.5–2 %");
        assert_eq!(clipped_band(0.05).0, "over 2 %");
    }

    /// 60 decided photos: 30 at 1/2000 s (24 kept), 30 at 1/250 s (6 kept). Session: 30 of
    /// 60 kept, 50 %. 1/2000 s: 80 %, 30 points above; 1/250 s: 20 %, 30 below.
    #[test]
    fn totals_breakdowns_and_findings_match_a_hand_computed_session() {
        let mut shots = Vec::new();
        for i in 0..30u32 {
            let mut s = shot(Some(if i < 24 {
                Decision::Pick
            } else {
                Decision::Reject
            }));
            s.shutter_s = Some(1.0 / 2000.0);
            s.lens = Some("NIKKOR Z 600mm f/6.3 VR S".to_owned());
            s.captured_s = Some(f64::from(i));
            s.burst_len = 3;
            s.burst_id = Some(i as usize / 3);
            shots.push(s);
        }
        for i in 0..30u32 {
            let mut s = shot(Some(if i < 6 {
                Decision::Pick
            } else {
                Decision::Reject
            }));
            s.shutter_s = Some(1.0 / 250.0);
            s.lens = Some("NIKKOR Z 600mm f/6.3 VR S".to_owned());
            s.captured_s = Some(1000.0 + f64::from(i));
            shots.push(s);
        }
        shots.push(shot(None)); // one not decided, no metadata
        let c = build(&shots, 2);
        let t = &c.totals;
        assert_eq!(t.photos, 61);
        assert_eq!(t.bursts, 10);
        assert_eq!(
            t.counts,
            Counts {
                kept: 30,
                rejected: 30,
                unmarked: 1
            }
        );
        assert_eq!(t.keeper_rate, Some(50.0));
        assert_eq!(t.skipped, 2);
        assert_eq!(t.span_s, Some(1029.0));

        let shutter = c
            .breakdowns
            .iter()
            .find(|b| b.by == "Shutter speed")
            .unwrap();
        assert_eq!(shutter.rows.len(), 2);
        assert_eq!(shutter.rows[0].group, "1/2000 s"); // fastest first
        assert_eq!(shutter.rows[0].counts.kept, 24);
        assert_eq!(shutter.rows[1].counts.keeper_rate(), Some(20.0));
        let burst = c.breakdowns.iter().find(|b| b.by == "Burst").unwrap();
        assert_eq!(burst.rows[0].group, "single shot");
        assert_eq!(burst.rows[0].counts.decided(), 30);

        assert_eq!(
            c.findings,
            vec![
                "Burst, burst of 2–5: 24 of 30 kept (80 %), more than the session's 50 %."
                    .to_owned(),
                "Burst, single shot: 6 of 30 kept (20 %), fewer than the session's 50 %."
                    .to_owned(),
                "Shutter speed, 1/2000 s: 24 of 30 kept (80 %), more than the session's 50 %."
                    .to_owned(),
                "Shutter speed, 1/250 s: 6 of 30 kept (20 %), fewer than the session's 50 %."
                    .to_owned(),
            ]
        );
        // One lens only: no finding about it.
        assert!(c.findings.iter().all(|f| !f.starts_with("Lens")));
    }

    #[test]
    fn no_findings_below_the_minimum_sample() {
        let mut shots = Vec::new();
        for i in 0..30 {
            let mut s = shot(Some(if i < 15 {
                Decision::Pick
            } else {
                Decision::Reject
            }));
            s.iso = Some(if i < 15 { 400 } else { 6400 });
            shots.push(s);
        }
        // 30 decided: below MIN_SESSION, so nothing is said however lopsided.
        assert_eq!(build(&shots, 0).findings, Vec::<String>::new());
    }

    #[test]
    fn csv_has_every_group_and_quotes_what_it_must() {
        let mut a = shot(Some(Decision::Pick));
        a.lens = Some("Lens, with comma".to_owned());
        a.af_mode = Some("=SUM(A1)".to_owned());
        let mut b = shot(Some(Decision::Reject));
        b.ev = Some(-0.7);
        let csv = build(&[a, b], 0).to_csv();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "breakdown,group,kept,rejected,unmarked,keeper_rate"
        );
        assert_eq!(lines[1], "Totals,all photos,1,1,0,50.0");
        assert!(lines.contains(&"Lens,\"Lens, with comma\",1,0,0,100.0"));
        assert!(lines.contains(&"AF-area mode,'=SUM(A1),1,0,0,100.0"));
        assert!(lines.contains(&"Exposure compensation,-0.7 EV,0,1,0,0.0"));
        let json: serde_json::Value = serde_json::from_slice(&build(&[], 0).to_json()).unwrap();
        assert_eq!(json["totals"]["photos"], 0);
    }
}
