// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Image analysis for culling: sharpness around the focus point and burst grouping (focus
//! peaking and more come in later parts). Pure functions on pixels and times; all of it runs
//! off the UI thread.

#![forbid(unsafe_code)]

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

/// Sharpness of `region` in an 8-bit grey image (`w` × `h`, row by row): the variance of the
/// Laplacian after a light 3 × 3 blur, which tempers sensor noise at high ISO. Higher is
/// sharper; comparable between frames of one burst (same size and subject), roughly so
/// between photos.
#[allow(clippy::many_single_char_names)] // w, h, x, y, n: the usual names for image loops
pub fn laplacian_variance(grey: &[u8], w: usize, h: usize, region: Region) -> f64 {
    if w < 5 || h < 5 || grey.len() < w * h {
        return 0.0;
    }
    let x0 = region.x0.max(2);
    let y0 = region.y0.max(2);
    let x1 = region.x1.min(w - 2);
    let y1 = region.y1.min(h - 2);
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    // The 3 × 3 box blur, computed for the region plus a one-pixel border.
    let bw = x1 - x0 + 2;
    let bh = y1 - y0 + 2;
    let mut blur = vec![0i32; bw * bh];
    for by in 0..bh {
        let y = y0 + by - 1;
        for bx in 0..bw {
            let x = x0 + bx - 1;
            let mut s = 0i32;
            for dy in 0..3 {
                let row = (y + dy - 1) * w;
                for dx in 0..3 {
                    s += i32::from(grey[row + x + dx - 1]);
                }
            }
            blur[by * bw + bx] = s;
        }
    }
    let (mut sum, mut sum2, mut n) = (0f64, 0f64, 0f64);
    for by in 1..bh - 1 {
        for bx in 1..bw - 1 {
            let c = blur[by * bw + bx];
            let lap = blur[(by - 1) * bw + bx]
                + blur[(by + 1) * bw + bx]
                + blur[by * bw + bx - 1]
                + blur[by * bw + bx + 1]
                - 4 * c;
            // The box sum is 9 × the mean; scale back to grey levels.
            let v = f64::from(lap) / 9.0;
            sum += v;
            sum2 += v * v;
            n += 1.0;
        }
    }
    if n == 0.0 {
        return 0.0;
    }
    let mean = sum / n;
    (sum2 / n - mean * mean).max(0.0)
}

/// A 0–100 score from [`laplacian_variance`], for display: about 15 for a soft frame, 60 for a
/// sharp one at preview size, approaching 100 for very crisp detail.
pub fn score(variance: f64) -> u8 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=100
    let s = (100.0 * (1.0 - (-variance / 60.0).exp()))
        .round()
        .clamp(0.0, 100.0) as u8;
    s
}

/// Grey (Rec. 709 luma) from RGB, 3 bytes a pixel.
pub fn grey_from_rgb(rgb: &[u8]) -> Vec<u8> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .map(|p| {
            let y = 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=255
            let y = y.round().clamp(0.0, 255.0) as u8;
            y
        })
        .collect()
}

/// The longest gap between two frames of one burst, in seconds. Wildlife bursts run at 5 to
/// 120 frames a second; a second's pause starts a new burst.
pub const BURST_GAP_SECONDS: f64 = 1.0;

/// Groups photos (in capture order) into bursts: frames from the same camera taken within
/// `max_gap` seconds of the previous one. `shots[i]` is (camera, capture time in seconds) or
/// `None` when unknown. Returns each photo's burst number, or `None` for a photo on its own;
/// bursts are numbered from 0 in order and have at least two frames.
pub fn group_bursts(shots: &[Option<(String, f64)>], max_gap: f64) -> Vec<Option<usize>> {
    let mut out = vec![None; shots.len()];
    let mut next = 0usize;
    let mut i = 0;
    while i < shots.len() {
        let mut j = i;
        while j + 1 < shots.len() {
            match (&shots[j], &shots[j + 1]) {
                (Some((ca, ta)), Some((cb, tb))) if ca == cb && (tb - ta).abs() <= max_gap => {
                    j += 1;
                }
                _ => break,
            }
        }
        if j > i {
            for o in &mut out[i..=j] {
                *o = Some(next);
            }
            next += 1;
        }
        i = j + 1;
    }
    out
}

