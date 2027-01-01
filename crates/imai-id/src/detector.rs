// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding animals in the frame (`MegaDetector` V6).
//!
//! Two output layouts are read (boxes in the letterboxed input's pixels): `e2e`, one output
//! `[1, K, 6]` (x1 y1 x2 y2 score class, suppression done in the model), and `boxes_scores`,
//! outputs `boxes` `[1, K, 4]` and `scores` `[1, K, C]`, suppressed here.

use std::sync::Arc;

use crate::IdError;
use crate::engine::ModelLoader;
use crate::faces::Correction;
use crate::head::{Head, HeadFinder, Pair, Told, around};
use crate::image::{Box4, Rgb, letterbox};
use crate::model::{Model, Tensor, output};
use crate::pack::{DetectorSpec, Pack};

/// One animal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection {
    /// In the photo's pixels.
    pub bbox: Box4,
    /// Confidence.
    pub score: f32,
}

fn area(b: [f32; 4]) -> f32 {
    (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0)
}

/// Greedy non-maximum suppression; kept indices, best first.
pub fn nms(boxes: &[[f32; 4]], scores: &[f32], iou: f32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
    let mut keep = Vec::new();
    while !order.is_empty() {
        let i = order.remove(0);
        keep.push(i);
        let bi = boxes[i];
        order.retain(|&j| {
            let bj = boxes[j];
            let inter = area([
                bi[0].max(bj[0]),
                bi[1].max(bj[1]),
                bi[2].min(bj[2]),
                bi[3].min(bj[3]),
            ]);
            let union = area(bi) + area(bj) - inter;
            let overlap = if union > 0.0 {
                inter / union.max(1e-9)
            } else {
                0.0
            };
            overlap <= iou
        });
    }
    keep
}

/// Candidate boxes and scores, best first.
fn candidates(
    outs: &[(String, Tensor)],
    spec: &DetectorSpec,
    threshold: f32,
    iou: f32,
) -> Vec<([f32; 4], f32)> {
    #[allow(clippy::cast_precision_loss)] // class indices are small
    let class = spec.animal_class as f32;
    if spec.layout == "e2e" {
        let Some(t) = outs.first().map(|o| &o.1) else {
            return Vec::new();
        };
        let mut rows: Vec<([f32; 4], f32)> = t
            .data
            .as_chunks::<6>()
            .0
            .iter()
            .filter(|r| {
                r.iter().all(|v| v.is_finite())
                    && r[4] >= threshold
                    && (r[5].round_ties_even() - class).abs() < 0.5
            })
            .map(|r| ([r[0], r[1], r[2], r[3]], r[4]))
            .collect();
        rows.sort_by(|a, b| b.1.total_cmp(&a.1));
        return rows;
    }
    let (Some(b), Some(s)) = (output(outs, "boxes"), output(outs, "scores")) else {
        return Vec::new();
    };
    let k = b.data.len() / 4;
    let c = s.data.len().checked_div(k).unwrap_or(0);
    let ci = usize::try_from(spec.animal_class).unwrap_or(0);
    if c <= ci {
        return Vec::new();
    }
    let (boxes, scores): (Vec<[f32; 4]>, Vec<f32>) = (0..k)
        .map(|i| {
            (
                [
                    b.data[i * 4],
                    b.data[i * 4 + 1],
                    b.data[i * 4 + 2],
                    b.data[i * 4 + 3],
                ],
                s.data[i * c + ci],
            )
        })
        .filter(|(_, sc)| *sc >= threshold)
        .unzip();
    nms(&boxes, &scores, iou)
        .into_iter()
        .map(|i| (boxes[i], scores[i]))
        .collect()
}

/// What the detector saw.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Seen {
    /// Animals, most confident first, boxes in the photo's pixels.
    pub animals: Vec<Detection>,
    /// No animal, but perhaps a person.
    pub person: bool,
}

/// `MegaDetector`'s class for people.
const PERSON: usize = 1;
/// Low on purpose: it only keeps a photo from being sent to an AI.
const PERHAPS_PERSON: f32 = 0.15;

fn sees_person(outs: &[(String, Tensor)], spec: &DetectorSpec) -> bool {
    if spec.layout == "e2e" {
        return outs.first().is_some_and(|(_, t)| {
            t.data
                .as_chunks::<6>()
                .0
                .iter()
                .any(|r| r[4] >= PERHAPS_PERSON && (r[5] - 1.0).abs() < 0.5)
        });
    }
    output(outs, "scores").is_some_and(|s| {
        let classes = s.shape.last().copied().unwrap_or(0);
        classes > PERSON
            && s.data
                .chunks_exact(classes)
                .any(|r| r[PERSON] >= PERHAPS_PERSON)
    })
}

