// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! From what was measured in each photo to charts and at most three lessons. Pure arithmetic:
//! nothing here reads files, so every rule is tested on sessions made up for it.
//!
//! A lesson is only given with enough photos behind it, says how many, and names one thing to
//! try. Imai cannot judge pose, behaviour or beauty: a sharp photo the user rejected is counted
//! as just that.

use std::collections::BTreeMap;

use super::progress::{self, Cut, Tally};
use imai_cull::book::Decision;
use imai_cull::scorecard::{Shot, focal_band, iso_stop, shutter_stop};
use imai_vision::clarity::{EYE_SHARP, HEAD_SHARP, Verdict};
use imai_vision::quality::{self, Light, Parts};
use serde::{Deserialize, Serialize};

/// Photos before any lesson is given.
pub const ENOUGH: usize = 30;
/// Photos on each side of a comparison.
pub const EACH_SIDE: usize = 12;
/// Lessons at most: more is not remembered in the field.
pub const LESSONS: usize = 3;

/// What was measured in one photo. Kept between runs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Assessed {
    /// Sharp, or what went wrong.
    pub verdict: Verdict,
    /// How clear the animal's edges are along their softest direction, for the score.
    pub clear: Option<f32>,
    /// How clear they are in all directions, to compare frames of a burst.
    pub focus: Option<f32>,
    /// How clear the face is at full size, measured on it alone
    /// ([`imai_vision::clarity::head`]). `None` without a face, or with one too small.
    pub closer: Option<f32>,
    /// Whether that was tried.
    pub closer_tried: bool,
    /// The eye at full size, unless the face is soft.
    #[serde(default)]
    pub eye: Eye,
    /// What the animal does ([`imai_id::search::Doing::bit`]s), if it was looked at for that.
    #[serde(default)]
    pub doing: Option<u8>,
    /// Highlights and shadows.
    pub light: Light,
    /// The head's middle and half its size, as fractions of the frame's width (x, size) and
    /// height (y).
    pub head: Option<[f32; 3]>,
    /// How sure the finder is of that head ([`imai_id::head::Head::score`]).
    pub head_sure: f32,
    /// The sharpness was measured on the head, not on the whole animal.
    pub on_head: bool,
    /// The animal's box as fractions of the frame: left, top, right, bottom.
    pub animal: Option<[f32; 4]>,
    /// Grain, in grey levels of the 1920-pixel image.
    pub grain: Option<f32>,
    /// Stops the photo could have been brighter before its highlights blow, and whether that
    /// was read from the RAW (else from the camera's JPEG).
    pub room: Option<(f32, bool)>,
    /// Whether that was tried.
    pub room_tried: bool,
}

/// What is known about the animal's eye.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Eye {
    /// Not looked at, or no face was found to look at.
    #[default]
    Unknown,
    /// The face was looked at and shows no eye: closed, turned away, or too soft to be one.
    NotSeen,
    /// Seen, but too small to say more.
    Small([f32; 3]),
    /// Measured: where it is (middle and half its size, as fractions of the frame's width (x,
    /// size) and height (y)), how clear it is, and the clearest parts of the face.
    Seen([f32; 3], f32, Option<f32>),
}

impl Eye {
    /// Where it is.
    pub fn at(&self) -> Option<[f32; 3]> {
        match self {
            Self::Small(at) | Self::Seen(at, ..) => Some(*at),
            Self::Unknown | Self::NotSeen => None,
        }
    }

    /// Whether it is sharp, if that could be told.
    pub fn is_sharp(&self) -> Option<bool> {
        match self {
            Self::Seen(_, clear, _) => Some(*clear >= EYE_SHARP),
            _ => None,
        }
    }

    /// The face is clearly sharper: the focus lay on the beak, the brow or the ear.
    pub fn is_missed(&self) -> bool {
        matches!(self, Self::Seen(_, clear, Some(face)) if *clear < EYE_SHARP && face - clear >= 0.10)
    }

    /// In words, for the user.
    pub fn text(&self) -> Option<&'static str> {
        Some(match self {
            Self::Unknown => return None,
            Self::NotSeen => "not seen: closed, turned away or very soft",
            Self::Small(_) => "too small in the photo to judge",
            Self::Seen(..) if self.is_sharp() == Some(true) => "sharp",
            Self::Seen(..) if self.is_missed() => "soft, while the face is sharper",
            Self::Seen(..) => "soft",
        })
    }
}

/// A head this sure needs no eye to be believed. On 36 photos of six birds, real heads scored 3.6
/// and more or showed an eye; bodies taken for heads scored 2.6 and less, but for one.
const SURE_HEAD: f32 = 3.3;
/// The most sharpness a photo with a soft eye can have.
const SOFT_EYE: u8 = 55;

impl Assessed {
    /// The parts of its quality score. The sharpness is that of the face; with an animal whose
    /// face was not measured, there is none.
    pub fn parts(&self) -> Parts {
        let mut p = Parts::of(self.clear, self.verdict, self.animal, self.light);
        if self.animal.is_some() {
            p.sharpness = self.closer.map(quality::face);
        }
        if self.eye_sharp() == Some(false) {
            p.sharpness = p.sharpness.map(|s| s.min(SOFT_EYE));
        }
        p
    }