/// Seconds since 1970-01-01 for a civil date and time (no time zone applied).
pub fn seconds(year: i64, month: u32, day: u32, hms: (u32, u32, u32), nanos: u32) -> f64 {
    // Howard Hinnant's days-from-civil.
    let (y, m) = if month <= 2 {
        (year - 1, i64::from(month) + 9)
    } else {
        (year, i64::from(month) - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + i64::from(hms.0) * 3600 + i64::from(hms.1) * 60 + i64::from(hms.2);
    #[allow(clippy::cast_precision_loss)] // seconds since 1970 fit f64 exactly
    let s = secs as f64 + f64::from(nanos) / 1e9;
    s
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::unwrap_used)] // exact values chosen to be exact
mod tests {
    use super::*;

    fn image(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect()
    }

    #[test]
    fn sharp_beats_blurred_and_flat_is_zero() {
        let (w, h) = (200, 150);
        let sharp = image(w, h, |x, y| if (x / 4 + y / 4) % 2 == 0 { 30 } else { 220 });
        // The same pattern, softened with a wide box blur.
        let mut soft = sharp.clone();
        for _ in 0..4 {
            let src = soft.clone();
            for y in 2..h - 2 {
                for x in 2..w - 2 {
                    let mut s = 0u32;
                    for dy in 0..5 {
                        for dx in 0..5 {
                            s += u32::from(src[(y + dy - 2) * w + x + dx - 2]);
                        }
                    }
                    soft[y * w + x] = u8::try_from(s / 25).unwrap();
                }
            }
        }
        let r = focus_region(w, h, None);
        let (vs, vb) = (
            laplacian_variance(&sharp, w, h, r),
            laplacian_variance(&soft, w, h, r),
        );
        assert!(vs > 4.0 * vb, "{vs} vs {vb}");
        assert!(score(vs) > score(vb));
        assert_eq!(laplacian_variance(&vec![128; w * h], w, h, r), 0.0);
        assert_eq!(laplacian_variance(&[], 0, 0, r), 0.0);
    }

    #[test]
    fn the_region_follows_the_focus_point_and_stays_inside() {
        let r = focus_region(1000, 600, Some((0.75, 0.25, 0.0, 0.0)));
        assert!(
            r.x0 < 750 && r.x1 > 750 && r.y0 < 150 && r.y1 > 150,
            "{r:?}"
        );
        let edge = focus_region(1000, 600, Some((1.0, 1.0, 0.0, 0.0)));
        assert!(edge.x1 <= 1000 && edge.y1 <= 600 && edge.x1 > edge.x0);
        let mid = focus_region(1000, 600, None);
        assert_eq!((mid.x0, mid.x1), (300, 700));
        let tiny = focus_region(30, 20, Some((0.5, 0.5, 0.0, 0.0)));
        assert!(tiny.x1 <= 30 && tiny.y1 <= 20);
    }

    #[test]
    fn bursts_are_frames_of_one_camera_close_in_time() {
        let z8 = |t: f64| Some(("Z 8".to_owned(), t));
        let shots = vec![
            z8(0.0),
            z8(0.05),
            z8(0.10),
            z8(5.0),                        // alone
            Some(("Z 9".to_owned(), 5.05)), // another camera
            z8(9.0),
            z8(9.5),
            None,
        ];
        assert_eq!(
            group_bursts(&shots, BURST_GAP_SECONDS),
            vec![
                Some(0),
                Some(0),
                Some(0),
                None,
                None,
                Some(1),
                Some(1),
                None
            ]
        );
        assert_eq!(seconds(1970, 1, 1, (0, 0, 1), 500_000_000), 1.5);
        assert_eq!(seconds(2026, 12, 1, (0, 0, 0), 0), 1_796_083_200.0);
    }
}
