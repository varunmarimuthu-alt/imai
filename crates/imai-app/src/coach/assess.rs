// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Measuring photos for the coach, on a worker thread. Photos are only read.

use std::path::PathBuf;

use imai_id::detector::Finder;
use imai_id::image::{Box4, Filter, Rgb, crop, resize, square_around};
use imai_raw::{Histogram, RawFile, ReadMode, RgbImage};
use imai_vision::clarity::{self, Verdict, WORK_PX};
use imai_vision::sharpness::Region;

use super::report::Assessed;
use crate::decoder::CardBytes;

/// One photo to measure.
#[derive(Debug, Clone)]
pub struct Job {
    /// Its id ([`crate::session::photo_id`]).
    pub id: String,
    /// Its file.
    pub path: PathBuf,
    /// The camera's focus point, as fractions of the frame.
    pub focus: Option<(f64, f64)>,
    /// Read the RAW data too, for the highlights: slower, so only for some.
    pub raw: bool,
}

/// Around the focus point when no animal was found, as a fraction of the short side.
const WITHOUT_ANIMAL: f64 = 0.25;

fn rgb(img: RgbImage) -> Rgb {
    Rgb {
        width: img.width as usize,
        height: img.height as usize,
        pixels: img.pixels,
    }
}

fn open(bytes: &CardBytes, mode: ReadMode, job: &Job) -> Option<RawFile> {
    bytes.open(&job.path, mode).ok()
}

/// Measures one photo. `None` if it cannot be read.
pub fn assess(
    bytes: &CardBytes,
    mode: ReadMode,
    job: &Job,
    finder: Option<&mut Finder>,
) -> Option<Assessed> {
    let file = open(bytes, mode, job)?;
    let img = rgb(file.decode_preview(Some((WORK_PX, WORK_PX))).ok()?);
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 {
        return None;
    }
    let animal = finder.and_then(|f| f.find(&img, job.focus).ok().flatten());
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (fw, fh) = (w as f64, h as f64);
    let around_focus = || {
        let half = fw.min(fh) * WITHOUT_ANIMAL / 2.0;
        let (x, y) = job.focus?;
        Some((x * fw - half, y * fh - half, x * fw + half, y * fh + half))
    };
    let grey = imai_vision::grey_from_rgb(&img.pixels);
    let verdict = animal.or_else(around_focus).map_or(Verdict::Unknown, |b| {
        clarity::look(&grey, w, h, region(b, w, h)).verdict()
    });
    #[allow(clippy::cast_possible_truncation)] // fractions
    let share = |v: f64, of: f64| (v / of).clamp(0.0, 1.0) as f32;
    let room = if job.raw {
        file.histogram().ok().map(|h| (headroom(&h), h.is_raw()))
    } else {
        None
    };
    Some(Assessed {
        verdict,
        animal: animal.map(|b| {
            [
                share(b.0, fw),
                share(b.1, fh),
                share(b.2, fw),
                share(b.3, fh),
            ]
        }),
        grain: clarity::grain(&grey, w, h),
        room,
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to the image
fn region(b: Box4, w: usize, h: usize) -> Region {
    let at = |v: f64, most: usize| (v.max(0.0) as usize).min(most);
    Region {
        x0: at(b.0, w),
        y0: at(b.1, h),
        x1: at(b.2, w),
        y1: at(b.3, h),
    }
}

/// Stops between the brightest thousandth of the photo and white, in the channel nearest to it.
pub fn headroom(h: &Histogram) -> f32 {
    let top = [&h.red, &h.green, &h.blue]
        .into_iter()
        .filter_map(|c| {
            let total: u64 = c.iter().sum();
            let mut above = 0;
            c.iter().rposition(|n| {
                above += n;
                above * 1000 >= total && total > 0
            })
        })
        .max()
        .unwrap_or(255);
    if top >= 254 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)] // up to 255
    let level = (top as f32 + 0.5) / 255.0;
    // RAW values are linear; a JPEG's are bent by its tone curve, roughly this much.
    let linear = if h.is_raw() { level } else { level.powf(2.2) };
    -linear.log2()
}

/// The animal (or what is around the focus point) with a little room, to show in a lesson.
pub fn example(
    bytes: &CardBytes,
    mode: ReadMode,
    job: &Job,
    animal: Option<[f32; 4]>,
    px: usize,
) -> Option<Rgb> {
    let img = rgb(open(bytes, mode, job)?
        .decode_preview(Some((WORK_PX, WORK_PX)))
        .ok()?);
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (w, h) = (img.width as f64, img.height as f64);
    let b = match (animal, job.focus) {
        (Some([x0, y0, x1, y1]), _) => (
            f64::from(x0) * w,
            f64::from(y0) * h,
            f64::from(x1) * w,
            f64::from(y1) * h,
        ),
        (None, Some((x, y))) => {
            let half = w.min(h) * WITHOUT_ANIMAL / 2.0;
            (x * w - half, y * h - half, x * w + half, y * h + half)
        }
        (None, None) => (0.0, 0.0, w, h),
    };
    // Never enlarged: enlarging would make a sharp photo look soft.
    let cut = crop(
        &img,
        square_around(b, img.width, img.height, 0.15, px_side(px)),
    );
    Some(if cut.width > px {
        resize(&cut, px, px * cut.height / cut.width, Filter::Bilinear)
    } else {
        cut
    })
}

#[allow(clippy::cast_precision_loss)] // a few hundred
fn px_side(px: usize) -> f64 {
    px as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use imai_raw::HistogramSource;

    #[test]
    fn room_is_counted_in_stops_from_the_channel_nearest_to_white() {
        let one = |bin: usize| {
            let mut v = vec![0u64; 256];
            v[10] = 100_000;
            v[bin] = 1_000;
            // A few hot pixels do not count.
            v[255] += 5;
            v
        };
        let of = |r: usize, source: HistogramSource| Histogram {
            source,
            red: one(r),
            green: one(20),
            blue: one(30),
            clipped: [0.0; 3],
        };
        let raw = headroom(&of(63, HistogramSource::Raw));
        assert!((raw - 2.0).abs() < 0.02, "{raw}");
        let jpeg = headroom(&of(
            186,
            HistogramSource::EmbeddedJpeg {
                reason: String::new(),
            },
        ));
        assert!((jpeg - 1.0).abs() < 0.02, "{jpeg}");
        assert!(headroom(&of(255, HistogramSource::Raw)).abs() < f32::EPSILON);
    }
}
