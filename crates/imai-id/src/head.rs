// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding an animal's head.
//!
//! The image encoder that names species looks at a picture in 16 × 16 fields. Halfway through,
//! what it holds for each field says what is there, and a head can be told from the rest with one
//! weight a feature (`head_weights.csv`: the bias, then 1024 weights). The weights were fitted on
//! 57 wildlife photos whose heads were marked by hand, birds, mammals, reptiles, amphibians,
//! insects and spiders, each shifted, widened and mirrored, against the rest of the picture and
//! empty scenes. On photos held back from the fit it pointed at the head in 283 of 284 crops.
//!
//! The eye is found the same way in a closer look at the head (`eye_weights.csv`), fitted on 27
//! heads of birds, mammals, reptiles and amphibians. On animals held back it pointed at an eye in
//! 377 of 378 crops. An eye that is closed, turned away or under water scores low and is "not
//! seen".

use std::sync::Arc;

use crate::IdError;
use crate::faces::{Correction, Field};
use crate::image::{Box4, Rgb, clip_input};
use crate::model::{Model, Tensor};
use crate::pack::EncoderSpec;

/// The encoder's output this reads (`tools/add_patches.py`).
pub const PATCHES: &str = "patches";
/// Below this, there is no head to speak of.
const LEAST: f32 = 0.5;
/// Below this, no eye is seen: nine of ten crops without one stay below, nineteen of twenty with
/// one are above.
const LEAST_EYE: f32 = 2.5;
/// How much of the head's surroundings the look for the eye takes in, as times its size.
pub const EYE_ROOM: f64 = 1.5;

/// A head, in the photo's pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Head {
    /// Its middle.
    pub x: f64,
    /// Its middle.
    pub y: f64,
    /// Half its size, roughly.
    pub r: f64,
    /// How sure: 0.5 is barely, 3 is usual.
    pub score: f32,
}

/// A head shown by the user, or one surely found, as fields to learn from ([`crate::faces`]): the
/// right one, and the one most like a head elsewhere.
pub type Pair = (Field, Field);

/// Where the user says the head is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Told {
    /// Its middle, in the photo's pixels.
    pub x: f64,
    /// Its middle.
    pub y: f64,
    /// It is exactly there, not only near it.
    pub exact: bool,
}

/// As sure as a head can be: the user said so.
pub const TOLD: f32 = 9.0;
/// A head this sure is noted as well found.
const SOUND: f32 = 4.5;
/// How far from where a head was in another frame of the burst it is looked for, in fields.
const NEAR: f64 = 3.0;

/// The bias and the weights.
type Weights = (f32, Vec<f32>);

/// The weights a head is found with, as they came.
pub fn head_weights() -> &'static [f32] {
    &weights(What::Head).1
}

fn read(text: &str) -> Weights {
    let mut v = text.lines().filter_map(|l| l.trim().parse().ok());
    (v.next().unwrap_or(0.0), v.collect())
}

/// What is pointed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Head,
    Eye,
}

fn weights(what: What) -> &'static Weights {
    static HEAD: std::sync::OnceLock<Weights> = std::sync::OnceLock::new();
    static EYE: std::sync::OnceLock<Weights> = std::sync::OnceLock::new();
    match what {
        What::Head => HEAD.get_or_init(|| read(include_str!("head_weights.csv"))),
        What::Eye => EYE.get_or_init(|| read(include_str!("eye_weights.csv"))),
    }
}

/// Points at heads.
pub struct HeadFinder {
    model: Box<dyn Model>,
    spec: EncoderSpec,
    learned: Option<Arc<Correction>>,
    pair: Option<Pair>,
}

impl HeadFinder {
    /// With the encoder, which must have the output [`PATCHES`].
    pub fn new(model: Box<dyn Model>, spec: EncoderSpec) -> Self {
        Self {
            model,
            spec,
            learned: None,
            pair: None,
        }
    }

    /// Goes by what was learned from the user from now on.
    pub fn learn(&mut self, c: Option<Arc<Correction>>) {
        self.learned = c.filter(|c| c.change.len() == head_weights().len());
    }

