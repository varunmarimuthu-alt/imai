// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What went wrong with a soft photo: focus, camera shake or the animal moving.
//!
//! A sharp edge changes a lot when it is blurred again, a soft one hardly (the idea published by
//! Crete and others in 2007). Measured along four directions, that gives a number per direction
//! that does not depend on contrast: near 0.7 for sharp detail, near 0.3 for defocus. Defocus
//! softens every direction alike; movement softens one and leaves the one across it. Comparing
//! the animal with the clearest part of its surroundings then tells a focus miss (something
//! else is sharp) from general softness, and the animal moving from the camera moving.
//!
//! The limits were set on 53 real wildlife photos blurred in known ways, at the size named in
//! [`WORK_PX`].

use crate::sharpness::Region;

/// The long side of the image to measure; the limits below hold near this size.
pub const WORK_PX: u32 = 1920;
/// Blurred again over this many pixels.
const REACH: usize = 9;
/// Grey levels a pixel an edge must rise, after smoothing, to be looked at.
const EDGE: f32 = 1.5;
/// Edge pixels needed for an answer.
const ENOUGH: u32 = 200;
/// Tiles across and down for the surroundings.
const TILES: usize = 8;

/// How clear the edges of a region are along each direction: 0°, 45°, 90° and 135°.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clarity(pub [f32; 4]);

impl Clarity {
    /// Along the softest direction, and along the one across it. Defocus leaves the two alike,
    /// movement does not. (The slanted directions step further, so they always read a little
    /// higher and are only compared with each other.)
    fn softest(&self) -> (f32, f32) {
        let i = (1..4).fold(0, |m, i| if self.0[i] < self.0[m] { i } else { m });
        (self.0[i], self.0[(i + 2) % 4])
    }

    /// The mean of the four, 0 to 1.
    pub fn mean(&self) -> f32 {
        self.0.iter().sum::<f32>() / 4.0
    }
}

/// What a photo's sharpness says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The subject is sharp.
    Sharp,
    /// The subject is soft and something near it is sharp.
    FocusMiss,
    /// The subject is smeared and its surroundings are sharp.
    SubjectMoved,
    /// Everything is smeared.
    CameraShake,
    /// Soft all over, with nothing to say why.
    Soft,
    /// Too little detail to tell.
    Unknown,
}

/// A photo's subject and the clearest part of its surroundings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// The subject.
    pub subject: Option<Clarity>,
    /// The clearest tile that does not touch the subject.
    pub around: Option<Clarity>,
}

impl Look {
    /// How clear the subject is along its softest direction, for the quality score.
    pub fn least(&self) -> Option<f32> {
        Some(self.subject?.softest().0)
    }

    /// What it says.
    pub fn verdict(&self) -> Verdict {
        let Some(s) = self.subject else {
            return Verdict::Unknown;
        };
        let (along, across) = s.softest();
        let clear = |least: f32| self.around.is_some_and(|a| a.softest().0 >= least);
        if along < 0.50 && across - along >= 0.12 && along <= 0.80 * across {
            return if clear(0.50) {
                Verdict::SubjectMoved
            } else {
                Verdict::CameraShake
            };
        }
        if f32::midpoint(along, across) < 0.45 {
            return if clear(0.48) {
                Verdict::FocusMiss
            } else {
                Verdict::Soft
            };
        }
        Verdict::Sharp
    }
}

#[derive(Clone, Copy, Default)]
struct Sums {
    change: [f32; 4],
    lost: [f32; 4],
    n: u32,
}

impl Sums {
    /// Takes in the edge at pixel `i` of an image `w` wide, along 0°, 45°, 90° and 135°.
    fn add(&mut self, g: &[f32], i: usize, w: usize) {
        self.n += 1;
        for (d, step) in [1, w + 1, w, w - 1].into_iter().enumerate() {
            let change = (g[i] - g[i - step]).abs();
            // The same difference after a mean of nine along the direction: all but the two
            // ends cancel out.
            #[allow(clippy::cast_precision_loss)] // nine
            let after =
                (g[i + step * (REACH / 2)] - g[i - step * (REACH / 2 + 1)]).abs() / REACH as f32;
            self.change[d] += change;
            self.lost[d] += (change - after).max(0.0);
        }
    }

