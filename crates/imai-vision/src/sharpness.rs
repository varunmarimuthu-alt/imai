// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sharpness: how much fine detail a frame holds at the camera's focus point, and in the
//! sharpest part of the whole frame, measured on the screen preview; and scores normalised per
//! camera so they compare within a shoot.

/// A region of an image, in pixels: left, top, right, bottom (exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// Left edge.
    pub x0: usize,
    /// Top edge.
    pub y0: usize,
    /// Right edge (exclusive).
    pub x1: usize,
    /// Bottom edge (exclusive).
    pub y1: usize,
}

/// Where to measure sharpness in an upright image `w` × `h`: the camera's focus area if it
/// recorded one (centre and size as fractions of the image; a point gets a box of 12 % of the
/// shorter side), else the middle 40 %, where the subject usually is. At least 48 pixels a side,
/// kept inside the image.
pub fn focus_region(w: usize, h: usize, focus: Option<(f64, f64, f64, f64)>) -> Region {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // pixel sizes, far below f64's exact range
    {
        let (fw, fh) = (w as f64, h as f64);
        let (cx, cy, rw, rh) = match focus {
            Some((x, y, bw, bh)) => {
                let point = fw.min(fh) * 0.12;
                let rw = if bw > 0.0 {
                    (bw * fw).max(point)
                } else {
                    point
                };
                let rh = if bh > 0.0 {
                    (bh * fh).max(point)
                } else {
                    point
                };
                (x.clamp(0.0, 1.0) * fw, y.clamp(0.0, 1.0) * fh, rw, rh)
            }
            None => (fw / 2.0, fh / 2.0, fw * 0.4, fh * 0.4),
        };
        let (rw, rh) = (rw.max(48.0).min(fw), rh.max(48.0).min(fh));
        let x0 = (cx - rw / 2.0).clamp(0.0, fw - rw) as usize;
        let y0 = (cy - rh / 2.0).clamp(0.0, fh - rh) as usize;
        Region {
            x0,
            y0,
            x1: (x0 + rw as usize).min(w),
            y1: (y0 + rh as usize).min(h),
        }
    }
}

/// Grey (Rec. 709 luma) from RGB, 3 bytes a pixel.
pub fn grey_from_rgb(rgb: &[u8]) -> Vec<u8> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .map(|p| grey(p[0], p[1], p[2]))
        .collect()
}

/// Rec. 709 luma in whole numbers: 54, 183 and 19 of 256, rounded. The GPU overlays use the
/// same sum, so peaking on screen and on the CPU agree pixel for pixel.
#[inline]
pub fn grey(r: u8, g: u8, b: u8) -> u8 {
    let y = (54 * u32::from(r) + 183 * u32::from(g) + 19 * u32::from(b) + 128) >> 8;
    #[allow(clippy::cast_possible_truncation)] // at most 255
    let y = y as u8;
    y
}

/// The two measures Imai can use. Both work on a lightly blurred grey image (a 3 × 3 box,
/// which tempers sensor noise at high ISO).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// The variance of the Laplacian.
    Laplacian,
    /// Tenengrad: the mean squared Sobel gradient.
    Tenengrad,
}

/// The measure Imai uses, chosen by test (`the_chosen_measure_ranks_best_under_noise`): on
/// synthetic detail softened step by step, with sensor-like noise added, Tenengrad kept every
/// step in order in all five scenes, the Laplacian in three.
pub const MEASURE: Measure = Measure::Tenengrad;

/// Sharpness of `region` in an 8-bit grey image (`w` × `h`, row by row) by `m`. Higher is
/// sharper; scales with the square of contrast. 0 for a flat or tiny region.
pub fn measure(grey: &[u8], w: usize, h: usize, region: Region, m: Measure) -> f64 {
    let mut acc = Acc::default();
    if !each_pixel(grey, w, h, region, m, |_, _, v| acc.add(v)) {
        return 0.0;
    }
    acc.value(m)
}

/// The variance of the Laplacian of `region` (kept for comparison and tests).
pub fn laplacian_variance(grey: &[u8], w: usize, h: usize, region: Region) -> f64 {
    measure(grey, w, h, region, Measure::Laplacian)
}

/// Sums for one region.
#[derive(Debug, Clone, Copy, Default)]
struct Acc {
    sum: f64,
    sum2: f64,
    n: f64,
}

impl Acc {
    fn add(&mut self, v: f64) {
        self.sum += v;
        self.sum2 += v * v;
        self.n += 1.0;
    }

    fn value(&self, m: Measure) -> f64 {
        if self.n == 0.0 {
            return 0.0;
        }
        match m {
            // `v` is the Laplacian: its variance.
            Measure::Laplacian => {
                let mean = self.sum / self.n;
                (self.sum2 / self.n - mean * mean).max(0.0)
            }
            // `v` is the squared gradient: its mean.
            Measure::Tenengrad => self.sum / self.n,
        }
    }
}

