// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Logging to the app log folder with `tracing`.
//!
//! - Windows: `%LOCALAPPDATA%\Imai\logs`
//! - Linux: `$XDG_STATE_HOME/imai/logs`, else `~/.local/state/imai/logs`
//!
//! Files roll daily and the last 14 are kept. Writing happens on a background thread
//! (`tracing_appender::non_blocking`), never on the UI thread. `IMAI_LOG` sets the filter
//! (default `info`).

use std::path::PathBuf;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// The folder Imai writes its logs to, if one can be determined.
pub fn log_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Imai").join("logs"))
    }
    #[cfg(not(windows))]
    {
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
        Some(state.join("imai").join("logs"))
    }
}

/// Starts logging. Keep the returned guard alive until exit so buffered lines are flushed.
/// If the log folder cannot be used, logs go to standard error only.
pub fn init() -> Option<WorkerGuard> {
    let filter = || EnvFilter::try_from_env("IMAI_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let stderr = || tracing_subscriber::fmt::layer().with_writer(std::io::stderr);

    let file = log_dir().and_then(|dir| {
        tracing_appender::rolling::Builder::new()
            .rotation(tracing_appender::rolling::Rotation::DAILY)
            .filename_prefix("imai")
            .filename_suffix("log")
            .max_log_files(14)
            .build(&dir)
            .ok()
            .map(|appender| (dir, tracing_appender::non_blocking(appender)))
    });

    if let Some((dir, (writer, guard))) = file {
        let file_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(writer);
        let _ = tracing_subscriber::registry()
            .with(filter())
            .with(stderr())
            .with(file_layer)
            .try_init();
        tracing::info!(dir = %dir.display(), "logging to folder");
        Some(guard)
    } else {
        let _ = tracing_subscriber::registry()
            .with(filter())
            .with(stderr())
            .try_init();
        tracing::warn!("no usable log folder; logging to standard error only");
        None
    }
}