    /// The head, if it surely is one: the finder is sure, or an eye was seen in it. From behind and
    /// in flight it may point at the body.
    pub fn face(&self) -> Option<[f32; 3]> {
        self.head
            .filter(|_| self.head_sure >= SURE_HEAD || self.eye.at().is_some())
    }

    /// Whether the eye is sharp, if that can be said. In a sharp face an eye that reads soft is
    /// more often in the shade, or the wrong one of two, than out of focus.
    pub fn eye_sharp(&self) -> Option<bool> {
        self.eye
            .is_sharp()
            .filter(|sharp| *sharp || self.closer.is_none_or(|c| c < HEAD_SHARP))
    }
}

/// How good the keepers are: the session's score.
///
/// Every moment counts once, by the mean of its keepers, so neither long bursts nor how many
/// photos were rejected change it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rating {
    /// 0 to 100.
    pub score: u8,
    /// Sharpness, light, framing and size, as in [`imai_vision::quality::WEIGHTS`].
    pub parts: [Option<u8>; 4],
    /// From how many keepers.
    pub keepers: usize,
    /// In how many moments.
    pub moments: usize,
}

/// One photo with its settings.
#[derive(Debug, Clone)]
pub struct Photo<'a> {
    /// Its index, to go to it.
    pub index: usize,
    /// Its moment.
    pub moment: usize,
    /// Autopick decided it.
    pub auto: bool,
    /// Settings and the user's decision.
    pub shot: &'a Shot,
    /// The camera's focus point, as fractions of the frame.
    pub focus: Option<(f32, f32)>,
    /// What was measured.
    pub seen: Assessed,
}

/// Where a photo ends up in the first chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// Kept.
    Kept,
    /// Rejected, and the animal is soft.
    Focus,
    /// Rejected, and the animal is smeared.
    Movement,
    /// Rejected, sharp, with blown highlights.
    Blown,
    /// Rejected though sharp: pose, light, a better one of the same.
    Other,
    /// Rejected, and there is too little detail to tell.
    Unclear,
}

impl Kind {
    /// Every kind, in the order drawn.
    pub const ALL: [Self; 6] = [
        Self::Kept,
        Self::Focus,
        Self::Movement,
        Self::Blown,
        Self::Other,
        Self::Unclear,
    ];

    /// In words.
    pub fn name(self) -> &'static str {
        match self {
            Self::Kept => "Kept",
            Self::Focus => "Out of focus",
            Self::Movement => "Movement",
            Self::Blown => "Blown highlights",
            Self::Other => "Sharp, but rejected",
            Self::Unclear => "Could not tell",
        }
    }
}

/// One bar: how many of the group are sharp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    /// "1/2000 s".
    pub label: String,
    /// Sharp photos.
    pub sharp: usize,
    /// Photos.
    pub total: usize,
}

/// A chart of sharp photos by one setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chart {
    /// "Shutter speed".
    pub by: &'static str,
    /// In a natural order.
    pub bars: Vec<Bar>,
}

/// One lesson.
#[derive(Debug, Clone, PartialEq)]
pub struct Lesson {
    /// What to work on, in a few words.
    pub title: String,
    /// The numbers behind it.
    pub evidence: String,
    /// One thing to try next time.
    pub try_next: String,
    /// The user's own photos that show it.
    pub examples: Vec<usize>,
    /// Photos it cost, to put the dearest first.
    cost: usize,
}

/// A session in a line, kept to show progress.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    /// The day of the first photo, `2026-12-20`; empty if unknown.
    pub day: String,
    /// Photos looked at whose sharpness could be told.
    pub told: usize,
    /// Of those, sharp, out of focus and smeared.
    pub sharp: usize,
    /// Out of focus.
    pub focus: usize,
    /// Smeared.
    pub movement: usize,
    /// The session's score.
    #[serde(default)]
    pub score: Option<u8>,
    /// Every photo kept and every photo decided, for the share of keepers.
    #[serde(default)]
    pub kept: usize,
    /// See `kept`.
    #[serde(default)]
    pub decided: usize,
    /// How the picks of each moment differ from its rejects ([`quality::choice`]).
    #[serde(default)]
    pub choices: Vec<[f32; 4]>,
    /// The photos told apart by their settings, for progress over the months.
    #[serde(default)]
    pub cuts: Vec<Cut>,
}

impl Summary {
    /// Its photos and what became of them.
    pub fn tally(&self) -> Tally {
        Tally {
            told: self.told,
            sharp: self.sharp,
            focus: self.focus,
            movement: self.movement,
        }
    }
}

/// The Field Notes' page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Photos looked at.
    pub looked: usize,
    /// The session's score, with enough keepers.
    pub rating: Option<Rating>,
    /// How many of each kind.
    pub kinds: Vec<(Kind, usize)>,
    /// Sharp photos by shutter speed, ISO, focal length and AF-area mode.
    pub charts: Vec<Chart>,
    /// Focus points as fractions of the animal's box (0 to 1 is on it), and whether the photo
    /// is sharp.
    pub focus_points: Vec<(f32, f32, bool)>,
    /// Median stops of room, from how many photos, and how many of those from the RAW.
    pub room: Option<(f32, usize, usize)>,
    /// The median and the highest ISO, and from how many photos. Shown, never judged.
    pub iso: Option<(u32, u32, usize)>,
    /// What went well, if something stands out.
    pub good: Option<String>,
    /// At most [`LESSONS`], the dearest first.
    pub lessons: Vec<Lesson>,
    /// For the progress chart.
    pub summary: Summary,
}

