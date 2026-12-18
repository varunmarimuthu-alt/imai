// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Renders the window headless with wgpu and saves PNGs of both themes.
//!
//! Needs a GPU or a software renderer (Mesa lavapipe on Linux, WARP on Windows), so it is
//! ignored by default. CI's screenshot job runs it:
//!
//! ```text
//! cargo test -p imai-app --test screenshots -- --ignored
//! ```
//!
//! PNGs go to `$IMAI_SCREENSHOT_DIR`, or `target/screenshots`.

use std::path::PathBuf;

use egui_kittest::Harness;
use imai_app::{AppOptions, ImaiApp};

fn out_dir() -> PathBuf {
    std::env::var_os("IMAI_SCREENSHOT_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots"),
        PathBuf::from,
    )
}

#[test]
#[ignore = "needs a GPU or software renderer; run by the CI screenshot job"]
fn screenshots_of_both_themes() {
    let dir = out_dir();
    std::fs::create_dir_all(&dir).unwrap();
    for (theme, name) in [
        (egui::Theme::Dark, "imai-dark"),
        (egui::Theme::Light, "imai-light"),
    ] {
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_pixels_per_point(1.0)
            .with_theme(theme)
            .wgpu()
            .build_eframe(|cc| {
                ImaiApp::new(
                    &cc.egui_ctx,
                    AppOptions {
                        reduced_motion: true,
                    },
                )
            });
        // A few frames so the SVG icons finish loading.
        for _ in 0..4 {
            h.run();
        }
        let image = h.render().expect("render with wgpu");
        let path = dir.join(format!("{name}.png"));
        image.save(&path).unwrap();
        println!("saved {}", path.display());
    }
}
