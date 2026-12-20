// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `imai`: the Imai desktop app.

#![forbid(unsafe_code)]
// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Context as _;
use imai_app::{AppOptions, ICON_PNG, ImaiApp};

fn main() -> anyhow::Result<()> {
    let _log_guards = imai_app::logging::init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Imai starting");

    // Decided before the window exists, so the OS query never runs on the UI thread.
    let options = AppOptions {
        reduced_motion: imai_app::motion::prefers_reduced_motion(),
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Imai")
        .with_app_id("imai")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([720.0, 480.0]);
    match eframe::icon_data::from_png_bytes(ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => tracing::warn!(error = %e, "app icon could not be decoded"),
    }

    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Imai",
        native,
        Box::new(move |cc| Ok(Box::new(ImaiApp::new(&cc.egui_ctx, options)))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("the Imai window could not start")?;
    tracing::info!("Imai closed");
    Ok(())
}