fn is_focus(v: Verdict) -> bool {
    matches!(v, Verdict::FocusMiss | Verdict::Soft)
}

fn is_movement(v: Verdict) -> bool {
    matches!(v, Verdict::SubjectMoved | Verdict::CameraShake)
}

/// Where a decided photo belongs in the first chart.
pub fn kind(p: &Photo<'_>) -> Kind {
    let v = p.seen.verdict;
    if p.shot.decision == Some(Decision::Pick) {
        Kind::Kept
    } else if is_focus(v) {
        Kind::Focus
    } else if is_movement(v) {
        Kind::Movement
    } else if v == Verdict::Unknown {
        Kind::Unclear
    } else if p.shot.clipped.is_some_and(|c| c > 0.02) {
        Kind::Blown
    } else {
        Kind::Other
    }
}

/// Builds the page from the decided photos.
pub fn build(photos: &[Photo<'_>], weights: [u32; 4]) -> Report {
    let told: Vec<&Photo<'_>> = photos
        .iter()
        .filter(|p| p.seen.verdict != Verdict::Unknown)
        .collect();
    let of = |f: fn(Verdict) -> bool| told.iter().filter(|p| f(p.seen.verdict)).count();
    let summary = Summary {
        day: String::new(),
        told: told.len(),
        sharp: of(|v| v == Verdict::Sharp),
        focus: of(is_focus),
        movement: of(is_movement),
        ..Summary::default()
    };
    let rating = rating(photos, weights);
    let summary = Summary {
        choices: choices(photos),
        cuts: cuts(&told),
        score: rating.map(|r| r.score),
        ..summary
    };
    let mut lessons: Vec<Lesson> = [
        faster_shutter(&told),
        focus_mode(&told),
        focus_point(photos),
        eye(photos),
        darker(photos),
        fill_the_frame(photos),
        cut_off(photos),
    ]
    .into_iter()
    .flatten()
    .collect();
    if told.len() < ENOUGH {
        lessons.clear();
    }
    lessons.sort_by(|a, b| b.cost.cmp(&a.cost).then_with(|| a.title.cmp(&b.title)));
    lessons.truncate(LESSONS);
    let charts = charts(&told);
    Report {
        looked: photos.len(),
        rating,
        iso: iso(photos),
        kinds: Kind::ALL
            .into_iter()
            .map(|k| (k, photos.iter().filter(|p| kind(p) == k).count()))
            .collect(),
        good: good(&charts, &summary),
        charts,
        focus_points: photos
            .iter()
            .filter(|p| p.seen.verdict != Verdict::Unknown)
            .filter_map(|p| {
                let (x, y) = on_animal(p)?;
                Some((x, y, p.seen.verdict == Verdict::Sharp))
            })
            .collect(),
        room: room(photos),
        lessons,
        summary,
    }
}

/// Moments of a session kept to learn from.
const MOST_CHOICES: usize = 200;
/// Keepers before the session gets a score.
pub const KEEPERS: usize = 5;

/// How the user's picks differ from the rejects, moment by moment, to learn the weights from.
fn choices(photos: &[Photo<'_>]) -> Vec<[f32; 4]> {
    let mut moments: BTreeMap<usize, [Vec<Parts>; 2]> = BTreeMap::new();
    for p in photos {
        let side = match p.shot.decision {
            Some(Decision::Pick) => 0,
            Some(Decision::Reject) => 1,
            None => continue,
        };
        // Autopick's choices would only teach the score itself.
        if !p.auto && p.seen.parts().score().is_some() {
            moments.entry(p.moment).or_default()[side].push(p.seen.parts());
        }
    }
    moments
        .into_values()
        .filter_map(|[picks, rejects]| quality::choice(&picks, &rejects))
        .take(MOST_CHOICES)
        .collect()
}

fn rating(photos: &[Photo<'_>], weights: [u32; 4]) -> Option<Rating> {
    let mut moments: BTreeMap<usize, Vec<(Parts, u8)>> = BTreeMap::new();
    for p in photos {
        if p.shot.decision == Some(Decision::Pick) {
            let parts = p.seen.parts();
            if let Some(score) = parts.score_by(weights) {
                moments.entry(p.moment).or_default().push((parts, score));
            }
        }
    }
    let keepers = moments.values().map(Vec::len).sum();
    if keepers < KEEPERS {
        return None;
    }
    // The mean of the moments' means.
    let mean = |of: &dyn Fn(&(Parts, u8)) -> Option<u8>| -> Option<u8> {
        #[allow(clippy::cast_precision_loss)] // photo counts
        let middle = |v: &[f32]| (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32);
        let each: Vec<f32> = moments
            .values()
            .filter_map(|m| {
                let v: Vec<f32> = m.iter().filter_map(of).map(f32::from).collect();
                middle(&v)
            })
            .collect();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 100
        middle(&each).map(|v| v.round() as u8)
    };
    Some(Rating {
        score: mean(&|p| Some(p.1))?,
        parts: [
            mean(&|p| p.0.sharpness),
            mean(&|p| Some(p.0.light)),
            mean(&|p| p.0.framing),
            mean(&|p| p.0.size),
        ],
        keepers,
        moments: moments.len(),
    })
}

fn iso(photos: &[Photo<'_>]) -> Option<(u32, u32, usize)> {
    let mut v: Vec<u32> = photos.iter().filter_map(|p| p.shot.iso).collect();
    v.sort_unstable();
    Some((*v.get(v.len() / 2)?, *v.last()?, v.len()))
}

/// The focus point within the animal's box.
fn on_animal(p: &Photo<'_>) -> Option<(f32, f32)> {
    let (at, [x0, y0, x1, y1]) = (p.focus?, p.seen.animal?);
    let (wide, high) = (x1 - x0, y1 - y0);
    (wide > 0.0 && high > 0.0).then(|| ((at.0 - x0) / wide, (at.1 - y0) / high))
}

/// How the photos came out by lens, shutter speed, size in the frame and autofocus mode.
fn cuts(told: &[&Photo<'_>]) -> Vec<Cut> {
    let mut out: Vec<Cut> = Vec::new();
    for p in told {
        let s = p.shot;
        let of = [
            s.lens.clone().map(|l| (l, 0)),
            s.shutter_s.and_then(shutter_stop),
            size(p).map(progress::size_band),
            s.af_mode.clone().map(|m| (m, 0)),
        ];
        for (by, group) in progress::KINDS.iter().zip(of) {
            let Some((label, order)) = group else {
                continue;
            };
            let i = out
                .iter()
                .position(|c| c.by == *by && c.label == label)
                .unwrap_or_else(|| {
                    out.push(Cut {
                        by: (*by).to_owned(),
                        label,
                        order,
                        tally: Tally::default(),
                    });
                    out.len() - 1
                });
            let t = &mut out[i].tally;
            t.told += 1;
            t.sharp += usize::from(p.seen.verdict == Verdict::Sharp);
            t.focus += usize::from(is_focus(p.seen.verdict));
            t.movement += usize::from(is_movement(p.seen.verdict));
        }
    }
    out
}

fn charts(told: &[&Photo<'_>]) -> Vec<Chart> {
    type By = fn(&Shot) -> Option<(String, i64)>;
    let props: [(&'static str, By); 4] = [
        ("Shutter speed", |s| s.shutter_s.and_then(shutter_stop)),
        ("ISO", |s| s.iso.map(iso_stop)),
        ("Focal length", |s| s.focal_mm.map(focal_band)),
        ("Autofocus mode", |s| s.af_mode.clone().map(|m| (m, 0))),
    ];
    props
        .into_iter()
        .map(|(by, group)| {
            let mut bars: Vec<(i64, Bar)> = Vec::new();
            for p in told {
                let Some((label, order)) = group(p.shot) else {
                    continue;
                };
                let i = bars
                    .iter()
                    .position(|b| b.1.label == label)
                    .unwrap_or_else(|| {
                        bars.push((
                            order,
                            Bar {
                                label,
                                sharp: 0,
                                total: 0,
                            },
                        ));
                        bars.len() - 1
                    });
                bars[i].1.total += 1;
                bars[i].1.sharp += usize::from(p.seen.verdict == Verdict::Sharp);
            }
            bars.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.total.cmp(&a.1.total)));
            Chart {
                by,
                bars: bars.into_iter().map(|b| b.1).collect(),
            }
        })
        // One bar compares nothing.
        .filter(|c| c.bars.len() > 1)
        .collect()
}

#[allow(clippy::cast_precision_loss)] // photo counts
fn share(n: usize, of: usize) -> f32 {
    if of == 0 { 0.0 } else { n as f32 / of as f32 }
}

/// "14 of 32 (44 %)".
fn counted(n: usize, of: usize) -> String {
    format!("{n} of {of} ({:.0} %)", share(n, of) * 100.0)
}

/// Up to three photos that show a lesson: those spread through the session, not one burst.
fn examples<'a, 'b: 'a>(photos: impl Iterator<Item = &'a Photo<'b>>) -> Vec<usize> {
    let mut out: Vec<(Option<usize>, usize)> = Vec::new();
    for p in photos {
        if p.shot.burst_id.is_some() && out.iter().any(|(b, _)| *b == p.shot.burst_id) {
            continue;
        }
        out.push((p.shot.burst_id, p.index));
    }
    let step = out.len().div_ceil(3).max(1);
    out.iter().step_by(step).map(|e| e.1).take(3).collect()
}

/// A shutter time as photographers write it.
fn speed(s: f64) -> String {
    if s < 0.4 {
        format!("1/{:.0} s", (1.0 / s).round())
    } else {
        format!("{s:.1} s")
    }
}

/// Movement at slower speeds that faster ones did not have. Compared within one band of focal
/// lengths, the one with the most photos.
fn faster_shutter(told: &[&Photo<'_>]) -> Option<Lesson> {
    let band = |p: &Photo<'_>| p.shot.focal_mm.map(|f| focal_band(f).0);
    let mut bands: Vec<(Option<String>, usize)> = Vec::new();
    for p in told {
        let b = band(p);
        match bands.iter_mut().find(|x| x.0 == b) {
            Some(x) => x.1 += 1,
            None => bands.push((b, 1)),
        }
    }
    let common = bands.into_iter().max_by_key(|b| b.1)?.0;
    let with: Vec<(&Photo<'_>, f64)> = told
        .iter()
        .filter(|p| band(p) == common)
        .filter_map(|p| Some((*p, p.shot.shutter_s.filter(|s| *s > 0.0)?)))
        .collect();
    let smeared =
        |v: &[&(&Photo<'_>, f64)]| v.iter().filter(|x| is_movement(x.0.seen.verdict)).count();
    // The usual speeds, slowest first: the first that parts smeared from not.
    let mut best: Option<(f32, f64, usize, usize, usize, usize)> = None;
    for denom in [
        250.0, 320.0, 500.0, 640.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3200.0,
    ] {
        let at = 1.0 / denom;
        // A hair of room: cameras write 1/1250 as 0.0008.
        let (fast, slow): (Vec<_>, Vec<_>) = with.iter().partition(|x| x.1 <= at * 1.02);
        if fast.len() < EACH_SIDE || slow.len() < EACH_SIDE {
            continue;
        }
        let (a, b) = (smeared(&slow), smeared(&fast));
        let (sa, sb) = (share(a, slow.len()), share(b, fast.len()));
        if sa >= 0.25 && sb <= sa / 2.0 && best.is_none_or(|x| sa - sb > x.0) {
            // The slowest speed that was used and did well: nothing is known of those between.
            let proven = fast.iter().map(|x| x.1).fold(0.0, f64::max);
            best = Some((sa - sb, proven, a, slow.len(), b, fast.len()));
        }
    }
    let (_, at, a, slow, b, fast) = best?;
    let place = common.map_or(String::new(), |c| format!("At {c}, "));
    let mut evidence = format!(
        "{place}{} slower than {} are smeared, against {} at that speed or faster.",
        counted(a, slow),
        speed(at),
        counted(b, fast)
    );
    evidence[..1].make_ascii_uppercase();
    Some(Lesson {
        title: "Use a faster shutter speed".into(),
        evidence,
        try_next: format!(
            "Stay at {} or faster and let the ISO rise: grain can be reduced later, smearing \
             cannot.",
            speed(at)
        ),
        examples: examples(
            with.iter()
                .filter(|x| x.1 > at * 1.02 && is_movement(x.0.seen.verdict))
                .map(|x| x.0),
        ),
        cost: a,
    })
}

/// One autofocus mode misses more than another, or focus is simply missed often.
fn focus_mode(told: &[&Photo<'_>]) -> Option<Lesson> {
    let missed: Vec<&&Photo<'_>> = told.iter().filter(|p| is_focus(p.seen.verdict)).collect();
    let mut modes: Vec<(&str, usize, usize)> = Vec::new();
    for p in told {
        let Some(m) = p.shot.af_mode.as_deref() else {
            continue;
        };
        let miss = usize::from(is_focus(p.seen.verdict));
        match modes.iter_mut().find(|x| x.0 == m) {
            Some(x) => {
                x.1 += miss;
                x.2 += 1;
            }
            None => modes.push((m, miss, 1)),
        }
    }
    modes.retain(|m| m.2 >= EACH_SIDE);
    modes.sort_by(|a, b| share(a.1, a.2).total_cmp(&share(b.1, b.2)));
    if let (Some(best), Some(worst)) = (modes.first(), modes.last())
        && share(worst.1, worst.2) - share(best.1, best.2) >= 0.15
    {
        return Some(Lesson {
            title: format!("{} focused better than {}", best.0, worst.0),
            evidence: format!(
                "With {}, {} are out of focus, against {} with {}.",
                worst.0,
                counted(worst.1, worst.2),
                counted(best.1, best.2),
                best.0
            ),
            try_next: format!(
                "Try {} for the same kind of subject next time and see whether the difference \
                 holds.",
                best.0
            ),
            examples: examples(told.iter().copied().filter(|p| {
                is_focus(p.seen.verdict) && p.shot.af_mode.as_deref() == Some(worst.0)
            })),
            cost: worst.1,
        });
    }
    (share(missed.len(), told.len()) >= 0.25 && missed.len() >= EACH_SIDE).then(|| Lesson {
        title: "Work on focus".into(),
        evidence: format!(
            "{} are out of focus: the animal is soft, and not smeared.",
            counted(missed.len(), told.len())
        ),
        try_next: "Hold the focus on the animal for a moment before you start the burst, and \
                   check that the camera is set to continuous autofocus."
            .into(),
        examples: examples(missed.iter().map(|p| **p)),
        cost: missed.len(),
    })
}

/// The focus point beside the animal.
fn focus_point(photos: &[Photo<'_>]) -> Option<Lesson> {
    let known: Vec<(&Photo<'_>, (f32, f32))> = photos
        .iter()
        .filter_map(|p| Some((p, on_animal(p)?)))
        .collect();
    let beside: Vec<_> = known
        .iter()
        .filter(|(p, (x, y))| {
            // A little beyond the box is still the animal.
            let off = |v: f32| !(-0.1..=1.1).contains(&v);
            (off(*x) || off(*y)) && p.seen.verdict != Verdict::Sharp
        })
        .collect();
    (known.len() >= ENOUGH && beside.len() >= 8 && share(beside.len(), known.len()) >= 0.12).then(
        || Lesson {
            title: "Keep the focus point on the animal".into(),
            evidence: format!(
                "In {} the focus point was beside the animal, and the animal is not sharp.",
                counted(beside.len(), known.len())
            ),
            try_next: "Move the focus point to where the animal will be before it gets there, or \
                       use a larger area when it moves fast."
                .into(),
            examples: examples(beside.iter().map(|b| b.0)),
            cost: beside.len(),
        },
    )
}

/// The face is sharp and the eye is not.
fn eye(photos: &[Photo<'_>]) -> Option<Lesson> {
    let known: Vec<&Photo<'_>> = photos
        .iter()
        .filter(|p| p.seen.eye_sharp().is_some())
        .collect();
    let missed: Vec<&&Photo<'_>> = known.iter().filter(|p| p.seen.eye.is_missed()).collect();
    (known.len() >= ENOUGH && missed.len() >= 6 && share(missed.len(), known.len()) >= 0.12).then(
        || Lesson {
            title: "Focus on the eye".into(),
            evidence: format!(
                "In {} of your best frames the eye is soft while another part of the face is \
                 sharper.",
                counted(missed.len(), known.len())
            ),
            try_next: "Turn on animal or bird eye detection, or put a small focus point on the \
                       eye. For a face turned to you, close the aperture by a stop."
                .into(),
            examples: examples(missed.iter().map(|p| **p)),
            cost: missed.len(),
        },
    )
}

fn room(photos: &[Photo<'_>]) -> Option<(f32, usize, usize)> {
    let mut v: Vec<(f32, bool)> = photos.iter().filter_map(|p| p.seen.room).collect();
    // One kind only: a JPEG's highlights are already bent by the camera.
    if v.iter().filter(|r| r.1).count() >= EACH_SIDE {
        v.retain(|r| r.1);
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let raw = v.iter().filter(|r| r.1).count();
    v.get(v.len() / 2).map(|m| (m.0, v.len(), raw))
}

/// Blown highlights.
fn darker(photos: &[Photo<'_>]) -> Option<Lesson> {
    let known = photos.iter().filter(|p| p.shot.clipped.is_some()).count();
    let blown: Vec<&Photo<'_>> = photos
        .iter()
        .filter(|p| p.shot.clipped.is_some_and(|c| c > 0.02))
        .collect();
    (known >= ENOUGH && share(blown.len(), known) >= 0.15).then(|| Lesson {
        title: "Protect the highlights".into(),
        evidence: format!(
            "In {} more than 2 % of the frame is blown white.",
            counted(blown.len(), known)
        ),
        try_next: "Take off 0.7 exposure compensation for white birds, water and a bright sky \
                   behind the animal."
            .into(),
        examples: examples(blown.iter().copied()),
        cost: blown.len() / 2,
    })
}

fn size(p: &Photo<'_>) -> Option<f32> {
    p.seen.animal.map(|[x0, y0, x1, y1]| (x1 - x0) * (y1 - y0))
}

/// Small in the frame, and the user keeps the larger ones.
fn fill_the_frame(photos: &[Photo<'_>]) -> Option<Lesson> {
    let known: Vec<(&Photo<'_>, f32)> = photos.iter().filter_map(|p| Some((p, size(p)?))).collect();
    let (small, large): (Vec<_>, Vec<_>) = known.iter().partition(|x| x.1 < 0.03);
    if small.len() < EACH_SIDE || large.len() < EACH_SIDE {
        return None;
    }
    let kept = |v: &[&(&Photo<'_>, f32)]| {
        v.iter()
            .filter(|x| x.0.shot.decision == Some(Decision::Pick))
            .count()
    };
    let (a, b) = (kept(&small), kept(&large));
    (share(b, large.len()) - share(a, small.len()) >= 0.15).then(|| Lesson {
        title: "Get closer, or wait for it to come".into(),
        evidence: format!(
            "You kept {} where the animal fills less than 3 % of the frame, against {} where it \
             is larger.",
            counted(a, small.len()),
            counted(b, large.len())
        ),
        try_next: "Let small, distant animals go, or make them part of a wider scene on purpose."
            .into(),
        examples: examples(small.iter().map(|x| x.0)),
        cost: (small.len() - a) / 2,
    })
}

/// The animal touching the edge of the frame.
fn cut_off(photos: &[Photo<'_>]) -> Option<Lesson> {
    let known: Vec<&Photo<'_>> = photos.iter().filter(|p| p.seen.animal.is_some()).collect();
    let cut: Vec<&&Photo<'_>> = known
        .iter()
        .filter(|p| {
            // Rejected and small enough to have fitted: a close portrait is cut on purpose.
            p.shot.decision == Some(Decision::Reject)
                && size(p).is_some_and(|s| s < 0.35)
                && p.seen.animal.is_some_and(|[x0, y0, x1, y1]| {
                    x0 < 0.005 || y0 < 0.005 || x1 > 0.995 || y1 > 0.995
                })
        })
        .collect();
    (known.len() >= ENOUGH && cut.len() >= 8 && share(cut.len(), known.len()) >= 0.1).then(|| {
        Lesson {
            title: "Leave room around the animal".into(),
            evidence: format!(
                "In {} the animal touches the edge of the frame, and you rejected them.",
                counted(cut.len(), known.len())
            ),
            try_next: "Zoom out a little or step back when it is about to move, and crop later."
                .into(),
            examples: examples(cut.iter().map(|p| **p)),
            cost: cut.len(),
        }
    })
}

/// The setting that did best, if it stands out.
fn good(charts: &[Chart], all: &Summary) -> Option<String> {
    let overall = share(all.sharp, all.told);
    charts
        .iter()
        // What the photographer chose for sharpness; the ISO only follows the light.
        .filter(|c| c.by != "ISO")
        .flat_map(|c| c.bars.iter().map(move |b| (c.by, b)))
        .filter(|(_, b)| b.total >= EACH_SIDE)
        .map(|(by, b)| (share(b.sharp, b.total), by, b))
        .filter(|(s, _, _)| *s >= 0.7 && *s >= overall + 0.1)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, by, b)| {
            format!(
                "{} {}: {} are sharp, your best.",
                by,
                b.label,
                counted(b.sharp, b.total)
            )
        })
        .or_else(|| {
            (all.told >= ENOUGH && overall >= 0.75)
                .then(|| format!("{} are sharp.", counted(all.sharp, all.told)))
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    type One = (Shot, Assessed, Option<(f32, f32)>);

    struct Made {
        shots: Vec<One>,
    }

    impl Made {
        fn new() -> Self {
            Self { shots: Vec::new() }
        }

        fn add(&mut self, n: usize, verdict: Verdict, change: impl Fn(&mut Shot, &mut Assessed)) {
            for _ in 0..n {
                let mut s = Shot {
                    decision: Some(if verdict == Verdict::Sharp {
                        Decision::Pick
                    } else {
                        Decision::Reject
                    }),
                    shutter_s: Some(1.0 / 2000.0),
                    iso: Some(400),
                    focal_mm: Some(600.0),
                    burst_len: 1,
                    ..Shot::default()
                };
                let mut a = Assessed {
                    verdict,
                    clear: Some(if verdict == Verdict::Sharp {
                        0.66
                    } else {
                        0.35
                    }),
                    focus: None,
                    closer: Some(0.5),
                    closer_tried: true,
                    eye: Eye::Unknown,
                    doing: None,
                    head: None,
                    head_sure: 0.0,
                    on_head: false,
                    light: Light {
                        lights: 200.0,
                        ..Light::default()
                    },
                    animal: Some([0.25, 0.25, 0.75, 0.75]),
                    grain: Some(1.0),
                    room: None,
                    room_tried: false,
                };
                change(&mut s, &mut a);
                self.shots.push((s, a, Some((0.5, 0.5))));
            }
        }

        fn report(&self) -> Report {
            let photos: Vec<Photo<'_>> = self
                .shots
                .iter()
                .enumerate()
                .map(|(index, (shot, seen, focus))| Photo {
                    index,
                    moment: shot.burst_id.unwrap_or(1000 + index),
                    auto: false,
                    shot,
                    focus: *focus,
                    seen: *seen,
                })
                .collect();
            build(&photos, quality::WEIGHTS)
        }
    }

    fn titles(r: &Report) -> Vec<&str> {
        r.lessons.iter().map(|l| l.title.as_str()).collect()
    }

    #[test]
    fn slow_speeds_that_smear_are_named_with_the_numbers() {
        let mut m = Made::new();
        m.add(18, Verdict::Sharp, |s, _| s.shutter_s = Some(1.0 / 500.0));
        m.add(14, Verdict::CameraShake, |s, _| {
            s.shutter_s = Some(1.0 / 500.0);
        });
        m.add(37, Verdict::Sharp, |s, _| s.shutter_s = Some(0.000_625));
        m.add(3, Verdict::SubjectMoved, |s, _| {
            s.shutter_s = Some(1.0 / 1600.0);
        });
        let r = m.report();
        assert_eq!(titles(&r), ["Use a faster shutter speed"]);
        let l = &r.lessons[0];
        assert_eq!(
            l.evidence,
            "At 600–799 mm, 14 of 32 (44 %) slower than 1/1600 s are smeared, against 3 of 40 (8 %) \
             at that speed or faster."
        );
        assert_eq!(l.examples.len(), 3);
        assert!(l.examples.iter().all(|i| (18..32).contains(i)));
        assert_eq!(
            (r.summary.told, r.summary.sharp, r.summary.movement),
            (72, 55, 17)
        );
    }

    #[test]
    fn too_few_photos_or_a_good_session_give_no_lesson() {
        let mut m = Made::new();
        m.add(10, Verdict::CameraShake, |s, _| s.shutter_s = Some(0.01));
        m.add(12, Verdict::Sharp, |_, _| {});
        assert_eq!(titles(&m.report()), Vec::<&str>::new());
        let mut m = Made::new();
        m.add(80, Verdict::Sharp, |_, _| {});
        m.add(4, Verdict::Soft, |_, _| {});
        let r = m.report();
        assert_eq!(titles(&r), Vec::<&str>::new());
        assert_eq!(r.good.as_deref(), Some("80 of 84 (95 %) are sharp."));
        assert_eq!(
            build(&[], quality::WEIGHTS),
            Report {
                kinds: Kind::ALL.into_iter().map(|k| (k, 0)).collect(),
                ..Report::default()
            }
        );
    }

    #[test]
    fn the_better_autofocus_mode_is_named() {
        let mut m = Made::new();
        m.add(30, Verdict::Sharp, |s, _| {
            s.af_mode = Some("3D-tracking".into());
        });
        m.add(2, Verdict::FocusMiss, |s, _| {
            s.af_mode = Some("3D-tracking".into());
        });
        m.add(14, Verdict::Sharp, |s, _| s.af_mode = Some("Auto".into()));
        m.add(10, Verdict::FocusMiss, |s, _| {
            s.af_mode = Some("Auto".into());
        });
        let r = m.report();
        assert_eq!(titles(&r), ["3D-tracking focused better than Auto"]);
        assert!(r.lessons[0].evidence.contains("10 of 24 (42 %)"));
    }

    #[test]
    fn iso_is_shown_and_never_judged_and_blown_highlights_are() {
        let of = |iso: u32| {
            let mut m = Made::new();
            m.add(40, Verdict::Sharp, |s, a| {
                s.iso = Some(iso);
                a.grain = Some(8.0);
                a.room = Some((1.8, true));
            });
            m.report()
        };
        let (low, high) = (of(100), of(25_600));
        assert_eq!(titles(&high), Vec::<&str>::new());
        assert_eq!(high.iso, Some((25_600, 25_600, 40)));
        assert_eq!(high.rating, low.rating);
        assert_eq!(high.room, Some((1.8, 40, 40)));
        let mut m = Made::new();
        m.add(30, Verdict::Sharp, |s, _| s.clipped = Some(0.0));
        m.add(10, Verdict::Sharp, |s, _| s.clipped = Some(0.06));
        assert_eq!(titles(&m.report()), ["Protect the highlights"]);
    }

    #[test]
    fn at_most_three_lessons_the_dearest_first() {
        let mut m = Made::new();
        m.add(40, Verdict::Sharp, |s, _| s.clipped = Some(0.0));
        m.add(30, Verdict::CameraShake, |s, _| {
            s.shutter_s = Some(1.0 / 250.0);
            s.clipped = Some(0.0);
        });
        m.add(28, Verdict::FocusMiss, |s, _| s.clipped = Some(0.09));
        m.add(15, Verdict::Sharp, |s, a| {
            s.decision = Some(Decision::Reject);
            a.animal = Some([0.0, 0.4, 0.2, 0.6]);
        });
        let r = m.report();
        assert_eq!(
            titles(&r),
            [
                "Use a faster shutter speed",
                "Leave room around the animal",
                "Protect the highlights"
            ]
        );
    }

    #[test]
    fn every_photo_is_in_one_kind_and_the_focus_map_is_relative_to_the_animal() {
        let mut m = Made::new();
        m.add(3, Verdict::Sharp, |_, _| {});
        m.add(2, Verdict::Soft, |_, _| {});
        m.add(1, Verdict::Unknown, |_, _| {});
        m.add(4, Verdict::Sharp, |s, _| {
            s.decision = Some(Decision::Reject);
        });
        let r = m.report();
        assert_eq!(r.kinds.iter().map(|k| k.1).sum::<usize>(), 10);
        assert!(r.kinds.contains(&(Kind::Other, 4)) && r.kinds.contains(&(Kind::Focus, 2)));
        assert_eq!(r.focus_points.len(), 9);
        let (x, y, _) = r.focus_points[0];
        assert!((x - 0.5).abs() < 1e-5 && (y - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_focus_point_beside_the_animal_is_noticed() {
        let mut m = Made::new();
        m.add(40, Verdict::Sharp, |_, _| {});
        m.add(10, Verdict::FocusMiss, |_, a| {
            a.animal = Some([0.6, 0.6, 0.8, 0.8]);
        });
        assert_eq!(titles(&m.report()), ["Keep the focus point on the animal"]);
    }

    #[test]
    fn the_session_is_scored_by_its_keepers_and_not_by_what_was_culled() {
        let mut m = Made::new();
        // A burst of ten good keepers, and four single ones that are small and a bit soft.
        m.add(10, Verdict::Sharp, |s, _| s.burst_id = Some(1));
        m.add(4, Verdict::Sharp, |_, a| {
            a.closer = Some(0.29);
            a.animal = Some([0.45, 0.45, 0.55, 0.55]);
        });
        let r = m.report().rating.unwrap();
        // One moment of 100, four of 68 × 0.6 + 20 + 10 + 4 = 75.
        assert_eq!((r.score, r.keepers, r.moments), (80, 14, 5));
        assert_eq!(r.parts, [Some(74), Some(100), Some(100), Some(52)]);
        // A thousand rejected frames change nothing.
        m.add(1000, Verdict::Soft, |s, _| s.burst_id = Some(2));
        assert_eq!(m.report().rating, Some(r));
        let mut m = Made::new();
        m.add(KEEPERS - 1, Verdict::Sharp, |_, _| {});
        assert_eq!(m.report().rating, None);
    }
}