/// Looks for animals in the photo.
///
/// # Errors
/// If the model fails.
pub fn detect(
    model: &mut dyn Model,
    img: &Rgb,
    spec: &DetectorSpec,
    threshold: f32,
    iou: f32,
) -> Result<Seen, IdError> {
    let (x, scale, (px, py)) = letterbox(img, spec.size, spec.pad, spec.channels == "BGR");
    let input = Tensor::new(vec![1, 3, spec.size, spec.size], x)
        .ok_or_else(|| IdError::Model("detector input".into()))?;
    let outs = model.run(&input)?;
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (w, h) = (img.width as f64, img.height as f64);
    let animals: Vec<Detection> = candidates(&outs, spec, threshold, iou)
        .into_iter()
        .filter_map(|(b, score)| {
            let f = |v: f32, p: f64, lim: f64| ((f64::from(v) - p) / scale).clamp(0.0, lim);
            let bb = (
                f(b[0], px, w),
                f(b[1], py, h),
                f(b[2], px, w),
                f(b[3], py, h),
            );
            (bb.2 - bb.0 >= 2.0 && bb.3 - bb.1 >= 2.0).then_some(Detection { bbox: bb, score })
        })
        .collect();
    let person = animals.is_empty() && sees_person(&outs, spec);
    Ok(Seen { animals, person })
}

/// What a [`Finder`] found, in the photo's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Found {
    /// The animal.
    pub animal: Option<Box4>,
    /// Its head.
    pub head: Option<Head>,
}

/// Finds the animal and its head, without naming it.
pub struct Finder {
    model: Box<dyn Model>,
    spec: DetectorSpec,
    head: Option<HeadFinder>,
}

/// Room around an animal when looking for its head, as times its size.
const ROOM: f64 = 1.1;
/// The same around where the animal was in the photo before.
const ROOM_AFTER: f64 = 1.6;
/// Half of what is looked at around a place where no animal was found, as times the short side.
const WITHOUT: f64 = 0.15;
/// How sure a head must be to say that the animal is still there…
const STILL_THERE: f32 = 1.0;
/// …and when nothing else says there is an animal.
const ALONE: f32 = 1.5;

impl Finder {
    /// From parts (tests, and [`Finder::load`]).
    pub fn new(model: Box<dyn Model>, spec: DetectorSpec) -> Self {
        Self {
            model,
            spec,
            head: None,
        }
    }

    /// With a head finder.
    #[must_use]
    pub fn with_head(mut self, head: HeadFinder) -> Self {
        self.head = Some(head);
        self
    }

    /// Loads the installed pack's detector, and its head finder if it has one.
    ///
    /// # Errors
    /// If the pack has none or it cannot be read.
    pub fn load(pack: &Pack, loader: &dyn ModelLoader) -> Result<Self, IdError> {
        let spec = pack
            .manifest
            .detector
            .clone()
            .ok_or_else(|| IdError::Pack("the pack has no detector".into()))?;
        let model = loader.load(&pack.path(&spec.file), &spec.input, false)?;
        let mut out = Self::new(model, spec);
        let encoder = &pack.manifest.encoder;
        if encoder.patches {
            let path = pack.path(&encoder.file);
            match loader.load(&path, &encoder.input, encoder.int8) {
                Ok(m) => out = out.with_head(HeadFinder::new(m, encoder.clone())),
                Err(e) => tracing::warn!("heads are not looked for: {e}"),
            }
        }
        Ok(out)
    }

    /// The animal the photographer meant and its head. `focus` as in [`Finder::find`]; `before`
    /// is what was found in the frame before of the same burst, if any: then the head is looked
    /// for near there first, several times faster than looking for the animal anew.
    ///
    /// # Errors
    /// If a model fails.
    pub fn look(
        &mut self,
        img: &Rgb,
        focus: Option<(f64, f64)>,
        before: Option<Found>,
    ) -> Result<Found, IdError> {
        if let Some(found) = self.still_there(img, before)? {
            return Ok(found);
        }
        let animal = self.find(img, focus)?;
        let Some(finder) = &mut self.head else {
            return Ok(Found { animal, head: None });
        };
        if let Some(b) = animal {
            let (at, side) = around(b, ROOM);
            let head = finder.find(img, at, side)?;
            return Ok(Found { animal, head });
        }
        // The detector knows few insects: perhaps there is a head all the same. First in the
        // whole photo, then closer.
        #[allow(clippy::cast_precision_loss)] // image sizes
        let (w, h) = (img.width as f64, img.height as f64);
        let (at, side) = around((0.0, 0.0, w, h), 1.0);
        let sure = |h: &Head| h.score >= ALONE;
        let Some(far) = finder.find(img, at, side)?.filter(sure) else {
            return Ok(Found::default());
        };
        let near = side / 3.0;
        let at = (far.x - near / 2.0, far.y - near / 2.0);
        let head = finder.find(img, at, near)?.filter(sure).or(Some(far));
        Ok(Found { animal: None, head })
    }

