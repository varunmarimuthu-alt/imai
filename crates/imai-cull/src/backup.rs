// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backing up a camera's card: every file, under its own name and in its own folder as on the
//! card, into one folder for the card (`Card 2026-12-26`, by its first day). Nothing is renamed,
//! sorted or left out, and it has nothing to do with culling.
//!
//! Each copy is read back and compared, as every copy Imai makes. Done again, only what is not
//! there yet is copied; a file that is there with other contents is never touched, and the one on
//! the card gets the next free number, its sidecars the same.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::import::{FileKind, ImportFile, ImportProgress, ImportReport, groups, mtime_date};
use crate::writer::{CopyReceipt, CopyStatus, CullError, GuardedWriter, Pace, Verified, numbered};

/// Names tried for a file whose own is taken by another.
const TRIES: u32 = 1000;

/// What to back up, and where.
#[derive(Debug, Clone)]
pub struct BackupPlan {
    /// The card: read only.
    pub card: PathBuf,
    /// Where the card's folder is made.
    pub into: PathBuf,
}

/// The folder for a card, by the day of its first photo (or of its first file, without one).
fn folder_of(files: &[ImportFile], capture_date: &dyn Fn(&Path) -> Option<String>) -> String {
    let first = |photos: bool| {
        files
            .iter()
            .filter(|f| !photos || f.kind == FileKind::Photo)
            .filter_map(|f| {
                let when = std::fs::metadata(&f.path).ok()?.modified().ok()?;
                Some((when, &f.path))
            })
            .min()
            .map(|(_, p)| p)
    };
    let day = first(true)
        .or_else(|| first(false))
        .and_then(|p| capture_date(p).or_else(|| mtime_date(p)))
        .unwrap_or_else(|| "undated".to_owned());
    format!("Card {day}")
}

/// Copies one file to `dest`, or to the first name numbered from `from` on that is free or holds
/// the same file already. The number it got, if any.
fn copy_numbered(
    w: &GuardedWriter,
    src: &Path,
    dest: &Path,
    from: Option<u32>,
) -> Result<(CopyReceipt, Option<u32>), CullError> {
    if from.is_none() {
        match w.copy_file(src, dest) {
            Err(CullError::Exists(_)) => {}
            other => return other.map(|r| (r, None)),
        }
    }
    let first = from.unwrap_or(2);
    for n in first..first + TRIES {
        match w.copy_file(src, &numbered(dest, n)) {
            Err(CullError::Exists(_)) => {}
            other => return other.map(|r| (r, Some(n))),
        }
    }
    Err(CullError::Exists(dest.to_path_buf()))
}

/// Backs up `files` of the card. `arrived` is told of every photo that is in the backup now, by
/// its path there; the rest is as for [`crate::import::import`]. The report's `photo_folders`
/// holds the card's folder, relative to where it was made, if there are photos.
///
/// # Errors
/// Only if the folders themselves are refused (one within the other, or not creatable);
/// problems with single files are in the report.
pub fn back_up(
    plan: &BackupPlan,
    files: &[ImportFile],
    capture_date: &dyn Fn(&Path) -> Option<String>,
    progress: &mut dyn FnMut(ImportProgress),
    arrived: &mut dyn FnMut(&Path),
    stop: &AtomicBool,
    pace: Option<Pace>,
) -> Result<ImportReport, String> {
    let w = GuardedWriter::new(&plan.card, &plan.into)
        .map_err(|e| e.to_string())?
        .paced(pace);
    w.clean_stale_temps(std::time::Duration::from_mins(10));
    let folder = folder_of(files, capture_date);
    let mut report = ImportReport::default();
    let mut prog = ImportProgress {
        files_total: files.len(),
        bytes_total: files.iter().map(|f| f.bytes).sum(),
        ..ImportProgress::default()
    };
    let started = Instant::now();
    // Stopped between photos, never between a RAW and its JPEG.
    for group in groups(files) {
        if stop.load(Ordering::Relaxed) {
            report.stopped = true;
            break;
        }
        let mut number = None;
        for f in group {
            let on_card = f.path.strip_prefix(&plan.card).unwrap_or(&f.path);
            let name = on_card.to_string_lossy().replace('\\', "/");
            let made = copy_numbered(&w, &f.path, &Path::new(&folder).join(on_card), number)
                .and_then(|(r, n)| {
                    let new = r.status != CopyStatus::AlreadySaved;
                    if new {
                        w.append_checksums(std::slice::from_ref(&r))?;
                    }
                    Ok((r, n, new))
                });
            match made {
                Ok((r, n, new)) => {
                    number = n;
                    if new {
                        report.imported += 1;
                        report.videos += usize::from(f.kind == FileKind::Video);
                        report.others += usize::from(f.kind == FileKind::Other);
                        report.verified_from_disk += usize::from(r.verified == Verified::FromDisk);
                    } else {
                        report.skipped += 1;
                    }
                    if f.kind == FileKind::Photo {
                        report.photo_folders.insert(folder.clone());
                        // As the user names the folder, not as the system does.
                        let there = r.final_path.strip_prefix(w.output_root());
                        arrived(&plan.into.join(there.unwrap_or(&r.final_path)));
                    }
                }
                Err(e) => {
                    tracing::error!(op = "back_up", error = %e.log_text());
                    report.failed.push((name, e.log_text()));
                }
            }
            prog.files_done += 1;
            prog.bytes_done += f.bytes;
            let secs = started.elapsed().as_secs_f64();
            #[allow(clippy::cast_precision_loss)] // a speed for display
            {
                prog.bytes_per_sec = if secs > 0.0 {
                    prog.bytes_done as f64 / secs
                } else {
                    0.0
                };
            }
            progress(prog);
        }
    }
    tracing::info!(
        op = "back_up",
        copied = report.imported,
        there = report.skipped,
        failed = report.failed.len(),
        "backup finished"
    );
    Ok(report)
}
