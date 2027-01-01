// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai desktop app, as a library so tests can drive the window headless.

#![forbid(unsafe_code)]

pub mod ai;
pub mod analysis;
pub mod app;
pub mod cards;
pub mod closeup;
pub mod decoder;
pub mod finder;
pub mod gpu;
pub mod import;
pub mod learning;
pub mod library;
pub mod licences;
pub mod logging;
pub mod motion;
pub mod naming;
pub mod notes;
pub mod pace;
pub mod picker;
pub mod pipeline;
pub mod session;
pub mod settings;
pub mod sharpness;
pub mod shown;
pub mod storage;
pub mod taste;
pub mod theme;
pub mod viewer;

pub use app::updates::UpdatesFrom;
pub use app::{AppOptions, ImaiApp};

/// The app icon (256 px PNG) for the window and taskbar.
pub static ICON_PNG: &[u8] = include_bytes!("../../../assets/brand/app-icon/png/imai-256.png");
