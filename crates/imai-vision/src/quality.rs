// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A photo's technical quality as a score out of 100.
//!
//! | Part | Weight | 100 means |
//! | --- | --- | --- |
//! | Sharpness | 60 | the animal is crisp in every direction |
//! | Light | 20 | nothing on the animal is blown white or lost in the dark |
//! | Framing | 10 | the animal has room on every side |
//! | Size | 10 | the animal fills a quarter of the frame or more |
//!
//! The score is never more than [`HEADROOM`] above the sharpness: good light does not rescue a
//! photo that is out of focus. ISO and grain are left out on purpose: grain can be reduced
//! afterwards, the rest cannot. Pose, behaviour and beauty are not seen at all.

use crate::clarity::Verdict;
use crate::sharpness::Region;

/// What sharpness, light, framing and size weigh.
pub const WEIGHTS: [u32; 4] = [60, 20, 10, 10];
/// The most the score can be above the sharpness.
pub const HEADROOM: u32 = 35;
/// A photo whose animal is soft or smeared has at most this sharpness.
const FAULTY: f32 = 45.0;
/// An animal that fills this much of the frame is cut on purpose: a portrait.
const PORTRAIT: f32 = 0.35;

/// How the light falls on a photo, from its preview.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Light {
    /// Share of the animal that is pure white.
    pub blown_animal: f32,
    /// Share of the whole frame that is pure white.
    pub blown_frame: f32,
    /// How bright the lightest tenth of the animal is, 0 to 255: a black bird in good light
    /// still has bright edges, an underexposed one has not.
    pub lights: f32,
}

impl Light {
    /// Measures `rgb` (3 bytes a pixel, `w` wide) with the animal, or what stands for it, in
    /// `region`.
    pub fn of(rgb: &[u8], w: usize, region: Region) -> Self {
        let white = |p: &[u8; 3]| p.iter().all(|v| *v >= 252);
        let pixels = rgb.as_chunks::<3>().0;
        let mut levels = [0u32; 256];
        let (mut n, mut blown) = (0u32, 0u32);
        for row in pixels
            .chunks_exact(w.max(1))
            .take(region.y1)
            .skip(region.y0)
        {
            for p in row.iter().take(region.x1).skip(region.x0) {
                levels[usize::from(crate::sharpness::grey(p[0], p[1], p[2]))] += 1;
                blown += u32::from(white(p));
                n += 1;
            }
        }
        let mut above = 0;
        let lights = levels
            .iter()
            .rposition(|c| {
                above += c;
                above * 10 >= n && n > 0
            })
            .unwrap_or(255);
        let all = pixels.iter().filter(|p| white(p)).count();
        #[allow(clippy::cast_precision_loss)] // shares of a few million pixels
        Self {
            blown_animal: blown as f32 / n.max(1) as f32,
            blown_frame: all as f32 / pixels.len().max(1) as f32,
            lights: lights as f32,
        }
    }
}

/// The parts of a score, each 0 to 100. `None` where it could not be told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Parts {
    /// How crisp the animal is.
    pub sharpness: Option<u8>,
    /// Whether light and dark on the animal hold detail.
    pub light: u8,
    /// Room around the animal.
    pub framing: Option<u8>,
    /// How large the animal is.
    pub size: Option<u8>,
}

