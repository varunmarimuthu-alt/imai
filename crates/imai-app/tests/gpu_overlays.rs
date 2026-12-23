// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The GPU overlays against their CPU reference: a test card drawn 1:1, focus peaking and the
//! clipping view rendered by the shader, and the result read back pixel by pixel. Needs a GPU
//! or Mesa lavapipe; run with the screenshots (`-- --ignored`).

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests

use std::sync::Arc;

use egui_kittest::Harness;
use imai_app::gpu::{self, Mode, Overlay};
use imai_vision::overlay::{Clip, Sensitivity, clip, peaking_mask};

const W: usize = 96;
const H: usize = 64;

/// A test card: a mid-grey field with a sharp vertical edge, a soft ramp, a blown patch and a
/// blocked patch.
fn card() -> Vec<[u8; 3]> {
    let mut px = vec![[110u8, 110, 110]; W * H];
    for y in 0..H {
        for x in 0..W {
            let v = &mut px[y * W + x];
            if (24..48).contains(&x) {
                *v = [220, 220, 220]; // edge at x = 24 and 48
            }
            if (60..80).contains(&x) {
                #[allow(clippy::cast_possible_truncation)] // 110..=148
                let r = (110 + (x - 60) * 2) as u8;
                *v = [r, r, r];
            }
            if y < 10 && x >= 84 {
                *v = [255, 250, 245];
            }
            if y >= 54 && x >= 84 {
                *v = [1, 2, 0];
            }
        }
    }
    px
}

struct App {
    image: Arc<egui::ColorImage>,
    tex: Option<egui::TextureHandle>,
    modes: Vec<Mode>,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let image = self.image.clone();
        let tex = self
            .tex
            .get_or_insert_with(|| {
                ui.ctx()
                    .load_texture("card", (*image).clone(), egui::TextureOptions::NEAREST)
            })
            .clone();
        #[allow(clippy::cast_precision_loss)]
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(W as f32, H as f32));
        let painter = ui.painter().clone();
        painter.image(
            tex.id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        for &mode in &self.modes {
            gpu::paint(
                &painter,
                rect,
                Overlay {
                    image: image.clone(),
                    mode,
                    colour: [0, 255, 0],
                    threshold: Sensitivity::Medium.threshold(),
                    uv: egui::Rect::ZERO,
                    pass: 0,
                },
            );
        }
    }
}

fn render(modes: &[Mode]) -> image::RgbaImage {
    let modes = modes.to_vec();
    let px = card();
    let rgba: Vec<u8> = px.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let image = Arc::new(egui::ColorImage::from_rgba_unmultiplied([W, H], &rgba));
    #[allow(clippy::cast_precision_loss)]
    let mut h = Harness::builder()
        .with_size([W as f32, H as f32])
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_eframe(move |cc| {
            gpu::install(cc);
            assert!(gpu::available(&cc.egui_ctx));
            App {
                image,
                tex: None,
                modes,
            }
        });
    for _ in 0..3 {
        h.step();
    }
    h.render().expect("render with wgpu")
}

#[test]
#[ignore = "needs a GPU or software renderer; run by the CI screenshot job"]
fn peaking_on_the_gpu_matches_the_cpu_rule() {
    let px = card();
    let grey = imai_vision::grey_from_rgb(&px.concat());
    let mask = peaking_mask(&grey, W, H, Sensitivity::Medium);
    let out = render(&[Mode::Peaking]);
    let (mut agree, mut total) = (0usize, 0usize);
    for y in 0..H {
        for x in 0..W {
            let p = out.get_pixel(u32::try_from(x).unwrap(), u32::try_from(y).unwrap());
            // Lit: strongly green where the card is grey.
            let lit = p[1] > 200 && p[0] < 120 && p[2] < 120;
            total += 1;
            if lit == mask[y * W + x] {
                agree += 1;
            }
        }
    }
    assert!(mask.iter().any(|m| *m), "the card has edges");
    // Every pixel the same as the CPU rule.
    assert_eq!(agree, total, "{} of {total} pixels differ", total - agree);
}

#[test]
#[ignore = "needs a GPU or software renderer; run by the CI screenshot job"]
fn clipping_on_the_gpu_matches_the_cpu_rule() {
    let px = card();
    let out = render(&[Mode::Clipping]);
    for y in 0..H {
        for x in 0..W {
            let p = out.get_pixel(u32::try_from(x).unwrap(), u32::try_from(y).unwrap());
            match clip(px[y * W + x]) {
                Clip::Highlight => assert!(p[0] > 200 && p[1] < 120, "{x},{y}: {p:?}"),
                Clip::Shadow => assert!(p[2] > 180 && p[0] < 80, "{x},{y}: {p:?}"),
                Clip::None => {
                    let c = px[y * W + x];
                    assert_eq!([p[0], p[1], p[2]], c, "{x},{y}");
                }
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU or software renderer; run by the CI screenshot job"]
fn peaking_and_clipping_together_each_keep_their_own_rule() {
    let px = card();
    let grey = imai_vision::grey_from_rgb(&px.concat());
    let mask = peaking_mask(&grey, W, H, Sensitivity::Medium);
    let out = render(&[Mode::Peaking, Mode::Clipping]);
    let at =
        |x: usize, y: usize| *out.get_pixel(u32::try_from(x).unwrap(), u32::try_from(y).unwrap());
    // An edge pixel in the grey field (no clipping there) is green...
    let (ex, ey) = (0..W)
        .flat_map(|x| (12..50).map(move |y| (x, y)))
        .find(|&(x, y)| mask[y * W + x] && clip(px[y * W + x]) == Clip::None)
        .unwrap();
    let e = at(ex, ey);
    assert!(e[1] > 200 && e[0] < 120, "edge {ex},{ey}: {e:?}");
    // ...and a blown pixel away from any edge is red, not peaking's green.
    let b = at(90, 4);
    assert!(b[0] > 200 && b[1] < 120, "blown: {b:?}");
}
