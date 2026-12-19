// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai desktop app, as a library so tests can drive the window headless.

#![forbid(unsafe_code)]

pub mod app;
pub mod licences;
pub mod logging;
pub mod motion;
pub mod theme;

pub use app::{AppOptions, ImaiApp};

/// The app icon (256 px PNG) for the window and taskbar.
pub static ICON_PNG: &[u8] = include_bytes!("../../../assets/brand/app-icon/png/imai-256.png");