/// Straight lines between points, flat beyond the ends.
fn along(points: &[(f32, f32)], x: f32) -> f32 {
    let mut last = points[0];
    for &p in points {
        if x <= p.0 {
            let span = p.0 - last.0;
            return if span > 0.0 {
                last.1 + (p.1 - last.1) * (x - last.0) / span
            } else {
                p.1
            };
        }
        last = p;
    }
    last.1
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 100
fn whole(v: f32) -> u8 {
    v.round().clamp(0.0, 100.0) as u8
}

impl Parts {
    /// From what was measured: how clear the animal's edges are along their softest direction
    /// ([`crate::clarity::Look::least`]), what that says, the animal's box as fractions of the
    /// frame, and the light.
    pub fn of(
        clear: Option<f32>,
        verdict: Verdict,
        animal: Option<[f32; 4]>,
        light: Light,
    ) -> Self {
        // Set on 53 sharp wildlife photos (0.51 to 0.70, half above 0.61) and the same photos
        // defocused: 1 pixel of 1920 costs 0.06, 2.4 pixels 0.18.
        let sharpness = clear.map(|c| {
            let v = along(
                &[
                    (0.30, 0.0),
                    (0.45, 38.0),
                    (0.52, 68.0),
                    (0.58, 84.0),
                    (0.64, 94.0),
                    (0.70, 100.0),
                ],
                c,
            );
            whole(if verdict == Verdict::Sharp {
                v
            } else {
                v.min(FAULTY)
            })
        });
        let lost = along(&[(0.01, 0.0), (0.15, 60.0)], light.blown_animal)
            + along(&[(0.03, 0.0), (0.40, 20.0)], light.blown_frame)
            + along(&[(20.0, 50.0), (70.0, 0.0)], light.lights);
        let area = animal.map(|[x0, y0, x1, y1]| ((x1 - x0) * (y1 - y0)).max(0.0));
        let framing = animal.zip(area).map(|([x0, y0, x1, y1], a)| {
            let margins = [x0, y0, 1.0 - x1, 1.0 - y1];
            let touching = margins.iter().filter(|m| **m < 0.005).count();
            if a >= PORTRAIT {
                100
            } else if touching > 1 {
                30
            } else if touching == 1 {
                50
            } else if margins.iter().any(|m| *m < 0.03) {
                80
            } else {
                100
            }
        });
        Self {
            sharpness,
            light: whole(100.0 - lost),
            framing,
            // By its side, not its area: twice as far away is half the size.
            size: area.map(|a| whole(along(&[(0.1, 40.0), (0.5, 100.0)], a.sqrt()))),
        }
    }

    /// The score, 0 to 100. `None` when the sharpness could not be told. What else could not
    /// be told leaves the rest to share its weight.
    pub fn score(&self) -> Option<u8> {
        let sharp = u32::from(self.sharpness?);
        let parts = [self.sharpness, Some(self.light), self.framing, self.size];
        let (sum, weight) = parts
            .iter()
            .zip(WEIGHTS)
            .filter_map(|(p, w)| Some((u32::from((*p)?) * w, w)))
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        let mean = (sum + weight / 2) / weight.max(1);
        u8::try_from(mean.min(sharp + HEADROOM)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: Light = Light {
        blown_animal: 0.0,
        blown_frame: 0.0,
        lights: 180.0,
    };
    const MIDDLE: [f32; 4] = [0.25, 0.25, 0.75, 0.75];

    fn score(clear: f32, v: Verdict, animal: [f32; 4], light: Light) -> u8 {
        Parts::of(Some(clear), v, Some(animal), light)
            .score()
            .unwrap_or(0)
    }

    #[test]
    fn a_sharp_well_lit_animal_scores_full_and_each_fault_costs_its_weight() {
        let s = Verdict::Sharp;
        assert_eq!(score(0.72, s, MIDDLE, GOOD), 100);
        // Cut off at one side: half of ten.
        assert_eq!(score(0.72, s, [0.0, 0.3, 0.4, 0.8], GOOD), 94);
        // Tiny in the frame.
        assert_eq!(score(0.72, s, [0.50, 0.50, 0.55, 0.55], GOOD), 94);
        let blown = Light {
            blown_animal: 0.2,
            ..GOOD
        };
        assert_eq!(score(0.72, s, MIDDLE, blown), 88);
        let dark = Light {
            lights: 15.0,
            ..GOOD
        };
        assert_eq!(score(0.72, s, MIDDLE, dark), 90);
    }

    #[test]
    fn nothing_rescues_a_photo_that_is_out_of_focus() {
        for clear in [0.2, 0.3, 0.35] {
            let v = score(clear, Verdict::FocusMiss, MIDDLE, GOOD);
            assert!(v <= 50, "{clear}: {v}");
        }
        // Smeared one way only, though crisp enough by the number.
        let moved = score(0.49, Verdict::SubjectMoved, MIDDLE, GOOD);
        assert!(moved < 70, "{moved}");
        // Softer is never better.
        let all: Vec<u8> = (20u8..80)
            .map(|c| score(f32::from(c) / 100.0, Verdict::Sharp, MIDDLE, GOOD))
            .collect();
        assert!(all.is_sorted());
    }

    #[test]
    fn without_an_animal_the_rest_shares_the_weight_and_without_sharpness_there_is_no_score() {
        let p = Parts::of(Some(0.72), Verdict::Sharp, None, GOOD);
        assert_eq!((p.framing, p.size, p.score()), (None, None, Some(100)));
        let p = Parts::of(None, Verdict::Unknown, Some(MIDDLE), GOOD);
        assert_eq!(p.score(), None);
    }

    #[test]
    fn light_is_read_on_the_animal_and_a_black_bird_is_not_a_dark_photo() {
        const W: usize = 100;
        let animal = Region {
            x0: 40,
            y0: 40,
            x1: 60,
            y1: 60,
        };
        let paint = |f: &dyn Fn(usize, usize) -> u8| -> Vec<u8> {
            (0..W * W).flat_map(|i| [f(i % W, i / W); 3]).collect()
        };
        let inside = |x: usize, y: usize| (40..60).contains(&x) && (40..60).contains(&y);
        // A white sky does not make the animal white.
        let sky = Light::of(
            &paint(&|x, y| if inside(x, y) { 90 } else { 255 }),
            W,
            animal,
        );
        assert!(sky.blown_animal < 0.001 && sky.blown_frame > 0.9);
        // A black bird with light on its back.
        let bird = Light::of(
            &paint(&|x, y| {
                if !inside(x, y) {
                    140
                } else if y < 44 {
                    120
                } else {
                    12
                }
            }),
            W,
            animal,
        );
        assert!((bird.lights - 120.0).abs() < 1.0, "{bird:?}");
        assert_eq!(Parts::of(None, Verdict::Unknown, None, bird).light, 100);
    }
}