/// Calls `f(x, y, v)` for each pixel of `region` (less a 2-pixel border of the image) with the
/// measure's per-pixel value on the 3 × 3-blurred image. False if there is nothing to visit.
#[allow(clippy::many_single_char_names)] // w, h, x, y: the usual names for image loops
pub(crate) fn each_pixel(
    grey: &[u8],
    w: usize,
    h: usize,
    region: Region,
    m: Measure,
    mut f: impl FnMut(usize, usize, f64),
) -> bool {
    if w < 5 || h < 5 || grey.len() < w * h {
        return false;
    }
    let x0 = region.x0.max(2);
    let y0 = region.y0.max(2);
    let x1 = region.x1.min(w - 2);
    let y1 = region.y1.min(h - 2);
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    // The 3 × 3 box sums (9 × the mean) for the region plus a one-pixel border, built from
    // running column sums so each pixel costs a few additions.
    let bw = x1 - x0 + 2;
    let bh = y1 - y0 + 2;
    let mut blur = vec![0i32; bw * bh];
    let mut col = vec![0i32; bw + 2];
    for by in 0..bh {
        let y = y0 + by - 1;
        for (i, c) in col.iter_mut().enumerate() {
            let x = x0 + i - 2;
            *c = i32::from(grey[(y - 1) * w + x])
                + i32::from(grey[y * w + x])
                + i32::from(grey[(y + 1) * w + x]);
        }
        let row = &mut blur[by * bw..(by + 1) * bw];
        for (bx, b) in row.iter_mut().enumerate() {
            *b = col[bx] + col[bx + 1] + col[bx + 2];
        }
    }
    for by in 1..bh - 1 {
        let up = &blur[(by - 1) * bw..by * bw];
        let mid = &blur[by * bw..(by + 1) * bw];
        let down = &blur[(by + 1) * bw..(by + 2) * bw];
        for bx in 1..bw - 1 {
            let v = match m {
                Measure::Laplacian => {
                    let lap = up[bx] + down[bx] + mid[bx - 1] + mid[bx + 1] - 4 * mid[bx];
                    f64::from(lap) / 9.0
                }
                Measure::Tenengrad => {
                    let gx = (up[bx + 1] + 2 * mid[bx + 1] + down[bx + 1])
                        - (up[bx - 1] + 2 * mid[bx - 1] + down[bx - 1]);
                    let gy = (down[bx - 1] + 2 * down[bx] + down[bx + 1])
                        - (up[bx - 1] + 2 * up[bx] + up[bx + 1]);
                    // Back to grey levels: the box sums are 9 × and Sobel weighs 4 ×.
                    let (gx, gy) = (f64::from(gx) / 36.0, f64::from(gy) / 36.0);
                    gx * gx + gy * gy
                }
            };
            f(x0 + bx - 1, y0 + by - 1, v);
        }
    }
    true
}

/// A frame's sharpness: at the camera's focus point when it recorded one, and in the sharpest
/// part of the whole frame. Raw measures (see [`MEASURE`]); turn them into scores with
/// [`normalise`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sharpness {
    /// At the focus point; `None` when the camera recorded none.
    pub focus: Option<f64>,
    /// In the sharpest part of the frame: the 90th percentile of an 8 × 8 grid of tiles, so
    /// one bright speck does not count as detail.
    pub frame: f64,
}

impl Sharpness {
    /// What ranks the frame: the focus point first, the whole frame when there is none.
    pub fn key(&self) -> f64 {
        self.focus.unwrap_or(self.frame)
    }
}

/// Tiles across and down for the whole-frame measure.
pub const TILES: usize = 8;

/// Measures a frame: the focus point (see [`focus_region`]) if `focus` is given, and the whole
/// frame by tiles, in one pass over the pixels.
pub fn sharpness(
    grey: &[u8],
    w: usize,
    h: usize,
    focus: Option<(f64, f64, f64, f64)>,
) -> Sharpness {
    let fr = focus.map(|f| focus_region(w, h, Some(f)));
    let (tiles, at) = tenengrad_sums(grey, w, h, fr);
    let mean = |(sum, n): (u64, u64)| {
        #[allow(clippy::cast_precision_loss)] // sums of squared gradients over a preview
        let v = if n == 0 {
            0.0
        } else {
            sum as f64 / n as f64 / 1296.0
        };
        v
    };
    let mut vals: Vec<f64> = tiles.iter().filter(|t| t.1 > 0).map(|&t| mean(t)).collect();
    vals.sort_by(f64::total_cmp);
    let frame = percentile(&vals, 0.9).unwrap_or(0.0);
    Sharpness {
        focus: fr.map(|_| mean(at)),
        frame,
    }
}

