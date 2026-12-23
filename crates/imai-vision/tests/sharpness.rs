// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sharpness on synthetic frames: detail softened step by step, with and without sensor-like
//! noise, proves the ranking and chose the measure.

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::float_cmp
)] // tests: image names, exact values chosen to be exact

use imai_vision::{Measure, Region, focus_region, measure, normalise, rank, sharpness};

/// A small, fixed pseudo-random generator, so the fixtures never change.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from(self.0 >> 33).unwrap()
    }
    /// Roughly normal noise, mean 0, standard deviation about `sd`.
    fn noise(&mut self, sd: f64) -> f64 {
        let s: f64 = (0..12)
            .map(|_| f64::from(self.next() % 10_000) / 10_000.0)
            .sum();
        (s - 6.0) * sd
    }
}

/// Feather-like detail: many thin strokes and dots of varied contrast on a mid background.
fn detail(w: usize, h: usize, seed: u64) -> Vec<f64> {
    let mut r = Lcg(seed);
    let mut img = vec![110.0; w * h];
    for _ in 0..(w * h / 40) {
        let (x, y) = (r.next() as usize % w, r.next() as usize % h);
        let len = 3 + r.next() as usize % 12;
        let v = 40.0 + f64::from(r.next() % 180);
        let horizontal = r.next().is_multiple_of(2);
        for k in 0..len {
            let (xx, yy) = if horizontal { (x + k, y) } else { (x, y + k) };
            if xx < w && yy < h {
                img[yy * w + xx] = v;
            }
        }
    }
    img
}

/// A box blur of radius `r`, `passes` times (close to a Gaussian after three).
fn blur(img: &[f64], w: usize, h: usize, r: usize, passes: usize) -> Vec<f64> {
    let mut a = img.to_vec();
    for _ in 0..passes {
        let mut b = a.clone();
        for y in 0..h {
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(r), (x + r).min(w - 1));
                b[y * w + x] = (x0..=x1).map(|i| a[y * w + i]).sum::<f64>() / (x1 - x0 + 1) as f64;
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (y0, y1) = (y.saturating_sub(r), (y + r).min(h - 1));
                a[y * w + x] = (y0..=y1).map(|i| b[i * w + x]).sum::<f64>() / (y1 - y0 + 1) as f64;
            }
        }
    }
    a
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=255
fn to_u8(img: &[f64], noise: f64, seed: u64) -> Vec<u8> {
    let mut r = Lcg(seed);
    img.iter()
        .map(|v| (v + r.noise(noise)).round().clamp(0.0, 255.0) as u8)
        .collect()
}

const W: usize = 320;
const H: usize = 220;

/// The same scene at blur 0 (sharp), 1, 2, 3 and 4.
fn steps(noise: f64, seed: u64) -> Vec<Vec<u8>> {
    let base = detail(W, H, seed);
    (0..5)
        .map(|k| {
            let img = if k == 0 {
                base.clone()
            } else {
                blur(&base, W, H, k, 3)
            };
            to_u8(&img, noise, seed + 1 + k as u64)
        })
        .collect()
}

fn whole() -> Region {
    Region {
        x0: 0,
        y0: 0,
        x1: W,
        y1: H,
    }
}

#[test]
fn both_measures_keep_the_steps_in_order_without_noise() {
    for m in [Measure::Laplacian, Measure::Tenengrad] {
        let v: Vec<f64> = steps(0.0, 7)
            .iter()
            .map(|i| measure(i, W, H, whole(), m))
            .collect();
        assert!(v.windows(2).all(|p| p[0] > p[1]), "{m:?}: {v:?}");
    }
}

