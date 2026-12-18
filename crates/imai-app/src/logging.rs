// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Logging to the app log folder with `tracing`.
//!
//! - Windows: `%LOCALAPPDATA%\Imai\logs`
//! - macOS: `~/Library/Logs/Imai`
//! - Linux: `$XDG_STATE_HOME/imai/logs`, else `~/.local/state/imai/logs`
//!
//! Files roll daily and the last 14 are kept. Writing happens on a background thread
//! (`tracing_appender::non_blocking`), never on the UI thread. `IMAI_LOG` sets the filter
//! (default `info`).

use std::ffi::OsString;
use std::path::PathBuf;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// The folder Imai writes its logs to, if one can be determined.
///
/// Only absolute folders are used. A relative or empty `HOME`, `XDG_STATE_HOME` or
/// `LOCALAPPDATA` would otherwise put the log folder under the current folder, which is the
/// card when Imai is started from it.
pub fn log_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        log_dir_windows(std::env::var_os("LOCALAPPDATA"))
    }
    #[cfg(target_os = "macos")]
    {
        log_dir_macos(std::env::var_os("HOME"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        log_dir_unix(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // tested on every system
fn log_dir_macos(home: Option<OsString>) -> Option<PathBuf> {
    absolute(home).map(|h| h.join("Library").join("Logs").join("Imai"))
}

#[cfg_attr(not(windows), allow(dead_code))] // tested on every system
fn log_dir_windows(local_app_data: Option<OsString>) -> Option<PathBuf> {
    absolute(local_app_data).map(|d| d.join("Imai").join("logs"))
}

#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))] // tested on every system
fn log_dir_unix(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let state = absolute(xdg_state_home)
        .or_else(|| absolute(home).map(|h| h.join(".local").join("state")))?;
    Some(state.join("imai").join("logs"))
}

fn absolute(var: Option<OsString>) -> Option<PathBuf> {
    var.map(PathBuf::from).filter(|p| p.is_absolute())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unnecessary_wraps)] // reads like the env var it stands for
    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    #[test]
    fn relative_or_empty_folders_are_never_used() {
        assert_eq!(log_dir_unix(os(""), os("")), None);
        assert_eq!(log_dir_unix(os("state"), os("home")), None);
        assert_eq!(log_dir_unix(None, None), None);
        assert_eq!(log_dir_windows(os("")), None);
        assert_eq!(log_dir_windows(os("AppData")), None);
        assert_eq!(log_dir_macos(os("")), None);
        assert_eq!(log_dir_macos(os("Users/x")), None);
    }

    #[cfg(unix)]
    #[test]
    fn macos_log_folder() {
        assert_eq!(
            log_dir_macos(os("/Users/v")),
            Some(PathBuf::from("/Users/v/Library/Logs/Imai"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_log_folder() {
        assert_eq!(
            log_dir_unix(os("/s"), os("/h")),
            Some(PathBuf::from("/s/imai/logs"))
        );
        assert_eq!(
            log_dir_unix(os("rel"), os("/h")),
            Some(PathBuf::from("/h/.local/state/imai/logs"))
        );
    }
}
