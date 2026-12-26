// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Progress over the months: where focus is missed, by lens, shutter speed, how large the animal
//! is in the frame and autofocus mode, and whether that is getting better. Plain counting over
//! the sessions' summaries; nothing is measured again.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::report::Summary;

/// Photos whose sharpness could be told, and what became of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    /// All of them.
    pub told: usize,
    /// Sharp.
    pub sharp: usize,
    /// Out of focus.
    pub focus: usize,
    /// Smeared.
    pub movement: usize,
}

impl Tally {
    fn add(&mut self, t: Self) {
        self.told += t.told;
        self.sharp += t.sharp;
        self.focus += t.focus;
        self.movement += t.movement;
    }

    /// The share out of focus, 0 to 1.
    pub fn missed(&self) -> f32 {
        share(self.focus, self.told)
    }

    /// The share that is sharp, 0 to 1.
    pub fn in_focus(&self) -> f32 {
        share(self.sharp, self.told)
    }
}

#[allow(clippy::cast_precision_loss)] // photo counts
fn share(n: usize, of: usize) -> f32 {
    if of == 0 { 0.0 } else { n as f32 / of as f32 }
}

/// One session's photos with one setting, as its summary keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cut {
    /// "Lens".
    pub by: String,
    /// "1/2000 s".
    pub label: String,
    /// Its place among the others.
    pub order: i64,
    /// How they came out.
    pub tally: Tally,
}

/// How much of the frame the animal's box fills, in words: the nearest thing to its distance,
/// which cameras do not record reliably.
pub fn size_band(part: f32) -> (String, i64) {
    let (label, order) = match part {
        p if p < 0.01 => ("Tiny: under 1 % of the frame", 0),
        p if p < 0.03 => ("Small: 1 to 3 %", 1),
        p if p < 0.10 => ("Medium: 3 to 10 %", 2),
        p if p < 0.30 => ("Large: 10 to 30 %", 3),
        _ => ("Filling: over 30 %", 4),
    };
    (label.to_owned(), order)
}

/// A month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Month {
    /// "Dec 2026".
    pub label: String,
    /// Sessions in it.
    pub sessions: usize,
    /// Its photos.
    pub tally: Tally,
    /// The mean of its sessions' scores.
    pub score: Option<u8>,
}

/// One setting: lately, and before that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// "1/2000 s".
    pub label: String,
    /// All the time.
    pub all: Tally,
    /// The last [`LATELY`] months with photos.
    pub lately: Tally,
    /// Every month before.
    pub before: Tally,
}

impl Row {
    /// How the share out of focus has changed, if there are enough photos on both sides.
    /// Negative is better.
    pub fn change(&self) -> Option<f32> {
        (self.lately.told >= ENOUGH && self.before.told >= ENOUGH)
            .then(|| self.lately.missed() - self.before.missed())
    }
}

/// Settings of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// "Lens".
    pub by: String,
    /// In a natural order.
    pub rows: Vec<Row>,
}

/// The page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// Sessions in all.
    pub sessions: usize,
    /// Every month with photos, oldest first.
    pub months: Vec<Month>,
    /// By setting.
    pub tables: Vec<Table>,
    /// What stands out, in words.
    pub words: Vec<String>,
}

/// Photos on each side before anything is said about them.
pub const ENOUGH: usize = 30;
/// The months called "lately".
pub const LATELY: usize = 2;
/// A difference in the share out of focus that is worth a sentence.
const CLEAR: f32 = 0.08;

/// The order of the tables.
pub const KINDS: [&str; 4] = [LENS, SHUTTER, SIZE, AF_MODE];
/// Names of the tables.
pub const LENS: &str = "Lens";
/// By shutter speed.
pub const SHUTTER: &str = "Shutter speed";
/// By size in the frame.
pub const SIZE: &str = "Size of the animal in the frame";
/// By autofocus mode.
pub const AF_MODE: &str = "Autofocus mode";