/// The test that chose [`imai_vision::MEASURE`]: with high-ISO-like noise (standard deviation
/// 6 grey levels) over five scenes, the chosen measure keeps the sharp frame and the first
/// softened one in order every time, and keeps all five steps in order more often than the
/// other (separation of sharp from slightly soft breaks a tie). Measured: Tenengrad kept all
/// five scenes in order, the Laplacian three; the Laplacian separates more, but noise makes it
/// swap neighbouring steps, which is what ranking frames of one moment cannot afford.
#[test]
fn the_chosen_measure_ranks_best_under_noise() {
    let mut ordered = [0usize; 2];
    let mut separation = [0f64; 2];
    let mut first_step_kept = [true; 2];
    for seed in [11, 23, 37, 41, 59] {
        let frames = steps(6.0, seed);
        for (mi, m) in [Measure::Laplacian, Measure::Tenengrad]
            .into_iter()
            .enumerate()
        {
            let v: Vec<f64> = frames
                .iter()
                .map(|i| measure(i, W, H, whole(), m))
                .collect();
            if v.windows(2).all(|p| p[0] > p[1]) {
                ordered[mi] += 1;
            }
            first_step_kept[mi] &= v[0] > v[1];
            separation[mi] += v[0] / v[1];
        }
    }
    let chosen = match imai_vision::MEASURE {
        Measure::Laplacian => 0,
        Measure::Tenengrad => 1,
    };
    let other = 1 - chosen;
    eprintln!("ordered {ordered:?}, separation {separation:?}");
    assert!(first_step_kept[chosen]);
    // Keeping frames in order is what ranking needs; separation only breaks a tie.
    assert!(
        ordered[chosen] > ordered[other]
            || (ordered[chosen] == ordered[other] && separation[chosen] > separation[other]),
        "ordered {ordered:?}, separation {separation:?}"
    );
}

#[test]
fn shuffled_frames_rank_back_sharpest_to_softest() {
    let frames = steps(4.0, 101);
    // Capture order 3, 0, 4, 1, 2 (blur levels): ranking must give 0, 1, 2, 3, 4.
    let order = [3usize, 0, 4, 1, 2];
    let keys: Vec<Option<f64>> = order
        .iter()
        .map(|&k| Some(sharpness(&frames[k], W, H, None).key()))
        .collect();
    let ranked: Vec<usize> = rank(&keys).into_iter().map(|i| order[i]).collect();
    assert_eq!(ranked, vec![0, 1, 2, 3, 4]);
}

#[test]
fn the_focus_point_is_measured_where_the_camera_focused() {
    // Sharp detail on the left half, the right half softened: focusing left scores higher.
    let base = detail(W, H, 5);
    let soft = blur(&base, W, H, 3, 3);
    let mixed: Vec<f64> = (0..W * H)
        .map(|i| if i % W < W / 2 { base[i] } else { soft[i] })
        .collect();
    let img = to_u8(&mixed, 2.0, 9);
    let left = sharpness(&img, W, H, Some((0.25, 0.5, 0.2, 0.2)));
    let right = sharpness(&img, W, H, Some((0.75, 0.5, 0.2, 0.2)));
    assert!(left.focus.unwrap() > 4.0 * right.focus.unwrap());
    // The whole-frame value finds the sharp half either way.
    assert!((left.frame - right.frame).abs() < 1e-9);
    assert!(left.frame > right.focus.unwrap());
    // Without a focus point, the frame decides.
    let none = sharpness(&img, W, H, None);
    assert_eq!(none.focus, None);
    assert_eq!(none.key(), none.frame);
    let r = focus_region(W, H, Some((0.25, 0.5, 0.2, 0.2)));
    assert!(r.x1 <= W / 2 + 1);
}

#[test]
fn scores_are_normalised_per_camera() {
    // Camera A's frames are all twice camera B's measures: each camera's best scores 100.
    let frames: Vec<(&str, Option<f64>)> = vec![
        ("A", Some(400.0)),
        ("A", Some(100.0)),
        ("B", Some(200.0)),
        ("B", Some(50.0)),
        ("B", None),
    ];
    assert_eq!(
        normalise(&frames),
        vec![Some(100), Some(50), Some(100), Some(50), None]
    );
}

/// The benchmark target: under 20 ms to measure a screen preview (1600 × 1067, focus point and
/// whole frame) in a release build. Debug builds are far slower, so this runs only in
/// release (`cargo test -p imai-vision --release`), as CI's benchmark step does.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "timing is meaningful in release builds only"
)]
fn measuring_a_preview_takes_under_20_ms() {
    let (w, h) = (1600, 1067);
    let base = detail(w, h, 3);
    let img = to_u8(&base, 3.0, 4);
    let _ = sharpness(&img, w, h, Some((0.5, 0.4, 0.1, 0.1))); // warm up
    let runs = 10;
    let t = std::time::Instant::now();
    for _ in 0..runs {
        std::hint::black_box(sharpness(&img, w, h, Some((0.5, 0.4, 0.1, 0.1))));
    }
    let each = t.elapsed() / runs;
    eprintln!("sharpness per preview: {each:?}");
    assert!(each.as_millis() < 20, "{each:?}");
}
