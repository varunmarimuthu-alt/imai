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

use crate::IdError;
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

/// The bias and the weights.
type Weights = (f32, Vec<f32>);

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
}

impl HeadFinder {
    /// With the encoder, which must have the output [`PATCHES`].
    pub fn new(model: Box<dyn Model>, spec: EncoderSpec) -> Self {
        Self { model, spec }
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
        self.look(img, (x, y), side, What::Head)
    }

    /// The surest eye of `head`: its middle and roughly half its size. `None` if none is seen.
    ///
    /// # Errors
    /// If the model fails.
    pub fn find_eye(&mut self, img: &Rgb, head: Head) -> Result<Option<Head>, IdError> {
        let side = head.r * 2.0 * EYE_ROOM;
        let corner = (head.x - side / 2.0, head.y - side / 2.0);
        self.look(img, corner, side, What::Eye)
    }

    fn look(
        &mut self,
        img: &Rgb,
        (x, y): (f64, f64),
        side: f64,
        what: What,
    ) -> Result<Option<Head>, IdError> {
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
        Ok(point(&patches.1, what).map(|p| {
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
}

/// Where the head or the eye is in the encoder's fields (`[1, 1 + n × n, features]`).
#[allow(clippy::cast_precision_loss, clippy::many_single_char_names)] // a few hundred fields
fn point(t: &Tensor, what: What) -> Option<Point> {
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
            let dot: f32 = f.iter().zip(w).map(|(v, w)| (v - mean) * w).sum();
            bias + dot / var.sqrt().max(1e-6)
        })
        .collect();
    // An eye may be a single field: evening out would lose it.
    let (smooth, least) = match what {
        What::Head => (smoothed(&raw, n), LEAST),
        What::Eye => (raw, LEAST_EYE),
    };
    let best = (0..fields).max_by(|&a, &b| smooth[a].total_cmp(&smooth[b]))?;
    let score = smooth[best];
    if !score.is_finite() || score < least {
        return None;
    }
    // The fields around it that are at least half as sure.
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
    Some(Point {
        x: x / count,
        y: y / count,
        r: (count / std::f64::consts::PI).sqrt(),
        score,
        grid: u16::try_from(n).ok()?,
    })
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
    fn an_empty_scene_has_no_head_and_a_wrong_model_is_an_error() {
        assert!(point(&fields(None, 1.0), What::Head).is_none());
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