    /// What can be learned from the head last found, if it was shown or surely one.
    pub fn take_pair(&mut self) -> Option<Pair> {
        self.pair.take()
    }

    /// The head in the square where the user says it is.
    ///
    /// # Errors
    /// If the model fails.
    pub fn find_told(
        &mut self,
        img: &Rgb,
        (x, y): (f64, f64),
        side: f64,
        told: Told,
    ) -> Result<Option<Head>, IdError> {
        self.look(img, (x, y), side, What::Head, Some(told))
    }

    /// The likeliest head in the square with its corner at (`x`, `y`) and `side` pixels wide. It
    /// may reach beyond the photo.
    ///
    /// # Errors
    /// If the model fails.
    pub fn find(
        &mut self,
        img: &Rgb,
        (x, y): (f64, f64),
        side: f64,
    ) -> Result<Option<Head>, IdError> {
        self.look(img, (x, y), side, What::Head, None)
    }

    /// The surest eye of `head`: its middle and roughly half its size. `None` if none is seen.
    ///
    /// # Errors
    /// If the model fails.
    pub fn find_eye(&mut self, img: &Rgb, head: Head) -> Result<Option<Head>, IdError> {
        let side = head.r * 2.0 * EYE_ROOM;
        let corner = (head.x - side / 2.0, head.y - side / 2.0);
        self.look(img, corner, side, What::Eye, None)
    }

    fn look(
        &mut self,
        img: &Rgb,
        (x, y): (f64, f64),
        side: f64,
        what: What,
        told: Option<Told>,
    ) -> Result<Option<Head>, IdError> {
        if what == What::Head {
            self.pair = None;
        }
        let Some(crop) = square(img, x, y, side) else {
            return Ok(None);
        };
        let px = self.spec.size;
        let input = clip_input(&[crop], px, self.spec.mean, self.spec.std);
        let input = Tensor::new(vec![1, 3, px, px], input)
            .ok_or_else(|| IdError::Model("head input".into()))?;
        let outs = self.model.run(&input)?;
        let patches = outs
            .iter()
            .find(|(n, _)| n == PATCHES)
            .ok_or_else(|| IdError::Model(format!("the encoder has no output {PATCHES}")))?;
        let learned = self.learned.as_ref().map(|c| c.change.as_slice());
        let told = told.map(|t| ((t.x - x) / side, (t.y - y) / side, t.exact));
        let found = point(&patches.1, what, learned, told);
        if let Some(p) = &found
            && what == What::Head
            && (told.is_some_and(|t| t.2) || p.score >= SOUND)
        {
            self.pair = pair(&patches.1, p);
        }
        Ok(found.map(|p| {
            let field = side / f64::from(p.grid);
            Head {
                x: x + p.x * field,
                y: y + p.y * field,
                r: p.r * field,
                score: p.score,
            }
        }))
    }
}

/// A square of the photo, its edge repeated where the square reaches beyond it.
fn square(img: &Rgb, x: f64, y: f64, side: f64) -> Option<Rgb> {
    if img.width == 0 || img.height == 0 || !(1.0..1e5).contains(&side) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // image sizes
    let (x, y, n) = (x.round() as i64, y.round() as i64, side.round() as usize);
    let at = |from: i64, i: usize, len: usize| {
        let v = from.saturating_add(i64::try_from(i).unwrap_or(0)).max(0);
        usize::try_from(v).unwrap_or(0).min(len - 1)
    };
    let columns: Vec<usize> = (0..n).map(|i| at(x, i, img.width) * 3).collect();
    let mut pixels = Vec::with_capacity(n * n * 3);
    for j in 0..n {
        let from = at(y, j, img.height) * img.width * 3;
        let row = &img.pixels[from..from + img.width * 3];
        for &c in &columns {
            pixels.extend_from_slice(&row[c..c + 3]);
        }
    }
    Some(Rgb {
        width: n,
        height: n,
        pixels,
    })
}