    fn clarity(&self, enough: u32) -> Option<Clarity> {
        (self.n >= enough).then(|| {
            Clarity(std::array::from_fn(|i| {
                self.lost[i] / self.change[i].max(1e-6)
            }))
        })
    }
}

/// Measures `subject` and its surroundings in an 8-bit grey image, `w` × `h`, row by row.
pub fn look(grey: &[u8], w: usize, h: usize, subject: Region) -> Look {
    let none = Look {
        subject: None,
        around: None,
    };
    if w < 4 * REACH || h < 4 * REACH || grey.len() < w * h {
        return none;
    }
    let g = box3(grey, w, h);
    let edges = edges(&g, w, h);
    // A tenth in from the animal's box: its corners are mostly background.
    let (dx, dy) = (
        subject.x1.saturating_sub(subject.x0) / 10,
        subject.y1.saturating_sub(subject.y0) / 10,
    );
    let inner = Region {
        x0: subject.x0 + dx,
        y0: subject.y0 + dy,
        x1: subject.x1.saturating_sub(dx),
        y1: subject.y1.saturating_sub(dy),
    };
    let mut at = Sums::default();
    let mut tiles = [Sums::default(); TILES * TILES];
    for y in REACH..h - REACH {
        let row = (y * TILES / h) * TILES;
        for x in REACH..w - REACH {
            let i = y * w + x;
            if edges[i] <= EDGE {
                continue;
            }
            let inside = x >= inner.x0 && x < inner.x1 && y >= inner.y0 && y < inner.y1;
            let tile = &mut tiles[row + x * TILES / w];
            tile.n += 1;
            at.n += u32::from(inside);
            // Steps along 0°, 45°, 90° and 135°.
            for (d, step) in [1, w + 1, w, w - 1].into_iter().enumerate() {
                let change = (g[i] - g[i - step]).abs();
                // The same difference after a mean of nine along the direction: all but the
                // two ends cancel out.
                #[allow(clippy::cast_precision_loss)] // nine
                let after = (g[i + step * (REACH / 2)] - g[i - step * (REACH / 2 + 1)]).abs()
                    / REACH as f32;
                let lost = (change - after).max(0.0);
                tile.change[d] += change;
                tile.lost[d] += lost;
                if inside {
                    at.change[d] += change;
                    at.lost[d] += lost;
                }
            }
        }
    }
    let enough = u32::try_from(w * h / (TILES * TILES) * 3 / 100)
        .unwrap_or(u32::MAX)
        .max(ENOUGH);
    let around = tiles
        .iter()
        .enumerate()
        .filter(|(t, _)| {
            let (tx, ty) = (t % TILES, t / TILES);
            let (x0, x1) = (tx * w / TILES, (tx + 1) * w / TILES);
            let (y0, y1) = (ty * h / TILES, (ty + 1) * h / TILES);
            x1 <= subject.x0 || x0 >= subject.x1 || y1 <= subject.y0 || y0 >= subject.y1
        })
        .filter_map(|(_, s)| s.clarity(enough))
        .max_by(|a, b| a.mean().total_cmp(&b.mean()));
    Look {
        subject: at.clarity(ENOUGH),
        around,
    }
}

/// How clear an eye is, and the clearest parts of the face around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeLook {
    /// The eye.
    pub eye: f32,
    /// The clearest fifth of the face without the eye.
    pub face: Option<f32>,
}

/// An eye this clear is sharp. On 26 heads of free photos, sharp eyes read 0.58 to 0.68; the same
/// eyes blurred by one pixel 0.48 to 0.58, by 1.7 pixels 0.34 to 0.45.
pub const EYE_SHARP: f32 = 0.50;
/// The longest side of a head's picture to measure an eye in.
pub const FACE_PX: usize = 900;
/// The least radius of an eye that can be measured, in pixels.
const LEAST_EYE: f32 = 8.0;

