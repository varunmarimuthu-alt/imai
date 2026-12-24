// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pixels in, model inputs out: crops, the detector's letterbox and the encoder's CLIP input.
//!
//! The resizing follows Pillow's own resampling (separable convolution with an antialiasing
//! support, 22-bit fixed-point weights, the horizontal pass first, rounded to bytes between
//! passes), so the models see the same numbers as they did in Imai 1.x and in the pack build.
//! Rounding follows Python's (`round` is half to even).

/// An upright 8-bit RGB image, row by row, 3 bytes a pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// `width * height * 3` bytes.
    pub pixels: Vec<u8>,
}

/// A box in an image's pixels: left, top, right, bottom.
pub type Box4 = (f64, f64, f64, f64);

impl Rgb {
    /// An image from its pixels; `None` if the length does not match.
    pub fn new(width: usize, height: usize, pixels: Vec<u8>) -> Option<Self> {
        (width.checked_mul(height)?.checked_mul(3)? == pixels.len()).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    /// A plain image of one colour (tests).
    pub fn filled(width: usize, height: usize, rgb: [u8; 3]) -> Self {
        Self {
            width,
            height,
            pixels: rgb.repeat(width * height),
        }
    }

    /// The pixels inside `[x0, x1) × [y0, y1)` (clamped to the image, at least one pixel).
    #[must_use]
    pub fn sub(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Self {
        let x0 = x0.min(self.width.saturating_sub(1));
        let y0 = y0.min(self.height.saturating_sub(1));
        let x1 = x1.clamp(x0 + 1, self.width.max(x0 + 1));
        let y1 = y1.clamp(y0 + 1, self.height.max(y0 + 1));
        let w = x1 - x0;
        let mut pixels = Vec::with_capacity(w * (y1 - y0) * 3);
        for y in y0..y1 {
            let row = (y * self.width + x0) * 3;
            pixels.extend_from_slice(&self.pixels[row..row + w * 3]);
        }
        Self {
            width: w,
            height: y1 - y0,
            pixels,
        }
    }

    /// Mirrored left to right.
    #[must_use]
    pub fn flipped(&self) -> Self {
        let mut pixels = Vec::with_capacity(self.pixels.len());
        for y in 0..self.height {
            let row = &self.pixels[y * self.width * 3..(y + 1) * self.width * 3];
            for x in (0..self.width).rev() {
                pixels.extend_from_slice(&row[x * 3..x * 3 + 3]);
            }
        }
        Self {
            width: self.width,
            height: self.height,
            pixels,
        }
    }
}

/// Python's `round`: to the nearest integer, halves to even.
#[allow(clippy::cast_possible_truncation)] // image coordinates
pub fn py_round(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// `int(round(v))` clamped to `0..=max`.
fn round_to(v: f64, max: usize) -> usize {
    usize::try_from(py_round(v).max(0)).unwrap_or(0).min(max)
}

/// Pillow's resampling filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// `Image.Resampling.BILINEAR`.
    Bilinear,
    /// `Image.Resampling.BICUBIC` (a = −0.5).
    Bicubic,
}

impl Filter {
    fn support(self) -> f64 {
        match self {
            Self::Bilinear => 1.0,
            Self::Bicubic => 2.0,
        }
    }

    fn weight(self, x: f64) -> f64 {
        let x = x.abs();
        match self {
            Self::Bilinear => {
                if x < 1.0 {
                    1.0 - x
                } else {
                    0.0
                }
            }
            Self::Bicubic => {
                const A: f64 = -0.5;
                if x < 1.0 {
                    ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0
                } else if x < 2.0 {
                    (((x - 5.0) * x + 8.0) * x - 4.0) * A
                } else {
                    0.0
                }
            }
        }
    }
}

/// Pillow's fixed-point precision for 8-bit images.
const PRECISION_BITS: u32 = 32 - 8 - 2;

/// Per output pixel: the first input pixel, the weights.
struct Coeffs {
    bounds: Vec<(usize, usize)>,
    ksize: usize,
    kk: Vec<i32>,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // Pillow's own arithmetic, on image sizes (far below 2^52)
fn coeffs(in_size: usize, out_size: usize, filter: Filter) -> Coeffs {
    let scale = in_size as f64 / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = filter.support() * filterscale;
    let ksize = (support.ceil() as usize) * 2 + 1;
    let mut kk = vec![0i32; out_size * ksize];
    let mut bounds = Vec::with_capacity(out_size);
    let mut pre = vec![0f64; ksize];
    for xx in 0..out_size {
        let center = (xx as f64 + 0.5) * scale;
        let ss = 1.0 / filterscale;
        let xmin = ((center - support + 0.5) as i64).max(0) as usize;
        let xmax = ((center + support + 0.5) as i64).min(in_size as i64) as usize;
        let n = xmax.saturating_sub(xmin);
        let mut ww = 0.0;
        for (x, p) in pre.iter_mut().enumerate().take(n) {
            let w = filter.weight((x as f64 + xmin as f64 - center + 0.5) * ss);
            *p = w;
            ww += w;
        }
        for (x, p) in pre.iter().enumerate().take(n) {
            let w = if ww == 0.0 { *p } else { p / ww };
            let f = w * f64::from(1u32 << PRECISION_BITS);
            kk[xx * ksize + x] = if w < 0.0 {
                (-0.5 + f) as i32
            } else {
                (0.5 + f) as i32
            };
        }
        bounds.push((xmin, n));
    }
    Coeffs { bounds, ksize, kk }
}

fn clip8(v: i32) -> u8 {
    let v = v >> PRECISION_BITS;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
    let v = v.clamp(0, 255) as u8;
    v
}

/// Pillow's `Image.resize((w, h), filter)`.
pub fn resize(img: &Rgb, w: usize, h: usize, filter: Filter) -> Rgb {
    if (w, h) == (img.width, img.height) || w == 0 || h == 0 {
        return img.clone();
    }
    let round = 1i32 << (PRECISION_BITS - 1);
    // Horizontal first (only the rows the vertical pass needs), then vertical.
    let cv = coeffs(img.height, h, filter);
    let (ybox_first, ybox_last) = if img.height == h {
        (0, img.height)
    } else {
        let first = cv.bounds[0].0;
        let last = cv.bounds[h - 1].0 + cv.bounds[h - 1].1;
        (first, last)
    };
    let mut tmp = if img.width == w {
        img.sub(0, ybox_first, img.width, ybox_last)
    } else {
        let ch = coeffs(img.width, w, filter);
        let rows = ybox_last - ybox_first;
        let mut out = vec![0u8; w * rows * 3];
        for y in 0..rows {
            let src =
                &img.pixels[(y + ybox_first) * img.width * 3..(y + ybox_first + 1) * img.width * 3];
            for (xx, &(xmin, n)) in ch.bounds.iter().enumerate() {
                let k = &ch.kk[xx * ch.ksize..xx * ch.ksize + n];
                for c in 0..3 {
                    let mut ss = round;
                    for (x, &kx) in k.iter().enumerate() {
                        ss += i32::from(src[(xmin + x) * 3 + c]) * kx;
                    }
                    out[(y * w + xx) * 3 + c] = clip8(ss);
                }
            }
        }
        Rgb {
            width: w,
            height: rows,
            pixels: out,
        }
    };
    if img.height == h {
        return tmp;
    }
    let mut out = vec![0u8; w * h * 3];
    for (yy, &(ymin, n)) in cv.bounds.iter().enumerate() {
        let k = &cv.kk[yy * cv.ksize..yy * cv.ksize + n];
        let ymin = ymin - ybox_first;
        for xx in 0..w {
            for c in 0..3 {
                let mut ss = round;
                for (y, &ky) in k.iter().enumerate() {
                    ss += i32::from(tmp.pixels[((ymin + y) * w + xx) * 3 + c]) * ky;
                }
                out[(yy * w + xx) * 3 + c] = clip8(ss);
            }
        }
    }
    tmp.pixels = out;
    tmp.height = h;
    tmp
}

/// A square crop around `b`, grown by `pad` (a fraction of its size) on each side, at least
/// `min_side` and at most the image's short side, moved (not squashed) to stay inside.
pub fn square_around(b: Box4, w: usize, h: usize, pad: f64, min_side: f64) -> Box4 {
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (wf, hf) = (w as f64, h as f64);
    let (cx, cy) = (f64::midpoint(b.0, b.2), f64::midpoint(b.1, b.3));
    let side = ((b.2 - b.0).max(b.3 - b.1) * (1.0 + 2.0 * pad))
        .max(min_side)
        .min(wf.min(hf));
    let x1 = (cx - side / 2.0).max(0.0).min(wf - side);
    let y1 = (cy - side / 2.0).max(0.0).min(hf - side);
    (x1, y1, x1 + side, y1 + side)
}

/// The pixels in `b` (rounded as Python's `int(round(v))`, at least one pixel).
pub fn crop(img: &Rgb, b: Box4) -> Rgb {
    let (w, h) = (img.width, img.height);
    let x1 = round_to(b.0, w.saturating_sub(1));
    let y1 = round_to(b.1, h.saturating_sub(1));
    let x2 = round_to(b.2, w).max(x1 + 1);
    let y2 = round_to(b.3, h).max(y1 + 1);
    img.sub(x1, y1, x2, y2)
}

/// The detector's input: fitted into `size` × `size` with grey padding (`pad`), as float
/// 0..1, NCHW, channels in `bgr` order if asked. Returns (input, scale, (pad x, pad y)).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // image sizes
pub fn letterbox(img: &Rgb, size: usize, pad: u8, bgr: bool) -> (Vec<f32>, f64, (f64, f64)) {
    let scale = size as f64 / img.width.max(img.height) as f64;
    let nw = (py_round(img.width as f64 * scale).max(1) as usize).min(size);
    let nh = (py_round(img.height as f64 * scale).max(1) as usize).min(size);
    let r = resize(img, nw, nh, Filter::Bilinear);
    let (px, py) = ((size - nw) / 2, (size - nh) / 2);
    let plane = size * size;
    let mut x = vec![f32::from(pad) / 255.0; plane * 3];
    for y in 0..nh {
        for xx in 0..nw {
            let i = (y * nw + xx) * 3;
            let o = (py + y) * size + px + xx;
            for c in 0..3 {
                let ch = if bgr { 2 - c } else { c };
                x[ch * plane + o] = f32::from(r.pixels[i + c]) / 255.0;
            }
        }
    }
    (x, scale, (px as f64, py as f64))
}

/// CLIP's input for a batch of crops: the short side resized to `size` (bicubic), the centre
/// cropped, normalised by `mean` and `std`; NCHW, float.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // image sizes
pub fn clip_input(crops: &[Rgb], size: usize, mean: [f32; 3], std: [f32; 3]) -> Vec<f32> {
    let plane = size * size;
    let mut out = Vec::with_capacity(crops.len() * plane * 3);
    for c in crops {
        let k = size as f64 / c.width.min(c.height) as f64;
        let rw = (py_round(c.width as f64 * k).max(0) as usize).max(size);
        let rh = (py_round(c.height as f64 * k).max(0) as usize).max(size);
        let r = resize(c, rw, rh, Filter::Bicubic);
        let (left, top) = ((rw - size) / 2, (rh - size) / 2);
        for ch in 0..3 {
            for y in 0..size {
                for x in 0..size {
                    let v = f32::from(r.pixels[((top + y) * rw + left + x) * 3 + ch]) / 255.0;
                    out.push((v - mean[ch]) / std[ch]);
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    fn gradient(w: usize, h: usize) -> Rgb {
        let mut p = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                #[allow(clippy::cast_possible_truncation)]
                p.extend_from_slice(&[
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    ((x + y) % 256) as u8,
                ]);
            }
        }
        Rgb::new(w, h, p).unwrap()
    }

    #[test]
    fn python_rounding_is_half_to_even() {
        assert_eq!(
            [py_round(0.5), py_round(1.5), py_round(2.5), py_round(-0.5)],
            [0, 2, 2, 0]
        );
    }

    #[test]
    fn resizing_keeps_a_flat_colour_and_the_size_asked() {
        let img = Rgb::filled(37, 23, [10, 200, 77]);
        for f in [Filter::Bilinear, Filter::Bicubic] {
            for (w, h) in [(11, 7), (80, 51), (37, 5), (3, 23)] {
                let r = resize(&img, w, h, f);
                assert_eq!((r.width, r.height, r.pixels.len()), (w, h, w * h * 3));
                assert!(
                    r.pixels.chunks(3).all(|p| p == [10, 200, 77]),
                    "{f:?} {w}×{h}"
                );
            }
        }
    }

    #[test]
    fn crops_and_squares_stay_inside() {
        let img = gradient(100, 60);
        let s = square_around((90.0, 50.0, 99.0, 59.0), 100, 60, 0.2, 64.0);
        assert!(
            s.0 >= 0.0 && s.1 >= 0.0 && s.2 <= 100.0 && s.3 <= 60.0,
            "{s:?}"
        );
        assert!((s.2 - s.0 - 60.0).abs() < 1e-9);
        let c = crop(&img, s);
        assert_eq!((c.width, c.height), (60, 60));
        let f = c.flipped();
        assert_eq!(f.pixels[0..3], c.pixels[(59) * 3..60 * 3]);
    }

    #[test]
    fn inputs_have_the_shapes_the_models_take() {
        let img = gradient(300, 200);
        let (x, scale, (px, py)) = letterbox(&img, 64, 114, false);
        assert_eq!(x.len(), 3 * 64 * 64);
        assert!((scale - 64.0 / 300.0).abs() < 1e-12);
        assert_eq!((px, py), (0.0, 10.0));
        assert!((x[0] - 114.0 / 255.0).abs() < 1e-6, "padding on top");
        let c = clip_input(&[img.clone(), img], 32, [0.0; 3], [1.0; 3]);
        assert_eq!(c.len(), 2 * 3 * 32 * 32);
    }
}
