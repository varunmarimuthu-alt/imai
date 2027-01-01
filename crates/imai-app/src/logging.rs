// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Logging to the app log folder with `tracing`.
//!
//! - Windows: `%LOCALAPPDATA%\Imai\logs`
//! - macOS: `~/Library/Logs/Imai`
//! - Linux: `$XDG_STATE_HOME/imai/logs`, else `~/.local/state/imai/logs`
//!
//! Three logs, all rolling daily, written on a background thread
//! (`tracing_appender::non_blocking`), never on the UI thread:
//!
//! - `imai.YYYY-MM-DD.log`: everything at the `IMAI_LOG` level (default `info`), for reading.
//!   The last 14 days are kept.
//! - `errors.YYYY-MM-DD.jsonl`: warnings and errors only, one JSON object per line, plus a
//!   start line per run with the version and system. Meant for improving Imai: each line says
//!   what failed and on what (see docs/LOGGING.md for the fields). The last 90 days are kept.
//!
//! - `culling.YYYY-MM-DD.jsonl`: what Imai thought of each photo next to what the user decided,
//!   and how long things took, one JSON object per line. The last 90 days are kept.
//!
//! No log leaves the computer. File names appear, never full paths or GPS positions.

use std::ffi::OsString;
use std::path::PathBuf;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::Layer;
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

/// Targets kept in the error log at `info` level: the start line of each run.
pub const SESSION_TARGET: &str = "imai::session";

/// Lines for the culling log; each message is one JSON object.
pub const CULL_TARGET: &str = imai_id::CULL_LOG;

/// Only the culling log's lines, as they are.
fn cull_layer<S, W>(writer: W) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    tracing_subscriber::fmt::layer()
        .without_time()
        .with_level(false)
        .with_target(false)
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(EnvFilter::new(format!("off,{CULL_TARGET}=info")))
}

/// The error log's filter: warnings and errors from Imai and its libraries, and the session
/// start line.
fn error_filter() -> EnvFilter {
    EnvFilter::new(format!("warn,{SESSION_TARGET}=info"))
}

/// A JSON-lines layer for the error log, writing to `writer`.
pub fn error_layer<S, W>(writer: W) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    tracing_subscriber::fmt::layer()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_thread_names(true)
        .with_writer(writer)
        .with_filter(error_filter())
}

fn rolling(
    dir: &std::path::Path,
    prefix: &str,
    suffix: &str,
    keep: usize,
) -> Option<tracing_appender::rolling::RollingFileAppender> {
    tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(prefix)
        .filename_suffix(suffix)
        .max_log_files(keep)
        .build(dir)
        .ok()
}

/// Starts logging in the app log folder ([`log_dir`]). Keep the returned guards alive until
/// exit so buffered lines are flushed. If the log folder cannot be used, logs go to standard
/// error only.
pub fn init() -> Vec<WorkerGuard> {
    init_in(log_dir())
}

/// [`init`] with the folder given: `None` logs to standard error only.
pub fn init_in(dir: Option<PathBuf>) -> Vec<WorkerGuard> {
    let filter = || {
        let f = EnvFilter::try_from_env("IMAI_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
        // A line for each photo belongs in its own log.
        match format!("{CULL_TARGET}=off").parse() {
            Ok(d) => f.add_directive(d),
            Err(_) => f,
        }
    };
    let stderr = || {
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(filter())
    };

    let files = dir.and_then(|dir| {
        let main = rolling(&dir, "imai", "log", 14)?;
        let errors = rolling(&dir, "errors", "jsonl", 90)?;
        let culling = rolling(&dir, "culling", "jsonl", 90)?;
        Some((
            tracing_appender::non_blocking(culling),
            tracing_appender::non_blocking(main),
            tracing_appender::non_blocking(errors),
        ))
    });

    if let Some(((culling, culling_guard), (main, main_guard), (errors, errors_guard))) = files {
        let file_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(main)
            .with_filter(filter());
        let _ = tracing_subscriber::registry()
            .with(stderr())
            .with(file_layer)
            .with(error_layer(errors))
            .with(cull_layer(culling))
            .try_init();
        // Not the folder itself: its path names the user (docs/LOGGING.md).
        tracing::info!("logging to the app log folder");
        log_session_start();
        log_panics();
        vec![main_guard, errors_guard, culling_guard]
    } else {
        let _ = tracing_subscriber::registry().with(stderr()).try_init();
        tracing::warn!("no usable log folder; logging to standard error only");
        Vec::new()
    }
}

/// Does `work` on one photo for a background worker. If it panics (a damaged file, a library's
/// mistake) the photo is given up, not the worker, which would leave every photo after it waiting.
pub fn unharmed<T>(
    op: &'static str,
    path: &std::path::Path,
    work: impl FnOnce() -> T,
) -> Option<T> {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    if r.is_err() {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        tracing::error!(op, file = %file, "stopped unexpectedly on this photo; going on");
    }
    r.ok()
}

/// Puts a crash in the error log too: the window program has no console to say it on.
fn log_panics() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let what = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("no message");
        let place = info.location().map(|l| {
            // The source file's name, not where it was built.
            let file = l.file().rsplit(['/', '\\']).next().unwrap_or_default();
            format!("{file}:{}", l.line())
        });
        let thread = std::thread::current();
        tracing::error!(
            op = "panic",
            error = %what,
            place = place.as_deref().unwrap_or("unknown"),
            thread = thread.name().unwrap_or("unnamed"),
            "Imai stopped on a fault of its own"
        );
        usual(info);
    }));
}

/// The first line of each run in the error log: what is running, where.
pub fn log_session_start() {
    tracing::info!(
        target: SESSION_TARGET,
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "Imai started"
    );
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

    #[test]
    fn the_culling_log_holds_its_lines_as_they_are_and_no_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("culling");
        let file = std::sync::Arc::new(std::fs::File::create(&path).unwrap());
        let subscriber = tracing_subscriber::registry().with(cull_layer(file));
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!("something else");
            let line = serde_json::json!({"op": "photo", "file": "DSC \"1\".NEF"});
            tracing::info!(target: CULL_TARGET, "{line}");
        });
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(v["file"], "DSC \"1\".NEF");
    }

    /// The error log keeps warnings, errors and the start line, as JSON with their fields,
    /// and drops ordinary info lines.
    #[test]
    fn error_log_is_json_lines_with_fields() {
        use std::sync::{Arc, Mutex};
        #[derive(Clone, Default)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Buf::default();
        let out = buf.clone();
        let subscriber = tracing_subscriber::registry().with(error_layer(move || buf.clone()));
        tracing::subscriber::with_default(subscriber, || {
            log_session_start();
            tracing::info!("an ordinary line");
            tracing::error!(
                op = "decode_preview",
                file = "DSC_8172.NEF",
                format = "Nef",
                camera = "NIKON Z 8",
                error = "bad Huffman table",
                "preview could not be decoded"
            );
        });
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0]["message"], "Imai started");
        assert_eq!(lines[0]["os"], std::env::consts::OS);
        assert_eq!(lines[1]["level"], "ERROR");
        assert_eq!(lines[1]["op"], "decode_preview");
        assert_eq!(lines[1]["camera"], "NIKON Z 8");
        assert!(lines[1]["timestamp"].is_string());
    }

    #[test]
    fn one_photo_that_breaks_a_worker_is_given_up_not_the_worker() {
        let p = std::path::Path::new("/somewhere/DSC_1.NEF");
        assert!(super::unharmed("test", p, || -> u32 { panic!("damaged") }).is_none());
        assert_eq!(super::unharmed("test", p, || 7), Some(7));
    }
}