fn month_of(day: &str) -> Option<(String, String)> {
    const NAMES: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let key = day.get(..7)?;
    let (year, month) = key.split_once('-')?;
    let name = NAMES.get(month.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some((key.to_owned(), format!("{name} {year}")))
}

impl Progress {
    /// From every session's summary.
    pub fn of(sessions: &[&Summary]) -> Self {
        let mut months: BTreeMap<String, (Month, Vec<u8>)> = BTreeMap::new();
        for s in sessions {
            let Some((key, label)) = month_of(&s.day) else {
                continue;
            };
            let (m, scores) = months.entry(key).or_insert_with(|| {
                let m = Month {
                    label,
                    sessions: 0,
                    tally: Tally::default(),
                    score: None,
                };
                (m, Vec::new())
            });
            m.sessions += 1;
            m.tally.add(s.tally());
            scores.extend(s.score);
        }
        let lately: Vec<String> = months.keys().rev().take(LATELY).cloned().collect();
        let mut rows: BTreeMap<(usize, i64, String), Row> = BTreeMap::new();
        for s in sessions {
            let Some((key, _)) = month_of(&s.day) else {
                continue;
            };
            for c in &s.cuts {
                let Some(kind) = KINDS.iter().position(|k| *k == c.by) else {
                    continue;
                };
                let at = (kind, c.order, c.label.clone());
                let row = rows.entry(at).or_insert_with(|| Row {
                    label: c.label.clone(),
                    all: Tally::default(),
                    lately: Tally::default(),
                    before: Tally::default(),
                });
                row.all.add(c.tally);
                if lately.contains(&key) {
                    row.lately.add(c.tally);
                } else {
                    row.before.add(c.tally);
                }
            }
        }
        let mut tables: Vec<Table> = Vec::new();
        for ((kind, _, _), row) in rows {
            match tables.last_mut().filter(|t| t.by == KINDS[kind]) {
                Some(t) => t.rows.push(row),
                None => tables.push(Table {
                    by: KINDS[kind].to_owned(),
                    rows: vec![row],
                }),
            }
        }
        let months: Vec<Month> = months
            .into_values()
            .map(|(m, scores)| Month {
                score: mean(&scores),
                ..m
            })
            .collect();
        let mut out = Self {
            sessions: months.iter().map(|m| m.sessions).sum(),
            months,
            tables,
            words: Vec::new(),
        };
        out.words = out.stands_out();
        out
    }

    /// What stands out: how it is going, and where focus is missed most.
    fn stands_out(&self) -> Vec<String> {
        let mut out = Vec::new();
        let sum = |m: &[Month]| {
            let mut t = Tally::default();
            for m in m {
                t.add(m.tally);
            }
            t
        };
        let (before, lately) = self
            .months
            .split_at(self.months.len().saturating_sub(LATELY));
        let (a, b) = (sum(before), sum(lately));
        if a.told >= ENOUGH && b.told >= ENOUGH {
            let change = b.missed() - a.missed();
            let way = if change <= -CLEAR {
                "Focus is getting better:"
            } else if change >= CLEAR {
                "You miss focus more often than before:"
            } else {
                "Focus is steady:"
            };
            out.push(format!(
                "{way} {} of your photos were out of focus in the last {LATELY} months, {} before \
                 that.",
                percent(b.missed()),
                percent(a.missed())
            ));
        }
        for t in &self.tables {
            let known: Vec<&Row> = t.rows.iter().filter(|r| r.all.told >= ENOUGH).collect();
            let by = |a: &&&Row, b: &&&Row| a.all.missed().total_cmp(&b.all.missed());
            let (Some(best), Some(worst)) = (known.iter().min_by(by), known.iter().max_by(by))
            else {
                continue;
            };
            if worst.all.missed() - best.all.missed() >= CLEAR * 1.5 {
                out.push(format!(
                    "{}: you miss focus most with \"{}\" ({} of {}), least with \"{}\" ({} of {}).",
                    t.by,
                    worst.label,
                    percent(worst.all.missed()),
                    worst.all.told,
                    best.label,
                    percent(best.all.missed()),
                    best.all.told
                ));
            }
        }
        out
    }
}

fn percent(v: f32) -> String {
    format!("{:.0} %", v * 100.0)
}

fn mean(v: &[u8]) -> Option<u8> {
    let sum: usize = v.iter().map(|s| usize::from(*s)).sum();
    // Rounded to the nearest.
    let n = v.len();
    (n > 0)
        .then(|| (sum + n / 2) / n)
        .and_then(|m| u8::try_from(m).ok())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    fn session(day: &str, by: &str, label: &str, told: usize, focus: usize) -> Summary {
        let tally = Tally {
            told,
            sharp: told - focus,
            focus,
            movement: 0,
        };
        Summary {
            day: day.into(),
            told,
            sharp: told - focus,
            focus,
            score: Some(80),
            cuts: vec![Cut {
                by: by.into(),
                label: label.into(),
                order: 0,
                tally,
            }],
            ..Summary::default()
        }
    }

    #[test]
    fn months_are_in_order_and_a_change_needs_photos_on_both_sides() {
        let s = [
            session("2026-12-20", LENS, "600", 100, 10),
            session("2026-08-02", LENS, "600", 100, 40),
            session("2026-08-09", LENS, "600", 50, 20),
            session("2027-01-02", LENS, "600", 100, 10),
            session("", LENS, "600", 100, 100),
        ];
        let p = Progress::of(&s.iter().collect::<Vec<_>>());
        let labels: Vec<&str> = p.months.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, ["Aug 2026", "Dec 2026", "Jan 2027"]);
        assert_eq!(p.sessions, 4, "one without a day cannot be placed");
        assert_eq!(p.months[0].sessions, 2);
        assert_eq!(p.months[0].tally.told, 150);
        let row = &p.tables[0].rows[0];
        assert!((row.change().unwrap() + 0.3).abs() < 0.001, "{row:?}");
        assert!(
            p.words[0].starts_with("Focus is getting better: 10 %"),
            "{:?}",
            p.words
        );
        let one = Progress::of(&[&s[0]]);
        assert_eq!(one.tables[0].rows[0].change(), None);
        assert_eq!(one.words.len(), 0);
    }

    #[test]
    fn it_names_where_focus_is_missed_most_and_not_on_a_few_photos() {
        let s = [
            session("2026-12-01", SHUTTER, "1/500 s", 60, 30),
            session("2026-12-02", SHUTTER, "1/2000 s", 60, 6),
            session("2026-12-03", SHUTTER, "1/8000 s", 5, 5),
        ];
        let p = Progress::of(&s.iter().collect::<Vec<_>>());
        assert_eq!(p.words.len(), 1);
        assert!(p.words[0].contains("most with \"1/500 s\" (50 % of 60)"));
        assert!(!p.words[0].contains("8000"));
    }

    #[test]
    fn sizes_have_an_order() {
        let of = |v| size_band(v).1;
        assert_eq!(
            [0.001, 0.02, 0.05, 0.2, 0.9].map(of).to_vec(),
            [0, 1, 2, 3, 4]
        );
    }
}