struct Point {
    x: f64,
    y: f64,
    r: f64,
    score: f32,
    grid: u16,
    /// The field it was found by.
    field: usize,
    /// How much like a head every field is.
    like: Vec<f32>,
}

/// A field evened out: mean 0, spread 1.
#[allow(clippy::cast_precision_loss)] // a thousand features
fn even(f: &[f32]) -> Field {
    let mean = f.iter().sum::<f32>() / f.len() as f32;
    let var = f.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / f.len() as f32;
    let spread = var.sqrt().max(1e-6);
    f.iter().map(|v| (v - mean) / spread).collect()
}

/// The field of the head, and the one most like a head that is not beside it.
fn pair(t: &Tensor, p: &Point) -> Option<Pair> {
    let features = t.shape.last().copied().filter(|n| *n > 0)?;
    let n = usize::from(p.grid);
    let field = |i: usize| t.data.chunks_exact(features).nth(i + 1).map(even);
    let away = |i: &usize| (i % n).abs_diff(p.field % n) > 2 || (i / n).abs_diff(p.field / n) > 2;
    let rival = (0..p.like.len())
        .filter(away)
        .max_by(|&a, &b| p.like[a].total_cmp(&p.like[b]))?;
    Some((field(p.field)?, field(rival)?))
}

/// Where the head or the eye is in the encoder's fields (`[1, 1 + n × n, features]`), going by
/// what was `learned` too. `told`: where the user says it is, as fractions of the picture, and
/// whether exactly there.
#[allow(clippy::cast_precision_loss, clippy::many_single_char_names)] // a few hundred fields
fn point(
    t: &Tensor,
    what: What,
    learned: Option<&[f32]>,
    told: Option<(f64, f64, bool)>,
) -> Option<Point> {
    let (bias, w) = weights(what);
    let features = t.shape.last().copied()?;
    if features != w.len() || features == 0 {
        return None;
    }
    let fields = (t.data.len() / features).checked_sub(1)?;
    let n = fields.isqrt();
    if n == 0 || n * n != fields {
        return None;
    }
    let raw: Vec<f32> = t
        .data
        .chunks_exact(features)
        .skip(1)
        .map(|f| {
            let mean = f.iter().sum::<f32>() / features as f32;
            let var = f.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / features as f32;
            let dot: f32 = match learned.filter(|_| what == What::Head) {
                Some(c) => {
                    let w = w.iter().zip(c).map(|(w, c)| w + c);
                    f.iter().zip(w).map(|(v, w)| (v - mean) * w).sum()
                }
                None => f.iter().zip(w).map(|(v, w)| (v - mean) * w).sum(),
            };
            bias + dot / var.sqrt().max(1e-6)
        })
        .collect();
    // An eye may be a single field: evening out would lose it.
    let (smooth, least) = match what {
        What::Head => (smoothed(&raw, n), LEAST),
        What::Eye => (raw, LEAST_EYE),
    };
    let likeliest = |from: &mut dyn Iterator<Item = usize>| {
        from.max_by(|&a, &b| smooth[a].total_cmp(&smooth[b]))
    };
    let best = match told {
        None => likeliest(&mut (0..fields))?,
        Some((x, y, exact)) => {
            let (x, y) = (x * n as f64, y * n as f64);
            let within = if exact { 0.75 } else { NEAR };
            let far = |i: usize| (((i % n) as f64 + 0.5 - x), ((i / n) as f64 + 0.5 - y));
            likeliest(&mut (0..fields).filter(|&i| {
                let (dx, dy) = far(i);
                dx.hypot(dy) <= within
            }))?
        }
    };
    let score = smooth[best];
    if !score.is_finite() || (told.is_none() && score < least) {
        return None;
    }
    let grid = u16::try_from(n).ok()?;
    if let Some((x, y, exact)) = told
        && (exact || score < least)
    {
        // The user knows best; its size is a guess where the finder sees no head.
        let r = around_field(&smooth, n, best).filter(|_| score >= least);
        let (fx, fy) = ((best % n) as f64 + 0.5, (best / n) as f64 + 0.5);
        let (x, y) = if exact {
            (x * n as f64, y * n as f64)
        } else {
            (fx, fy)
        };
        return Some(Point {
            x,
            y,
            r: r.map_or(GUESSED, |r| r.2.clamp(0.8, 4.0)),
            score: TOLD,
            grid,
            field: best,
            like: smooth,
        });
    }
    let (x, y, r) = around_field(&smooth, n, best)?;
    Some(Point {
        x,
        y,
        r,
        score: if told.is_some() { TOLD } else { score },
        grid,
        field: best,
        like: smooth,
    })
}

