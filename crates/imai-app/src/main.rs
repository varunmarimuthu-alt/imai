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

    // Decided before the window exists, so these OS queries never run on the UI thread.
    let available_memory = sysinfo::System::new().map_or(0, |mut s| {
        s.refresh_memory();
        s.available_memory()
    });
    let options = AppOptions {
        reduced_motion: imai_app::motion::prefers_reduced_motion(),
        settings_dir: imai_app::storage::settings_dir(),
        available_memory,
        // `imai <folder>` opens it at once.
        open: std::env::args_os()
            .nth(1)
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute() || p.exists())
            .map(|p| std::path::absolute(&p).unwrap_or(p)),
        models: imai_app::naming::ModelsFrom::default(),
        keys: imai_app::ai::KeysFrom::default(),
        updates: imai_app::UpdatesFrom::github(),
        ask_first: true,
        splash: true,
        jpeg_photos: false,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Imai")
        .with_app_id("imai")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([960.0, 600.0]);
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
        Box::new(move |cc| {
            imai_app::gpu::install(cc);
            Ok(Box::new(ImaiApp::new(&cc.egui_ctx, options.clone())))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("the Imai window could not start")
    .inspect_err(|e| tracing::error!(op = "open_window", error = %format!("{e:#}"), "no window"))?;
    tracing::info!("Imai closed");
    Ok(())
}