    /// The animal, and its head where the user says it is. `None` for the head where heads cannot
    /// be looked for.
    ///
    /// # Errors
    /// If a model fails.
    pub fn look_told(
        &mut self,
        img: &Rgb,
        focus: Option<(f64, f64)>,
        told: Told,
    ) -> Result<Found, IdError> {
        // The animal at the place shown, not the one the camera focused on.
        #[allow(clippy::cast_precision_loss)] // image sizes
        let (w, h) = (img.width as f64, img.height as f64);
        let at = (told.x / w.max(1.0), told.y / h.max(1.0));
        let has = |b: &Box4| (b.0..=b.2).contains(&told.x) && (b.1..=b.3).contains(&told.y);
        let animal = self.find(img, Some(at))?;
        let animal = match animal.filter(has) {
            Some(b) => Some(b),
            None => self.find(img, focus)?,
        };
        let Some(finder) = &mut self.head else {
            return Ok(Found { animal, head: None });
        };
        let half = w.min(h) * WITHOUT;
        let there = (told.x - half, told.y - half, told.x + half, told.y + half);
        let (corner, side) = animal
            .filter(has)
            .map_or_else(|| around(there, 1.0), |b| around(b, ROOM));
        let head = finder.find_told(img, corner, side, told)?;
        Ok(Found { animal, head })
    }

    /// Goes by what was learned from the user from now on ([`crate::faces`]).
    pub fn learn(&mut self, c: Option<Arc<Correction>>) {
        if let Some(h) = &mut self.head {
            h.learn(c);
        }
    }

    /// What can be learned from the head last found.
    pub fn take_pair(&mut self) -> Option<Pair> {
        self.head.as_mut()?.take_pair()
    }

    /// The surest eye of a head found by [`Finder::look`], in this or a larger version of the
    /// photo. `None` if none is seen, or eyes cannot be looked for.
    ///
    /// # Errors
    /// If the model fails.
    pub fn eye(&mut self, img: &Rgb, head: Head) -> Result<Option<Head>, IdError> {
        match &mut self.head {
            Some(f) => f.find_eye(img, head),
            None => Ok(None),
        }
    }

    /// Whether heads and eyes can be looked for.
    pub fn sees_heads(&self) -> bool {
        self.head.is_some()
    }

    /// The animal where it was before, moved as its head has moved.
    #[allow(clippy::many_single_char_names)] // places in the photo
    fn still_there(&mut self, img: &Rgb, before: Option<Found>) -> Result<Option<Found>, IdError> {
        let Some(Found {
            animal: Some(b),
            head: Some(was),
        }) = before
        else {
            return Ok(None);
        };
        let Some(finder) = &mut self.head else {
            return Ok(None);
        };
        let ((x, y), side) = around(b, ROOM_AFTER);
        let Some(is) = finder.find(img, (x, y), side)? else {
            return Ok(None);
        };
        // At the edge of where was looked, the animal may have gone further.
        let edge = side / 10.0;
        let inside = (x + edge..x + side - edge).contains(&is.x)
            && (y + edge..y + side - edge).contains(&is.y);
        // Much larger or smaller: something else, or it came closer.
        if is.score < STILL_THERE || !inside || !(0.6..1.7).contains(&(is.r / was.r.max(1.0))) {
            return Ok(None);
        }
        #[allow(clippy::cast_precision_loss)] // image sizes
        let (w, h) = (img.width as f64, img.height as f64);
        let (dx, dy) = (is.x - was.x, is.y - was.y);
        let moved = (
            (b.0 + dx).clamp(0.0, w),
            (b.1 + dy).clamp(0.0, h),
            (b.2 + dx).clamp(0.0, w),
            (b.3 + dy).clamp(0.0, h),
        );
        Ok(
            (moved.2 - moved.0 > 2.0 && moved.3 - moved.1 > 2.0).then_some(Found {
                animal: Some(moved),
                head: Some(is),
            }),
        )
    }

    /// The animal the photographer meant, in the photo's pixels. `focus` as fractions of the
    /// photo's width and height.
    ///
    /// # Errors
    /// If the model fails.
    pub fn find(&mut self, img: &Rgb, focus: Option<(f64, f64)>) -> Result<Option<Box4>, IdError> {
        let threshold = crate::EngineConfig::default().detector_threshold;
        let seen = detect(self.model.as_mut(), img, &self.spec, threshold, 0.5)?;
        #[allow(clippy::cast_precision_loss)] // image sizes
        let at = focus.map(|(x, y)| (x * img.width as f64, y * img.height as f64));
        Ok(choose_subject(&seen.animals, at).map(|d| d.bbox))
    }
}

