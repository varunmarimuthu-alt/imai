// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! From the independent audit of Part 5: GPU overlay cases (both overlays on one photo, a new
//! image at a reused address, more tiles than the texture cache keeps). Needs a GPU or Mesa
//! lavapipe; run with `-- --ignored`, as the CI screenshot job does.

#![allow(
    missing_docs,
    clippy::trivially_copy_pass_by_ref,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_precision_loss
)]

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use imai_app::gpu::{self, Mode, Overlay};
use imai_vision::overlay::Sensitivity;

const W: usize = 96;
const H: usize = 64;

/// Grey field with a bright vertical bar from x = `bar` to `bar + 24` (edges there) and a
/// blown patch top-right.
fn card(bar: usize) -> Arc<egui::ColorImage> {
    let mut rgba = Vec::with_capacity(W * H * 4);
    for y in 0..H {
        for x in 0..W {
            let mut v = [110u8, 110, 110];
            if (bar..bar + 24).contains(&x) {
                v = [220, 220, 220];
            }
            if y < 10 && x >= 84 {
                v = [255, 250, 245];
            }
            rgba.extend_from_slice(&[v[0], v[1], v[2], 255]);
        }
    }
    Arc::new(egui::ColorImage::from_rgba_unmultiplied([W, H], &rgba))
}

struct App {
    /// Shared so the test can swap the image between frames.
    image: Arc<Mutex<Arc<egui::ColorImage>>>,
    modes: Vec<Mode>,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let image = self.image.lock().unwrap().clone();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(W as f32, H as f32));
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, egui::Color32::from_gray(110));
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

fn harness(image: Arc<Mutex<Arc<egui::ColorImage>>>, modes: Vec<Mode>) -> Harness<'static, App> {
    Harness::builder()
        .with_size([W as f32, H as f32])
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_eframe(move |cc| {
            gpu::install(cc);
            App { image, modes }
        })
}

fn green(p: &image::Rgba<u8>) -> bool {
    p[1] > 200 && p[0] < 120 && p[2] < 120
}

/// Peaking (E) and clipping (H) both on: both overlays should show. The two callbacks share
/// one uniform buffer per image, so the second write wins and peaking is drawn with the
/// clipping parameters.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn peaking_and_clipping_both_on_show_both() {
    let img = Arc::new(Mutex::new(card(24)));
    let mut h = harness(img, vec![Mode::Peaking, Mode::Clipping]);
    for _ in 0..3 {
        h.step();
    }
    let out = h.render().unwrap();
    let blown = out.get_pixel(90, 2);
    assert!(
        blown[0] > 200 && blown[1] < 120,
        "clipping not drawn: {blown:?}"
    );
    let edges = (2..H as u32 - 2)
        .filter(|&y| green(out.get_pixel(24, y)) || green(out.get_pixel(23, y)))
        .count();
    assert!(
        edges > 0,
        "no peaking at the bar's edge (x = 24) with clipping also on"
    );
}