/// Half the size of a head the finder does not see, in fields.
const GUESSED: f64 = 1.5;

/// The middle and half the size of the fields around `best` that are at least half as sure.
#[allow(clippy::cast_precision_loss)] // a few hundred fields
fn around_field(smooth: &[f32], n: usize, best: usize) -> Option<(f64, f64, f64)> {
    let fields = smooth.len();
    let score = smooth[best];
    if score <= 0.0 {
        return None;
    }
    let mut seen = vec![false; fields];
    let (mut todo, mut x, mut y, mut count) = (vec![best], 0.0, 0.0, 0.0f64);
    seen[best] = true;
    while let Some(i) = todo.pop() {
        let (cx, cy) = (i % n, i / n);
        x += cx as f64 + 0.5;
        y += cy as f64 + 0.5;
        count += 1.0;
        let near = [
            (cx > 0).then(|| i - 1),
            (cx + 1 < n).then_some(i + 1),
            (cy > 0).then(|| i - n),
            (cy + 1 < n).then_some(i + n),
        ];
        for j in near.into_iter().flatten() {
            if !seen[j] && smooth[j] > score / 2.0 {
                seen[j] = true;
                todo.push(j);
            }
        }
    }
    Some((x / count, y / count, (count / std::f64::consts::PI).sqrt()))
}

/// Each field with its neighbours, weighted 1-2-1 both ways, the edge repeated.
fn smoothed(v: &[f32], n: usize) -> Vec<f32> {
    let line = |v: &[f32], step: usize, along: &dyn Fn(usize) -> usize| -> Vec<f32> {
        (0..v.len())
            .map(|i| {
                let a = along(i);
                let before = if a > 0 { i - step } else { i };
                let after = if a + 1 < n { i + step } else { i };
                (v[before] + 2.0 * v[i] + v[after]) / 4.0
            })
            .collect()
    };
    let rows = line(v, n, &|i| i / n);
    line(&rows, 1, &|i| i % n)
}