/// Measures the eye at (`x`, `y`) with about the radius `r` in a square grey picture of the head,
/// `n` pixels a side. `None` if the eye is too small or too plain to tell.
#[allow(clippy::many_single_char_names)] // the usual names for image loops
pub fn eye(grey: &[u8], n: usize, (x, y): (f32, f32), r: f32) -> Option<EyeLook> {
    if n < 4 * REACH || grey.len() < n * n || r < LEAST_EYE {
        return None;
    }
    let g = box3(grey, n, n);
    let edges = edges(&g, n, n);
    let tile = (n / 8).max(24);
    let across = n.div_ceil(tile);
    let mut at = Sums::default();
    let mut tiles = vec![Sums::default(); across * across];
    let near = r.max(10.0);
    for row in REACH..n - REACH {
        for col in REACH..n - REACH {
            let i = row * n + col;
            if edges[i] <= EDGE {
                continue;
            }
            #[allow(clippy::cast_precision_loss)] // a few hundred pixels
            let away = (col as f32 - x).hypot(row as f32 - y);
            let sums = if away <= near {
                &mut at
            } else if away > near * 1.8 {
                &mut tiles[row / tile * across + col / tile]
            } else {
                // The rim belongs to neither.
                continue;
            };
            sums.add(&g, i, n);
        }
    }
    // Only what is on the head: the corners are background.
    #[allow(clippy::cast_precision_loss)] // a few hundred pixels
    let on_head = |t: usize| {
        let middle = |k: usize| (k as f32 + 0.5) * tile as f32 - n as f32 / 2.0;
        middle(t % across).hypot(middle(t / across)) <= n as f32 * 0.36
    };
    let mut face: Vec<f32> = tiles
        .iter()
        .enumerate()
        .filter(|(t, _)| on_head(*t))
        .filter_map(|(_, s)| Some(s.clarity(60)?.mean()))
        .collect();
    face.sort_by(f32::total_cmp);
    Some(EyeLook {
        eye: at.clarity(40)?.mean(),
        face: face.get(face.len() * 4 / 5).copied(),
    })
}

/// A head read this clear at full size, or more, is sharp. Set on 41 frames of an eagle sorted by
/// eye: blurred heads read 0.27 and less, sharp ones 0.29 and more but for the four softest. On 17
/// frames not looked at before, those the photographer had kept read 0.36 and more.
pub const HEAD_SHARP: f32 = 0.29;
/// A head read below this is soft. Between the two Imai does not say.
pub const HEAD_SOFT: f32 = 0.24;
/// The least half size of a head that can be judged, in pixels.
pub const LEAST_HEAD: f32 = 20.0;
/// How much of its surroundings the measure needs to see, as times half the head's size.
pub const HEAD_ROOM: f32 = 2.2;

/// A colour and how it spreads, to tell the animal from what is behind it.
struct Tint {
    mean: [f32; 3],
    /// The inverse of the spread.
    inv: [[f32; 3]; 3],
    log_det: f32,
}

impl Tint {
    #[allow(clippy::cast_precision_loss, clippy::many_single_char_names)] // a matrix of cells
    fn of(cells: &[[f32; 3]]) -> Option<Self> {
        if cells.len() < 12 {
            return None;
        }
        let n = cells.len() as f32;
        let mean: [f32; 3] = std::array::from_fn(|k| cells.iter().map(|c| c[k]).sum::<f32>() / n);
        let mut s = [[0.0f32; 3]; 3];
        for c in cells {
            for (i, row) in s.iter_mut().enumerate() {
                for (j, v) in row.iter_mut().enumerate() {
                    *v += (c[i] - mean[i]) * (c[j] - mean[j]) / n;
                }
            }
        }
        for (i, row) in s.iter_mut().enumerate() {
            // Three grey levels of leeway, so an even sky is not taken too exactly.
            row[i] += 9.0;
        }
        let minor = |i: usize, j: usize| {
            let (a, b, c, d) = ((i + 1) % 3, (i + 2) % 3, (j + 1) % 3, (j + 2) % 3);
            s[a][c] * s[b][d] - s[a][d] * s[b][c]
        };
        let det = (0..3).map(|j| s[0][j] * minor(0, j)).sum::<f32>();
        (det > 0.0).then(|| Self {
            mean,
            inv: std::array::from_fn(|i| std::array::from_fn(|j| minor(j, i) / det)),
            log_det: det.ln(),
        })
    }