/// Tenengrad in whole numbers, in one pass: for each tile of the grid and for the focus
/// region, the sum of squared Sobel gradients of the 3 × 3-box-summed image and the pixel
/// count. The same values as [`measure`] with [`Measure::Tenengrad`] (which divides by 36²),
/// several times faster: no closure or division per pixel.
#[allow(clippy::many_single_char_names)] // w, h, x, y: the usual names for image loops
fn tenengrad_sums(
    grey: &[u8],
    w: usize,
    h: usize,
    fr: Option<Region>,
) -> ([(u64, u64); TILES * TILES], (u64, u64)) {
    let mut tiles = [(0u64, 0u64); TILES * TILES];
    let mut at = (0u64, 0u64);
    if w < 5 || h < 5 || grey.len() < w * h {
        return (tiles, at);
    }
    let (tw, th) = (w.div_ceil(TILES).max(1), h.div_ceil(TILES).max(1));
    let col_tile: Vec<usize> = (0..w).map(|x| (x / tw).min(TILES - 1)).collect();
    // 3 × 3 box sums (at most 9 × 255) for rows and columns 1..n-1.
    let mut b = vec![0u16; w * h];
    let mut col = vec![0u16; w];
    for y in 1..h - 1 {
        let (up, mid, down) = (
            &grey[(y - 1) * w..y * w],
            &grey[y * w..(y + 1) * w],
            &grey[(y + 1) * w..(y + 2) * w],
        );
        for x in 0..w {
            col[x] = u16::from(up[x]) + u16::from(mid[x]) + u16::from(down[x]);
        }
        let row = &mut b[y * w..(y + 1) * w];
        for x in 1..w - 1 {
            row[x] = col[x - 1] + col[x] + col[x + 1];
        }
    }
    let (fx0, fx1, fy0, fy1) = fr.map_or((0, 0, 0, 0), |r| (r.x0, r.x1, r.y0, r.y1));
    for y in 2..h - 2 {
        let tr = (y / th).min(TILES - 1) * TILES;
        let up = &b[(y - 1) * w..y * w];
        let mid = &b[y * w..(y + 1) * w];
        let down = &b[(y + 1) * w..(y + 2) * w];
        let in_focus_row = y >= fy0 && y < fy1;
        for x in 2..w - 2 {
            let p = |v: u16| i32::from(v);
            let gx = (p(up[x + 1]) + 2 * p(mid[x + 1]) + p(down[x + 1]))
                - (p(up[x - 1]) + 2 * p(mid[x - 1]) + p(down[x - 1]));
            let gy = (p(down[x - 1]) + 2 * p(down[x]) + p(down[x + 1]))
                - (p(up[x - 1]) + 2 * p(up[x]) + p(up[x + 1]));
            let g2 = u64::from(gx.unsigned_abs()).pow(2) + u64::from(gy.unsigned_abs()).pow(2);
            let t = &mut tiles[tr + col_tile[x]];
            t.0 += g2;
            t.1 += 1;
            if in_focus_row && x >= fx0 && x < fx1 {
                at.0 += g2;
                at.1 += 1;
            }
        }
    }
    (tiles, at)
}

/// The `p` quantile (0–1) of sorted values, nearest rank.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // a handful of values
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted.get(i.min(sorted.len() - 1)).copied()
}

/// Turns raw measures into 0–100 scores that compare within a shoot: each camera's frames are
/// scored against that camera's own sharp end (the 90th percentile of its measures), since a
/// body's sensor, lens and noise shift every value. The square root makes the score follow
/// contrast, not contrast squared. `frames[i]` is (camera, measure); unknown measures stay
/// `None`. With fewer than [`NORMALISE_MIN`] frames from a camera, its best frame is the
/// reference.
pub fn normalise(frames: &[(&str, Option<f64>)]) -> Vec<Option<u8>> {
    let mut by_camera: std::collections::HashMap<&str, Vec<f64>> = std::collections::HashMap::new();
    for (c, v) in frames {
        if let Some(v) = v {
            by_camera.entry(c).or_default().push(*v);
        }
    }
    let refs: std::collections::HashMap<&str, f64> = by_camera
        .into_iter()
        .map(|(c, mut v)| {
            v.sort_by(f64::total_cmp);
            let r = if v.len() >= NORMALISE_MIN {
                percentile(&v, 0.9)
            } else {
                v.last().copied()
            };
            (c, r.unwrap_or(0.0))
        })
        .collect();
    frames
        .iter()
        .map(|(c, v)| {
            let v = (*v)?;
            let r = refs.get(c).copied().unwrap_or(0.0);
            if r <= 0.0 {
                return Some(0);
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=100
            let s = (100.0 * (v / r).sqrt()).round().clamp(0.0, 100.0) as u8;
            Some(s)
        })
        .collect()
}

/// The fewest measured frames from one camera for its 90th percentile to be the reference.
pub const NORMALISE_MIN: usize = 10;