/// The square to look for a head in: `b` with room around it, `times` as wide.
pub fn around(b: Box4, times: f64) -> ((f64, f64), f64) {
    let side = (b.2 - b.0).max(b.3 - b.1) * times;
    let (x, y) = (f64::midpoint(b.0, b.2), f64::midpoint(b.1, b.3));
    ((x - side / 2.0, y - side / 2.0), side)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
pub(crate) mod tests {
    use super::*;
    use crate::model::FnModel;

    /// Features of 4 × 4 fields that look like a head only in field `at`.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn fields(at: Option<usize>, strength: f32) -> Tensor {
        let w = &weights(What::Head).1;
        let mean = w.iter().sum::<f32>() / w.len() as f32;
        let mut data = Vec::new();
        for f in 0..17 {
            let sign = if Some(f) == at.map(|a| a + 1) {
                strength
            } else {
                0.0
            };
            data.extend(w.iter().map(|w| (w - mean) * sign));
        }
        Tensor::new(vec![1, 17, w.len()], data).unwrap()
    }

    fn spec() -> EncoderSpec {
        EncoderSpec {
            file: "e".into(),
            input: "i".into(),
            size: 32,
            mean: [0.0; 3],
            std: [1.0; 3],
            logit_scale: 1.0,
            int8: true,
            patches: true,
        }
    }

    #[test]
    fn the_weights_are_all_there() {
        for what in [What::Head, What::Eye] {
            let (bias, w) = weights(what);
            assert_eq!(w.len(), 1024);
            assert!(*bias < 0.0 && w.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn a_head_is_pointed_at_in_the_photos_pixels() {
        // Field 6 of 4 × 4: third column, second row.
        let model = FnModel(|_: &Tensor| vec![(PATCHES.to_owned(), fields(Some(6), 1.0))]);
        let mut f = HeadFinder::new(Box::new(model), spec());
        let img = Rgb {
            width: 100,
            height: 60,
            pixels: vec![9; 100 * 60 * 3],
        };
        // A square reaching beyond the photo on every side.
        let h = f.find(&img, (-10.0, -20.0), 120.0).unwrap().unwrap();
        assert!((h.x - (-10.0 + 2.5 * 30.0)).abs() < 1.0, "{h:?}");
        assert!((h.y - (-20.0 + 1.5 * 30.0)).abs() < 1.0, "{h:?}");
        assert!(h.score > 1.0 && h.r > 10.0, "{h:?}");
    }

    #[test]
    fn the_user_knows_better_and_is_learned_from() {
        // Like a head only in field 6; the user says it is in field 9 (second column, third row).
        let model = FnModel(|_: &Tensor| vec![(PATCHES.to_owned(), fields(Some(6), 1.0))]);
        let mut f = HeadFinder::new(Box::new(model), spec());
        let img = Rgb {
            width: 160,
            height: 160,
            pixels: vec![9; 160 * 160 * 3],
        };
        let mut told = Told {
            x: 62.0,
            y: 98.0,
            exact: true,
        };
        let h = f.find_told(&img, (0.0, 0.0), 160.0, told).unwrap().unwrap();
        assert!(
            (h.x - 62.0).abs() < 0.1 && (h.y - 98.0).abs() < 0.1,
            "{h:?}"
        );
        assert!(h.score >= TOLD && h.r > 30.0, "{h:?}");
        // On four by four fields nothing is far enough away to be told apart.
        assert_eq!(f.take_pair(), None);
        // In another frame it is near there: the likeliest field around is taken.
        told.exact = false;
        let h = f.find_told(&img, (0.0, 0.0), 160.0, told).unwrap().unwrap();
        assert!(
            (h.x - 100.0).abs() < 1.0 && (h.y - 60.0).abs() < 1.0,
            "{h:?}"
        );
        // Outside of what is looked at there is nothing.
        told.x = 900.0;
        assert_eq!(f.find_told(&img, (0.0, 0.0), 160.0, told).unwrap(), None);
        // What was learned moves the head: field 6 no longer looks like one.
        let against: Vec<f32> = head_weights().iter().map(|w| -w).collect();
        f.learn(Some(Arc::new(Correction {
            change: against,
            from: 0,
            before: 0,
            after: 0,
            spoiled: 0,
        })));
        assert_eq!(f.find(&img, (0.0, 0.0), 160.0).unwrap(), None);
    }

    #[test]
    fn an_empty_scene_has_no_head_and_a_wrong_model_is_an_error() {
        assert!(point(&fields(None, 1.0), What::Head, None, None).is_none());
        let img = Rgb {
            width: 10,
            height: 10,
            pixels: vec![9; 300],
        };
        let model = FnModel(|_: &Tensor| vec![("other".to_owned(), fields(None, 1.0))]);
        let mut f = HeadFinder::new(Box::new(model), spec());
        assert!(f.find(&img, (0.0, 0.0), 10.0).is_err());
        assert_eq!(f.find(&img, (0.0, 0.0), 0.0).unwrap(), None);
    }

    #[test]
    fn a_square_beyond_the_photo_repeats_its_edge() {
        let img = Rgb {
            width: 2,
            height: 1,
            pixels: vec![1, 1, 1, 2, 2, 2],
        };
        let s = square(&img, -1.0, -1.0, 4.0).unwrap();
        let row: Vec<u8> = s.pixels[..12].iter().step_by(3).copied().collect();
        assert_eq!(row, [1, 1, 2, 2]);
        assert_eq!(s.pixels.len(), 48);
    }
}