/// The animal the photographer meant: the most confident one under the focus point, else the
/// most confident.
pub fn choose_subject(dets: &[Detection], focus: Option<(f64, f64)>) -> Option<Detection> {
    let best = |it: &mut dyn Iterator<Item = &Detection>| {
        it.copied()
            .reduce(|a, b| if b.score > a.score { b } else { a })
    };
    if let Some((fx, fy)) = focus {
        let mut under = dets
            .iter()
            .filter(|d| d.bbox.0 <= fx && fx <= d.bbox.2 && d.bbox.1 <= fy && fy <= d.bbox.3);
        if let Some(d) = best(&mut under) {
            return Some(d);
        }
    }
    best(&mut dets.iter())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;
    use crate::model::FnModel;

    fn spec(layout: &str) -> DetectorSpec {
        DetectorSpec {
            file: "d".into(),
            input: "images".into(),
            size: 64,
            layout: layout.into(),
            channels: "RGB".into(),
            pad: 114,
            animal_class: 0,
        }
    }

    #[test]
    fn e2e_boxes_map_back_to_the_photo() {
        // 128 × 64 photo → scale 0.5, padded 16 px top and bottom.
        let img = Rgb::filled(128, 64, [50, 60, 70]);
        let mut m = FnModel(|_: &Tensor| {
            vec![(
                "out".into(),
                Tensor::new(
                    vec![1, 3, 6],
                    vec![
                        10.0, 20.0, 30.0, 40.0, 0.9, 0.0, // animal
                        0.0, 16.0, 64.0, 48.0, 0.95, 1.0, // person: ignored
                        1.0, 17.0, 2.0, 18.0, 0.1, 0.0, // below threshold
                    ],
                )
                .unwrap(),
            )]
        });
        let seen = detect(&mut m, &img, &spec("e2e"), 0.2, 0.5).unwrap();
        assert_eq!(seen.animals.len(), 1);
        assert_eq!(seen.animals[0].bbox, (20.0, 8.0, 60.0, 48.0));
        assert!(!seen.person, "an animal beside a person is an animal");
        // With the animal's row gone, the person is what is left.
        let seen = detect(&mut m, &img, &spec("e2e"), 0.95, 0.5).unwrap();
        assert!(seen.animals.is_empty() && seen.person);
    }

    #[test]
    fn a_person_is_noticed_in_the_other_layout_too() {
        let img = Rgb::filled(64, 64, [0, 0, 0]);
        let mut m = FnModel(|_: &Tensor| {
            let t = |s: Vec<usize>, d: Vec<f32>| Tensor::new(s, d).unwrap();
            vec![
                ("boxes".into(), t(vec![1, 1, 4], vec![1.0, 1.0, 30.0, 30.0])),
                ("scores".into(), t(vec![1, 1, 3], vec![0.05, 0.85, 0.0])),
            ]
        });
        let seen = detect(&mut m, &img, &spec("boxes_scores"), 0.2, 0.5).unwrap();
        assert!(seen.animals.is_empty() && seen.person);
    }

    #[test]
    fn boxes_scores_are_suppressed_here() {
        let img = Rgb::filled(64, 64, [0, 0, 0]);
        let mut m = FnModel(|_: &Tensor| {
            vec![
                (
                    "boxes".into(),
                    Tensor::new(
                        vec![1, 3, 4],
                        vec![
                            0.0, 0.0, 10.0, 10.0, 1.0, 1.0, 10.0, 10.0, 30.0, 30.0, 40.0, 40.0,
                        ],
                    )
                    .unwrap(),
                ),
                (
                    "scores".into(),
                    Tensor::new(vec![1, 3, 1], vec![0.5, 0.9, 0.3]).unwrap(),
                ),
            ]
        });
        let d = detect(&mut m, &img, &spec("boxes_scores"), 0.2, 0.5)
            .unwrap()
            .animals;
        assert_eq!(
            d.iter().map(|d| d.score).collect::<Vec<_>>(),
            vec![0.9, 0.3]
        );
    }

    #[test]
    fn the_subject_is_under_the_focus_point() {
        let a = Detection {
            bbox: (0.0, 0.0, 10.0, 10.0),
            score: 0.9,
        };
        let b = Detection {
            bbox: (20.0, 20.0, 30.0, 30.0),
            score: 0.4,
        };
        assert_eq!(choose_subject(&[a, b], Some((25.0, 25.0))), Some(b));
        assert_eq!(choose_subject(&[a, b], Some((50.0, 50.0))), Some(a));
        assert_eq!(choose_subject(&[a, b], None), Some(a));
        assert_eq!(choose_subject(&[], None), None);
    }
}