    /// How well a colour fits, to compare.
    fn fits(&self, c: [f32; 3]) -> f32 {
        let d: [f32; 3] = std::array::from_fn(|k| c[k] - self.mean[k]);
        let far: f32 = (0..3)
            .map(|i| (0..3).map(|j| d[i] * self.inv[i][j] * d[j]).sum::<f32>())
            .sum();
        -0.5 * (far + self.log_det)
    }
}

/// How clear a head is, 0 to 1, measured on the head alone: `rgb` is the photo around it at full
/// size, `w` × `h`, the head's middle at `at` and half its size `r`.
///
/// Ground or leaves behind a head have edges of their own, and behind a blurred one they are
/// often sharp. They are told from it by their colour, which is learned from the photo itself:
/// the middle of the head on one side, a ring above and beside it on the other. `None` if the
/// head is too small or too plain to tell.
#[allow(clippy::cast_precision_loss, clippy::many_single_char_names)] // places in an image
pub fn head(rgb: &[u8], w: usize, h: usize, at: (f32, f32), r: f32) -> Option<f32> {
    if w < 4 * REACH || h < 4 * REACH || rgb.len() < w * h * 3 || r < LEAST_HEAD {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a few pixels
    let cell = ((r / 12.0) as usize).max(3);
    let (cw, ch) = (w / cell, h / cell);
    let mut cells = vec![[0.0f32; 3]; cw * ch];
    for (y, row) in rgb.chunks_exact(w * 3).take(ch * cell).enumerate() {
        for (x, p) in row.as_chunks::<3>().0.iter().take(cw * cell).enumerate() {
            let c = &mut cells[y / cell * cw + x / cell];
            for k in 0..3 {
                c[k] += f32::from(p[k]) / (cell * cell) as f32;
            }
        }
    }
    let place = |i: usize| {
        let middle = |v: usize| (v as f32 + 0.5) * cell as f32;
        (middle(i % cw) - at.0, middle(i / cw) - at.1)
    };
    let away = |i: usize| {
        let (x, y) = place(i);
        x.hypot(y) / r
    };
    let pick = |f: &dyn Fn(usize) -> bool| -> Vec<[f32; 3]> {
        (0..cells.len())
            .filter(|&i| f(i))
            .map(|i| cells[i])
            .collect()
    };
    // Below the head there is mostly the rest of the animal.
    let ring = |i: usize| away(i) > 1.25 && place(i).1 < 0.3 * r;
    let on = Tint::of(&pick(&|i| away(i) < 0.45));
    let mut behind = Tint::of(&pick(&ring));
    if let (Some(a), Some(b)) = (&on, &behind) {
        // Once more without the wings and backs that reach into the ring.
        let clean = Tint::of(&pick(&|i| ring(i) && b.fits(cells[i]) > a.fits(cells[i])));
        behind = clean.or(behind);
    }
    let animal: Vec<bool> = match (&on, &behind) {
        (Some(a), Some(b)) => cells.iter().map(|c| a.fits(*c) > b.fits(*c)).collect(),
        _ => vec![true; cells.len()],
    };
    // Not the cells at its rim: half of them is what is behind.
    let inner = |i: usize| {
        let (x, y) = (i % cw, i / cw);
        animal[i]
            && x > 0
            && y > 0
            && x + 1 < cw
            && y + 1 < ch
            && [i - 1, i + 1, i - cw, i + cw].iter().all(|&j| animal[j])
    };
    let mut mask: Vec<bool> = (0..cells.len())
        .map(|i| away(i) < 1.0 && inner(i))
        .collect();
    let disc = (0..cells.len()).filter(|&i| away(i) < 1.0).count();
    if mask.iter().filter(|m| **m).count() * 6 < disc {
        // It looks like what is behind it: only the middle is surely the head.
        mask = (0..cells.len()).map(|i| away(i) < 0.6).collect();
    }
    let grey = crate::sharpness::grey_from_rgb(&rgb[..w * h * 3]);
    let g = box3(&grey, w, h);
    let edges = edges(&g, w, h);
    let mut sums = Sums::default();
    for y in REACH..(h - REACH).min(ch * cell) {
        for x in REACH..(w - REACH).min(cw * cell) {
            let i = y * w + x;
            if edges[i] > 1.0 && mask[y / cell * cw + x / cell] {
                sums.add(&g, i, w);
            }
        }
    }
    // Movement leaves the edges along it, so the mean alone would forgive it; the softest
    // direction alone is too strict with a plain head.
    let c = sums.clarity(ENOUGH)?;
    let least = c.0.into_iter().fold(1.0, f32::min);
    Some(f32::midpoint(c.mean(), least))
}

/// A 3 × 3 mean, which tempers noise.
fn box3(grey: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut out: Vec<f32> = grey[..w * h].iter().map(|v| f32::from(*v)).collect();
    let mut col = vec![0u16; w];
    for y in 1..h - 1 {
        for (x, c) in col.iter_mut().enumerate() {
            *c = u16::from(grey[(y - 1) * w + x])
                + u16::from(grey[y * w + x])
                + u16::from(grey[(y + 1) * w + x]);
        }
        for x in 1..w - 1 {
            out[y * w + x] = f32::from(col[x - 1] + col[x] + col[x + 1]) / 9.0;
        }
    }
    out
}

/// How steep the image is after a wide smoothing (σ 2), so edges count and grain does not.
#[allow(clippy::many_single_char_names)] // the usual names for image loops
fn edges(g: &[f32], w: usize, h: usize) -> Vec<f32> {
    const R: usize = 6;
    #[allow(clippy::cast_precision_loss)] // up to six
    let mut k: [f32; R + 1] = std::array::from_fn(|i| (-((i * i) as f32) / 8.0).exp());
    let total = k[0] + 2.0 * k[1..].iter().sum::<f32>();
    for v in &mut k {
        *v /= total;
    }
    let mut a = g.to_vec();
    for y in 0..h {
        let row = &g[y * w..(y + 1) * w];
        for x in R..w - R {
            a[y * w + x] = k[0] * row[x]
                + (1..=R)
                    .map(|i| k[i] * (row[x - i] + row[x + i]))
                    .sum::<f32>();
        }
    }
    let mut b = a.clone();
    for y in R..h - R {
        for x in 0..w {
            let i = y * w + x;
            b[i] = k[0] * a[i]
                + (1..=R)
                    .map(|j| k[j] * (a[i - j * w] + a[i + j * w]))
                    .sum::<f32>();
        }
    }
    let mut out = vec![0.0; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let at = |dy: usize, dx: usize| b[(y + dy - 1) * w + x + dx - 1];
            let gx = at(0, 2) + 2.0 * at(1, 2) + at(2, 2) - at(0, 0) - 2.0 * at(1, 0) - at(2, 0);
            let gy = at(2, 0) + 2.0 * at(2, 1) + at(2, 2) - at(0, 0) - 2.0 * at(0, 1) - at(0, 2);
            out[y * w + x] = gx.hypot(gy) / 8.0;
        }
    }
    out
}