/// The texture cache is keyed by the pixels' address and size. A new image of the same size
/// at the same address (here: the same allocation rewritten, as the allocator does when a
/// freed preview's block is reused for the next photo) is drawn from the stale texture.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn a_new_image_at_a_reused_address_is_not_drawn_from_the_old_texture() {
    struct Swap(Arc<Mutex<Option<Arc<egui::ColorImage>>>>);
    impl eframe::App for Swap {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(W as f32, H as f32));
            let painter = ui.painter().clone();
            painter.rect_filled(rect, 0.0, egui::Color32::from_gray(110));
            if let Some(image) = self.0.lock().unwrap().clone() {
                gpu::paint(
                    &painter,
                    rect,
                    Overlay {
                        image,
                        mode: Mode::Peaking,
                        colour: [0, 255, 0],
                        threshold: Sensitivity::Medium.threshold(),
                        uv: egui::Rect::ZERO,
                        pass: 0,
                    },
                );
            }
        }
    }
    let slot: Arc<Mutex<Option<Arc<egui::ColorImage>>>> = Arc::new(Mutex::new(Some(card(24))));
    let ptr_a = slot.lock().unwrap().as_ref().unwrap().as_raw().as_ptr() as usize;
    let s2 = slot.clone();
    let mut h = Harness::builder()
        .with_size([W as f32, H as f32])
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_eframe(move |cc| {
            gpu::install(cc);
            Swap(s2)
        });
    for _ in 0..3 {
        h.step();
    }
    let before = h.render().unwrap();
    assert!(
        (2..H as u32 - 2).any(|y| green(before.get_pixel(24, y)) || green(before.get_pixel(23, y)))
    );
    // The viewer moves on: photo A's pixels are released (pipeline cache eviction) ...
    let next = card(60);
    let next_px: Vec<egui::Color32> = next.pixels().to_vec();
    drop(next);
    let a = slot.lock().unwrap().take();
    for _ in 0..3 {
        h.step();
    }
    drop(a);
    // ... and photo B, same camera so same size, is decoded into a fresh allocation.
    let mut b = egui::ColorImage::filled([W, H], egui::Color32::BLACK);
    b.pixels_mut().copy_from_slice(&next_px);
    let ptr_b = b.as_raw().as_ptr() as usize;
    // Before the fix, glibc handed B photo A's freed block (20 times in 20 in the audit) and
    // B was drawn from A's texture. The overlay now holds A's image while its entry lives, so
    // the address cannot be reused; either way B must show B's edges.
    println!("A at {ptr_a:#x}, B at {ptr_b:#x}");
    *slot.lock().unwrap() = Some(Arc::new(b));
    for _ in 0..3 {
        h.step();
    }
    let after = h.render().unwrap();
    let old = (2..H as u32 - 2)
        .filter(|&y| green(after.get_pixel(24, y)) || green(after.get_pixel(23, y)))
        .count();
    let new = (2..H as u32 - 2)
        .filter(|&y| green(after.get_pixel(60, y)) || green(after.get_pixel(59, y)))
        .count();
    assert!(
        old == 0 && new > 0,
        "stale peaking: {old} rows lit at photo A's edge, {new} at photo B's"
    );
}

/// More than six images in one frame (Survey of a moment of 8 with peaking on): the LRU
/// eviction drops textures prepared earlier in the same frame, so their overlays vanish.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn eight_tiles_with_peaking_all_show_it() {
    struct Many(Vec<Arc<egui::ColorImage>>);
    impl eframe::App for Many {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            let painter = ui.painter().clone();
            for (k, img) in self.0.iter().enumerate() {
                let rect = egui::Rect::from_min_size(
                    egui::pos2((k % 4) as f32 * W as f32, (k / 4) as f32 * H as f32),
                    egui::vec2(W as f32, H as f32),
                );
                painter.rect_filled(rect, 0.0, egui::Color32::from_gray(110));
                gpu::paint(
                    &painter,
                    rect,
                    Overlay {
                        image: img.clone(),
                        mode: Mode::Peaking,
                        colour: [0, 255, 0],
                        threshold: Sensitivity::Medium.threshold(),
                        uv: egui::Rect::ZERO,
                        pass: 0,
                    },
                );
            }
        }
    }
    let imgs: Vec<_> = (0..8).map(|_| card(24)).collect();
    let mut h = Harness::builder()
        .with_size([4.0 * W as f32, 2.0 * H as f32])
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_eframe(move |cc| {
            gpu::install(cc);
            Many(imgs)
        });
    for _ in 0..3 {
        h.step();
    }
    let out = h.render().unwrap();
    let lit: Vec<bool> = (0..8u32)
        .map(|k| {
            let (ox, oy) = ((k % 4) * W as u32, (k / 4) * H as u32);
            (oy + 2..oy + H as u32 - 2)
                .any(|y| green(out.get_pixel(ox + 24, y)) || green(out.get_pixel(ox + 23, y)))
        })
        .collect();
    assert!(lit.iter().all(|l| *l), "tiles with peaking: {lit:?}");
}