/// Grain: the standard deviation of the noise, in grey levels, from the flattest tenth of the
/// image, so feathers and leaves are not taken for it.
#[allow(clippy::many_single_char_names)] // the usual names for image loops
pub fn grain(grey: &[u8], w: usize, h: usize) -> Option<f32> {
    const S: usize = 16;
    if w < 4 * S || h < 4 * S || grey.len() < w * h {
        return None;
    }
    let mut tiles = Vec::new();
    for ty in 0..h / S {
        for tx in 0..w / S {
            let (mut sum, mut n, mut mean) = (0i32, 0i32, 0i32);
            for y in ty * S + 1..(ty + 1) * S - 1 {
                for x in tx * S + 1..(tx + 1) * S - 1 {
                    let p = |dy: usize, dx: usize| i32::from(grey[(y + dy - 1) * w + x + dx - 1]);
                    // Blind to slopes and edges, so only noise is left (Immerkaer, 1996).
                    let v = p(0, 0) - 2 * p(0, 1) + p(0, 2) - 2 * p(1, 0) + 4 * p(1, 1)
                        - 2 * p(1, 2)
                        + p(2, 0)
                        - 2 * p(2, 1)
                        + p(2, 2);
                    sum += v.abs();
                    mean += p(1, 1);
                    n += 1;
                }
            }
            // Black and white hide the noise.
            if (20..235).contains(&(mean / n)) {
                #[allow(clippy::cast_precision_loss)] // small sums
                tiles.push(sum as f32 / n as f32 * 0.208_887);
            }
        }
    }
    if tiles.len() < 40 {
        return None;
    }
    tiles.sort_by(f32::total_cmp);
    Some(tiles[tiles.len() / 20])
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 640;
    const H: usize = 480;
    const ANIMAL: Region = Region {
        x0: 240,
        y0: 160,
        x1: 400,
        y1: 320,
    };

    /// Blocks of random grey: edges in every place, along both axes and, with the blur of a
    /// lens, a little around the corners.
    fn scene() -> Vec<f32> {
        let mut seed = 7u32;
        let cells: Vec<f32> = (0..W / 16 * (H / 16))
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f32::from(u8::try_from(seed >> 24).unwrap_or(0))
            })
            .collect();
        (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                // Slanted, so no direction is special.
                let (u, v) = ((x + y / 2) % W, (y + (W - x) / 2) % H);
                cells[v / 16 * (W / 16) + u / 16]
            })
            .collect()
    }

    fn averaged(img: &[f32], offsets: &[(isize, isize)]) -> Vec<f32> {
        #[allow(clippy::cast_precision_loss)] // a few offsets
        let n = offsets.len() as f32;
        (0..W * H)
            .map(|i| {
                let (x, y) = ((i % W).cast_signed(), (i / W).cast_signed());
                offsets
                    .iter()
                    .map(|(dx, dy)| {
                        let sx = (x + dx).clamp(0, W.cast_signed() - 1).cast_unsigned();
                        let sy = (y + dy).clamp(0, H.cast_signed() - 1).cast_unsigned();
                        img[sy * W + sx]
                    })
                    .sum::<f32>()
                    / n
            })
            .collect()
    }

    fn defocused(img: &[f32]) -> Vec<f32> {
        let disc: Vec<_> = (-6isize..=6)
            .flat_map(|y| (-6isize..=6).map(move |x| (x, y)))
            .filter(|(x, y)| x * x + y * y <= 36)
            .collect();
        averaged(img, &disc)
    }

    fn smeared(img: &[f32]) -> Vec<f32> {
        averaged(img, &(-8..=8).map(|d| (d, 0)).collect::<Vec<_>>())
    }

    fn with_animal(around: &[f32], animal: &[f32]) -> Vec<f32> {
        (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                let inside =
                    (ANIMAL.x0..ANIMAL.x1).contains(&x) && (ANIMAL.y0..ANIMAL.y1).contains(&y);
                if inside { animal[i] } else { around[i] }
            })
            .collect()
    }

    fn verdict(img: &[f32]) -> Verdict {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0–255
        let grey: Vec<u8> = img.iter().map(|v| v.round() as u8).collect();
        look(&grey, W, H, ANIMAL).verdict()
    }

    #[test]
    fn each_fault_is_told_from_the_others() {
        let sharp = scene();
        let (soft, smear) = (defocused(&sharp), smeared(&sharp));
        assert_eq!(verdict(&sharp), Verdict::Sharp);
        assert_eq!(verdict(&with_animal(&sharp, &soft)), Verdict::FocusMiss);
        assert_eq!(verdict(&with_animal(&sharp, &smear)), Verdict::SubjectMoved);
        assert_eq!(verdict(&smear), Verdict::CameraShake);
        assert_eq!(verdict(&soft), Verdict::Soft);
        // A blurred background is no fault.
        assert_eq!(verdict(&with_animal(&soft, &sharp)), Verdict::Sharp);
        assert_eq!(verdict(&vec![120.0; W * H]), Verdict::Unknown);
    }

    #[test]
    fn contrast_does_not_change_the_answer() {
        let faint: Vec<f32> = scene().iter().map(|v| 100.0 + v / 8.0).collect();
        assert_eq!(verdict(&faint), Verdict::Sharp);
        assert_eq!(verdict(&defocused(&faint)), Verdict::Soft);
    }

    #[test]
    fn grain_is_measured_in_the_flat_parts() {
        let mut seed = 3u32;
        let mut noise = || {
            // The sum of twelve uniform numbers, near enough to a normal one of σ 1.
            (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    f32::from(u16::try_from(seed >> 16).unwrap_or(0)) / 65_535.0
                })
                .sum::<f32>()
                - 6.0
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0–255
        let mut of = |sigma: f32| -> Vec<u8> {
            (0..W * H)
                .map(|i| {
                    // Flat on the left, the scene's detail on the right.
                    let base = if i % W < W / 2 {
                        120.0
                    } else {
                        f32::from(u8::from(i / 7 % 3 == 0)) * 90.0 + 60.0
                    };
                    (base + sigma * noise()).clamp(0.0, 255.0) as u8
                })
                .collect()
        };
        let (quiet, loud) = (grain(&of(1.0), W, H), grain(&of(6.0), W, H));
        assert!(quiet.is_some_and(|g| (0.6..1.6).contains(&g)), "{quiet:?}");
        assert!(loud.is_some_and(|g| (4.0..7.0).contains(&g)), "{loud:?}");
        assert_eq!(grain(&[0; 10], 5, 2), None);
    }

    /// On real photos blurred in known ways: `IMAI_BLURRED` holds `<how>/<verdict>/` folders of
    /// PGM files named `<n>_<x0>_<y0>_<x1>_<y1>.pgm` after the animal's box.
    #[test]
    #[ignore = "needs the blurred photos"]
    #[allow(clippy::unwrap_used)] // test
    fn how_often_the_verdict_is_right() {
        let root = std::path::PathBuf::from(std::env::var_os("IMAI_BLURRED").unwrap());
        for how in std::fs::read_dir(root).unwrap().flatten() {
            println!("{}", how.file_name().to_string_lossy());
            for truth in std::fs::read_dir(how.path()).unwrap().flatten() {
                let mut said = std::collections::BTreeMap::<String, usize>::new();
                for f in std::fs::read_dir(truth.path()).unwrap().flatten() {
                    let stem = f.path().file_stem().unwrap().to_string_lossy().into_owned();
                    let v: Vec<usize> = stem.split('_').map(|n| n.parse().unwrap()).collect();
                    let bytes = std::fs::read(f.path()).unwrap();
                    let head = bytes.splitn(4, |b| *b == b'\n').collect::<Vec<_>>();
                    let size: Vec<usize> = std::str::from_utf8(head[1])
                        .unwrap()
                        .split(' ')
                        .map(|n| n.parse().unwrap())
                        .collect();
                    let r = Region {
                        x0: v[1],
                        y0: v[2],
                        x1: v[3],
                        y1: v[4],
                    };
                    let verdict = look(head[3], size[0], size[1], r).verdict();
                    *said.entry(format!("{verdict:?}")).or_default() += 1;
                }
                println!("   {:<14} {said:?}", truth.file_name().to_string_lossy());
            }
        }
    }

    /// A pretend head: slanted blocks of random grey, and a dark eye with a bright rim, blurred by
    /// `soft` pixels.
    fn head(soft: usize) -> Vec<u8> {
        const N: usize = 400;
        let mut seed = 7u32;
        let cells: Vec<u8> = (0..60 * 60)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                u8::try_from(seed >> 24).unwrap_or(0) / 2 + 60
            })
            .collect();
        let at = |x: usize, y: usize| {
            let away = x.abs_diff(200).pow(2) + y.abs_diff(180).pow(2);
            match away {
                0..400 => 15,
                400..625 => 230,
                _ => cells[(x + y / 2) / 11 % 60 * 60 + (y + N - x / 2) / 11 % 60],
            }
        };
        let mut out = vec![0; N * N];
        for y in 0..N {
            for x in 0..N {
                let near = x.abs_diff(200) < 60 && y.abs_diff(180) < 60;
                let r = if near { soft } else { 0 };
                let (mut sum, mut n) = (0u32, 0u32);
                for v in y.saturating_sub(r)..=(y + r).min(N - 1) {
                    for u in x.saturating_sub(r)..=(x + r).min(N - 1) {
                        sum += u32::from(at(u, v));
                        n += 1;
                    }
                }
                out[y * N + x] = u8::try_from(sum / n).unwrap_or(0);
            }
        }
        out
    }

    /// The pretend head on ground of another colour, each blurred by its own.
    fn on_ground(head_soft: usize, ground_soft: usize) -> Vec<u8> {
        let (animal, ground) = (head(head_soft), head(ground_soft));
        let face = |x: usize, y: usize| x.abs_diff(200).pow(2) + y.abs_diff(180).pow(2) < 58 * 58;
        (0..400 * 400)
            .flat_map(|i| {
                let (x, y) = (i % 400, i / 400);
                if face(x, y) {
                    let v = animal[i];
                    [v / 2, v / 3, v / 6]
                } else {
                    // The sharp half of the picture, moved to where the face is not.
                    let v = ground[(y / 2) * 400 + x / 2];
                    [v / 2 + 90, v / 2 + 85, v / 2 + 75]
                }
            })
            .collect()
    }

    #[test]
    fn a_soft_head_on_sharp_ground_is_soft() {
        let of = |a, b| super::head(&on_ground(a, b), 400, 400, (200.0, 180.0), 70.0).unwrap();
        let (sharp, soft) = (of(0, 0), of(6, 0));
        assert!(sharp > HEAD_SHARP, "{sharp}");
        assert!(soft < HEAD_SOFT, "{soft}");
        // What is behind changes next to nothing.
        assert!((of(0, 8) - sharp).abs() < 0.05);
        // Too small to tell.
        assert_eq!(
            super::head(&on_ground(0, 0), 400, 400, (200.0, 180.0), 9.0),
            None
        );
    }

    /// On heads cut out of real photos: `IMAI_HEADS` holds `<sharp|soft>/<name>_<x>_<y>_<r>.ppm`.
    #[test]
    #[ignore = "needs the heads"]
    #[allow(clippy::unwrap_used)] // test
    fn how_clear_real_heads_are() {
        let root = std::path::PathBuf::from(std::env::var_os("IMAI_HEADS").unwrap());
        for truth in ["sharp", "soft"] {
            let mut all: Vec<_> = std::fs::read_dir(root.join(truth))
                .unwrap()
                .flatten()
                .collect();
            all.sort_by_key(std::fs::DirEntry::file_name);
            for f in all {
                let stem = f.path().file_stem().unwrap().to_string_lossy().into_owned();
                let v: Vec<&str> = stem.split('_').collect();
                let n = |i: usize| v[i].parse::<f32>().unwrap();
                let bytes = std::fs::read(f.path()).unwrap();
                let at = bytes.splitn(4, |b| *b == b'\n').collect::<Vec<_>>();
                let size: Vec<usize> = std::str::from_utf8(at[1])
                    .unwrap()
                    .split(' ')
                    .map(|n| n.parse().unwrap())
                    .collect();
                let clear = super::head(at[3], size[0], size[1], (n(1), n(2)), n(3));
                println!("{truth} {} {clear:.3?}", v[0]);
            }
        }
    }

    #[test]
    fn a_soft_eye_in_a_sharp_face_is_told() {
        let of = |soft| eye(&head(soft), 400, (200.0, 180.0), 28.0).unwrap();
        let (sharp, soft) = (of(0), of(4));
        assert!(sharp.eye >= EYE_SHARP, "{sharp:?}");
        assert!(soft.eye < EYE_SHARP - 0.1, "{soft:?}");
        assert!(soft.face.unwrap() - soft.eye > 0.1, "{soft:?}");
        // Too small to tell.
        assert_eq!(eye(&head(0), 400, (200.0, 180.0), 4.0), None);
    }
}
