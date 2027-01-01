// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Card import: verified copies of a card's photos into a working folder, and optionally a
//! backup folder, renamed by a template and filed by date. The card is the writer's input, so
//! nothing on it is ever written, renamed or deleted.
//!
//! - Each photo and its sidecars (same name, other extension, same folder) move together and
//!   share one sequence number, so `DSC_1.NEF` and `DSC_1.JPG` stay a pair.
//! - The template takes `{date}` (capture date, `YYYY-MM-DD`), `{seq}` (a running number, four
//!   digits, never reused in that working folder) and `{name}` (the original file name without
//!   its extension). The extension is kept.
//! - Everything on the card is copied. Photos go where the plan says; videos into `Videos`, under
//!   the same kind of name, and anything else into `Others`, under its own.
//! - Files already imported into the working folder are skipped: `imai-imports.json` there
//!   records each import's hash; a candidate with the same name and size is hashed and skipped
//!   only if the hash matches.
//! - Every copy is verified (see [`GuardedWriter::copy_file`]); the backup is a second,
//!   independently verified copy from the card.
//!
//! No UI here, so it can be reused by other tools (Ferry).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::writer::{CopyStatus, CullError, GuardedWriter, Pace, Verified};

/// The default template.
pub const DEFAULT_TEMPLATE: &str = "{date}_{seq}_{name}";
/// The import record's name, in the working folder.
pub const IMPORTS_FILE: &str = "imai-imports.json";

/// What to import, and where.
#[derive(Debug, Clone)]
pub struct ImportPlan {
    /// The card (or any folder to import from): read only.
    pub card: PathBuf,
    /// Where the photos go.
    pub working: PathBuf,
    /// A second copy, if wanted.
    pub backup: Option<PathBuf>,
    /// The renaming template.
    pub template: String,
    /// File into `YYYY-MM-DD/` folders.
    pub date_folders: bool,
    /// How much room there is ([`crate::space::free`]).
    pub free: crate::space::Free,
}

/// Where a card's videos go, in the working folder.
pub const VIDEOS: &str = "Videos";
/// Where everything goes that is neither a photo nor a video.
pub const OTHERS: &str = "Others";

/// What a file on the card is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileKind {
    /// A photo, or a sidecar of one.
    Photo,
    /// A video.
    Video,
    /// Anything else.
    Other,
}

/// One file to import, found on the card by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFile {
    /// What it is.
    pub kind: FileKind,
    /// Its path on the card.
    pub path: PathBuf,
    /// Its size.
    pub bytes: u64,
}

/// A template that is not usable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    /// A `{…}` that is not one of `{date}`, `{seq}`, `{name}`.
    #[error("unknown field {0} in the template (use {{date}}, {{seq}}, {{name}})")]
    Unknown(String),
    /// No `{seq}` and no `{name}`: names would clash.
    #[error("the template needs {{seq}} or {{name}} so names do not clash")]
    NotUnique,
    /// A character that is not allowed in file names on every system.
    #[error("the template has a character not allowed in file names: {0:?}")]
    BadChar(char),
}

/// Checks a template.
///
/// # Errors
/// [`TemplateError`].
pub fn check_template(t: &str) -> Result<(), TemplateError> {
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else {
            return Err(TemplateError::Unknown(rest[i..].to_owned()));
        };
        let field = &rest[i..=i + j];
        if !matches!(field, "{date}" | "{seq}" | "{name}") {
            return Err(TemplateError::Unknown(field.to_owned()));
        }
        rest = &rest[i + j + 1..];
    }
    if let Some(c) = t.chars().find(|c| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    }) {
        return Err(TemplateError::BadChar(c));
    }
    if !t.contains("{seq}") && !t.contains("{name}") {
        return Err(TemplateError::NotUnique);
    }
    Ok(())
}

/// Applies a template: `{date}_{seq}_{name}` with `2026-12-01`, 7, `DSC_0001` →
/// `2026-12-01_0007_DSC_0001`.
pub fn render(t: &str, date: &str, seq: u32, name: &str) -> String {
    t.replace("{date}", date)
        .replace("{seq}", &format!("{seq:04}"))
        .replace("{name}", name)
}

/// One imported file, in the import record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    /// The name it had on the card.
    pub card_name: String,
    /// Size.
    pub bytes: u64,
    /// xxHash3-128, hex.
    pub xxh3_128: String,
    /// Where it went, relative to the working folder.
    pub dest: String,
    /// Its photo on the card (folder and name without extension), so a RAW and its JPEG
    /// imported in two runs still share one number.
    #[serde(default)]
    pub group: String,
    /// The sequence number it was given.
    #[serde(default)]
    pub seq: u32,
    /// A verified copy is in the backup folder too.
    #[serde(default)]
    pub backed_up: bool,
}

/// The import record of a working folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRecord {
    /// Schema version.
    pub schema_version: u32,
    /// The next sequence number.
    pub next_seq: u32,
    /// Everything imported, in order.
    pub files: Vec<Imported>,
}

/// Progress, for the Import window.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ImportProgress {
    /// Files handled.
    pub files_done: usize,
    /// Files to handle.
    pub files_total: usize,
    /// Bytes copied (working copy only).
    pub bytes_done: u64,
    /// Bytes to copy.
    pub bytes_total: u64,
    /// Average speed so far, bytes per second.
    pub bytes_per_sec: f64,
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Files copied and verified into the working folder.
    pub imported: usize,
    /// Of those, videos.
    pub videos: usize,
    /// Of those, neither photos nor videos.
    pub others: usize,
    /// The folders the card's photos are in now, relative to the working folder (empty: the
    /// working folder itself), whether copied this time or before.
    pub photo_folders: BTreeSet<String>,
    /// Of those copied, verified by reading back from the drive (the rest from the cache).
    pub verified_from_disk: usize,
    /// Files copied and verified into the backup folder.
    pub backed_up: usize,
    /// Files skipped as already imported.
    pub skipped: usize,
    /// Files that failed (card name, error). Failures never stop the rest.
    pub failed: Vec<(String, String)>,
    /// Stopped by the user before the end.
    pub stopped: bool,
}

impl ImportReport {
    /// Notes a file that is in the working folder now.
    fn there(&mut self, kind: FileKind, dest: &str) {
        if kind == FileKind::Photo {
            let folder = dest.rsplit_once('/').map_or("", |(f, _)| f);
            if !self.photo_folders.contains(folder) {
                self.photo_folders.insert(folder.to_owned());
            }
        }
    }

    /// Everything that was asked for was copied and verified (or skipped as already there).
    pub fn all_verified(&self) -> bool {
        self.failed.is_empty() && !self.stopped
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Groups each original with its sidecars (same folder and stem). The original is the first
/// non-JPEG, non-XMP file of the group, or the first file. Photos come first, so that they have
/// running numbers without gaps, then videos, then the rest, each by itself.
pub(crate) fn groups(files: &[ImportFile]) -> Vec<Vec<&ImportFile>> {
    let mut by: BTreeMap<(FileKind, PathBuf, String), Vec<&ImportFile>> = BTreeMap::new();
    for f in files {
        let dir = f.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = if f.kind == FileKind::Photo {
            f.path.file_stem()
        } else {
            f.path.file_name()
        };
        let name = name
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        by.entry((f.kind, dir, name)).or_default().push(f);
    }
    let rank = |f: &ImportFile| {
        let e = f
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match e.as_str() {
            "jpg" | "jpeg" => 1,
            "xmp" => 2,
            _ => 0,
        }
    };
    by.into_values()
        .map(|mut g| {
            g.sort_by_key(|f| (rank(f), f.path.clone()));
            g
        })
        .collect()
}

/// The modification date of a file (UTC), as `YYYY-MM-DD`: used when a photo has no capture
/// time.
pub(crate) fn mtime_date(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    let secs = m.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(crate::writer::utc_text(secs)[..10].to_owned())
}

/// Imports `files` from the card.
///
/// `capture_date` gives a photo's capture date (`YYYY-MM-DD`) from its metadata; the file's
/// modification date is used when it returns `None`. `progress` is called after each file.
/// `stop` ends the import after the current file.
///
/// # Errors
/// Only if the folders themselves are refused (overlapping the card, or not creatable), or the
/// template is unusable; per-file problems are in the report.
pub fn import(
    plan: &ImportPlan,
    files: &[ImportFile],
    capture_date: &dyn Fn(&Path) -> Option<String>,
    progress: &mut dyn FnMut(ImportProgress),
    stop: &AtomicBool,
) -> Result<ImportReport, String> {
    import_paced(plan, files, capture_date, progress, &mut |_| {}, stop, None)
}

/// As [`import`], waiting on `pace` before each read of the card, so that other photos can be
/// culled meanwhile. `arrived` is told of every photo that is in the working folder now, by its
/// path there.
///
/// # Errors
/// As [`import`].
#[allow(clippy::too_many_lines)] // one loop over the groups; splitting it hides the order of steps
pub fn import_paced(
    plan: &ImportPlan,
    files: &[ImportFile],
    capture_date: &dyn Fn(&Path) -> Option<String>,
    progress: &mut dyn FnMut(ImportProgress),
    arrived: &mut dyn FnMut(&Path),
    stop: &AtomicBool,
    pace: Option<Pace>,
) -> Result<ImportReport, String> {
    check_template(&plan.template).map_err(|e| e.to_string())?;
    let work = GuardedWriter::new(&plan.card, &plan.working)
        .map_err(|e| e.to_string())?
        .keeping_dates()
        .paced(pace.clone());
    let backup = match &plan.backup {
        Some(b) => Some(
            GuardedWriter::new(&plan.card, b)
                .map_err(|e| format!("backup: {e}"))?
                .keeping_dates()
                .paced(pace),
        ),
        None => None,
    };
    // A backup inside the working folder, or the same folder, would be no second copy.
    if let Some(b) = &backup {
        let (wr, br) = (work.output_root(), b.output_root());
        if wr.starts_with(br) || br.starts_with(wr) {
            return Err("the backup folder must be separate from the photo folder".to_owned());
        }
    }
    work.clean_stale_temps(std::time::Duration::from_mins(10));
    let (mut record, mut on_disk) = load_record(work.output_root())?;
    if record.schema_version == 0 {
        record.schema_version = 1;
        record.next_seq = 1;
    }

    room_for(plan, files, &record, &work, backup.as_ref())?;

    let mut report = ImportReport::default();
    let mut prog = ImportProgress {
        files_total: files.len(),
        bytes_total: files.iter().map(|f| f.bytes).sum(),
        ..ImportProgress::default()
    };
    let started = Instant::now();
    // Stop is honoured between photos, never between a RAW and its JPEG.
    'all: for group in groups(files) {
        if stop.load(Ordering::Relaxed) {
            report.stopped = true;
            break;
        }
        let Some(original) = group.first() else {
            continue;
        };
        let kind = original.kind;
        let date = (kind == FileKind::Photo)
            .then(|| capture_date(&original.path))
            .flatten()
            .or_else(|| mtime_date(&original.path))
            .unwrap_or_else(|| "undated".to_owned());
        let stem = original
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let group_key = {
            let rel = original
                .path
                .strip_prefix(&plan.card)
                .unwrap_or(&original.path);
            let folder = rel
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            match kind {
                FileKind::Photo => format!("{folder}/{}", stem.to_lowercase()),
                // A photo of the same name is another picture, with another number.
                _ => format!("{folder}/{}", file_name(&original.path).to_lowercase()),
            }
        };
        // A photo partly imported before (stopped, or a failure) keeps its number.
        let mut seq: Option<u32> = record
            .files
            .iter()
            .find(|i| i.group == group_key)
            .map(|i| i.seq);
        for f in &group {
            let card_name = file_name(&f.path);
            if let Some(i) = already_imported(&record, work.output_root(), f, &card_name) {
                report.skipped += 1;
                report.there(kind, &record.files[i].dest);
                if kind == FileKind::Photo {
                    arrived(&plan.working.join(&record.files[i].dest));
                }
                // Imported before, but its backup copy failed or was never made: make it now.
                if let Some(b) = &backup
                    && !record.files[i].backed_up
                {
                    let rel = PathBuf::from(&record.files[i].dest);
                    match copy_one(b, &f.path, &rel) {
                        Ok(_) => {
                            report.backed_up += 1;
                            record.files[i].backed_up = true;
                            match save_record(&work, &record, on_disk) {
                                Ok(h) => on_disk = Some(h),
                                Err(e) => {
                                    report.failed.push((IMPORTS_FILE.to_owned(), e.log_text()));
                                }
                            }
                        }
                        Err(CullError::Stopped(_)) => {
                            report.stopped = true;
                            break 'all;
                        }
                        Err(e) => {
                            tracing::error!(op = "import_backup", file = %card_name, error = %e.log_text());
                            report.failed.push((
                                card_name.clone(),
                                format!("backup: {}", crate::backup::in_words(&e)),
                            ));
                        }
                    }
                }
            } else {
                let s = *seq.get_or_insert_with(|| {
                    if kind == FileKind::Other {
                        return 0; // it keeps its name
                    }
                    let s = record.next_seq;
                    record.next_seq += 1;
                    s
                });
                let ext = f
                    .path
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default();
                let name = format!("{}{ext}", render(&plan.template, &date, s, &stem));
                let rel = match kind {
                    FileKind::Photo if plan.date_folders => PathBuf::from(&date).join(&name),
                    FileKind::Photo => PathBuf::from(&name),
                    FileKind::Video => Path::new(VIDEOS).join(&name),
                    FileKind::Other => Path::new(OTHERS).join(&card_name),
                };
                match copy_one(&work, &f.path, &rel) {
                    Ok((dest, hash, from_disk)) => {
                        // The backup takes the working copy's final name (it may have been
                        // numbered to avoid a different file), as a later retry does.
                        let backup_rel = PathBuf::from(&dest);
                        report.imported += 1;
                        report.videos += usize::from(kind == FileKind::Video);
                        report.others += usize::from(kind == FileKind::Other);
                        report.there(kind, &dest);
                        if kind == FileKind::Photo {
                            arrived(&plan.working.join(&dest));
                        }
                        report.verified_from_disk += usize::from(from_disk);
                        record.files.push(Imported {
                            card_name: card_name.clone(),
                            bytes: f.bytes,
                            xxh3_128: format!("{hash:032x}"),
                            dest,
                            group: group_key.clone(),
                            seq: s,
                            backed_up: false,
                        });
                        if let Some(b) = &backup {
                            match copy_one(b, &f.path, &backup_rel) {
                                Ok(_) => {
                                    report.backed_up += 1;
                                    if let Some(last) = record.files.last_mut() {
                                        last.backed_up = true;
                                    }
                                }
                                // Its record is saved below; the backup is made the next time.
                                Err(CullError::Stopped(_)) => report.stopped = true,
                                Err(e) => {
                                    tracing::error!(op = "import_backup", file = %card_name, error = %e.log_text());
                                    report.failed.push((
                                        card_name.clone(),
                                        format!("backup: {}", crate::backup::in_words(&e)),
                                    ));
                                }
                            }
                        }
                        // Saved after each file, so a pulled card loses nothing already copied.
                        match save_record(&work, &record, on_disk) {
                            Ok(h) => on_disk = Some(h),
                            Err(e) => report.failed.push((IMPORTS_FILE.to_owned(), e.log_text())),
                        }
                    }
                    Err(CullError::Stopped(_)) => report.stopped = true,
                    Err(e) => {
                        tracing::error!(op = "import_copy", file = %card_name, error = %e.log_text());
                        report
                            .failed
                            .push((card_name.clone(), crate::backup::in_words(&e)));
                    }
                }
            }
            if report.stopped {
                break 'all;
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
        op = "import",
        imported = report.imported,
        skipped = report.skipped,
        failed = report.failed.len(),
        backed_up = report.backed_up,
        "import finished"
    );
    Ok(report)
}

/// Copies one file, taking the next free number if the name holds a different file.
fn copy_one(w: &GuardedWriter, src: &Path, rel: &Path) -> Result<(String, u128, bool), CullError> {
    let mut dest = rel.to_path_buf();
    let r = match w.copy_file(src, &dest) {
        Err(CullError::Exists(_)) => {
            dest = w.next_free(&dest)?;
            w.copy_file(src, &dest)?
        }
        other => other?,
    };
    // Each verified copy is listed with its hash, as for culled copies.
    w.append_checksums(std::slice::from_ref(&r))?;
    let rel_s = dest
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    Ok((
        rel_s,
        r.xxh3_128,
        r.verified == Verified::FromDisk || r.status == CopyStatus::AlreadySaved,
    ))
}

/// Same name and size as an earlier import, whose copy is still there, and the same hash:
/// that record's index.
/// Refuses an import that would not fit, or whose backup would not. What was imported before, by
/// name and size, needs no room.
fn room_for(
    plan: &ImportPlan,
    files: &[ImportFile],
    record: &ImportRecord,
    work: &GuardedWriter,
    backup: Option<&GuardedWriter>,
) -> Result<(), String> {
    let before: BTreeMap<(String, u64), bool> = record
        .files
        .iter()
        .filter(|i| {
            let m = std::fs::metadata(work.output_root().join(&i.dest));
            m.is_ok_and(|m| m.len() == i.bytes)
        })
        .map(|i| ((i.card_name.to_lowercase(), i.bytes), i.backed_up))
        .collect();
    let (mut first, mut second) = (0u64, 0u64);
    for f in files {
        let was = before.get(&(file_name(&f.path).to_lowercase(), f.bytes));
        let takes = crate::space::takes(f.bytes);
        if was.is_none() {
            first = first.saturating_add(takes);
        }
        if was != Some(&true) {
            second = second.saturating_add(takes);
        }
    }
    if let Some(b) = backup {
        let free = (plan.free)(b.output_root());
        // Both on one drive, as far as can be told: then both have to fit.
        let both = free.is_some() && free == (plan.free)(work.output_root());
        let need = if both {
            first.saturating_add(second)
        } else {
            second
        };
        crate::space::must_fit(b.output_root(), need, plan.free, "the backup")?;
    }
    crate::space::must_fit(work.output_root(), first, plan.free, "the photos")
}

fn already_imported(
    record: &ImportRecord,
    root: &Path,
    f: &ImportFile,
    card_name: &str,
) -> Option<usize> {
    let candidates: Vec<usize> = record
        .files
        .iter()
        .enumerate()
        .filter(|(_, i)| i.bytes == f.bytes && i.card_name.eq_ignore_ascii_case(card_name))
        .filter(|(_, i)| std::fs::metadata(root.join(&i.dest)).is_ok_and(|m| m.len() == f.bytes))
        .map(|(n, _)| n)
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let hash = crate::writer::hash_file(&f.path).ok()?;
    let hex = format!("{hash:032x}");
    candidates
        .into_iter()
        .find(|&n| record.files[n].xxh3_128 == hex)
}

fn load_record(root: &Path) -> Result<(ImportRecord, Option<u128>), String> {
    match std::fs::read(root.join(IMPORTS_FILE)) {
        Ok(b) => {
            let r: ImportRecord = serde_json::from_slice(&b)
                .map_err(|e| format!("{IMPORTS_FILE} is damaged: {e}"))?;
            if r.schema_version > 1 {
                return Err(format!("{IMPORTS_FILE} was written by a newer Imai"));
            }
            Ok((r, Some(xxhash_rust::xxh3::xxh3_128(&b))))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((ImportRecord::default(), None)),
        Err(e) => Err(format!("{IMPORTS_FILE}: {e}")),
    }
}

fn save_record(
    w: &GuardedWriter,
    r: &ImportRecord,
    on_disk: Option<u128>,
) -> Result<u128, CullError> {
    let mut json = serde_json::to_vec_pretty(r).unwrap_or_default();
    json.push(b'\n');
    w.replace_own(Path::new(IMPORTS_FILE), &json, on_disk)
        .map(|(_, h)| h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        assert_eq!(
            render(DEFAULT_TEMPLATE, "2026-12-01", 7, "DSC_0001"),
            "2026-12-01_0007_DSC_0001"
        );
        assert!(check_template(DEFAULT_TEMPLATE).is_ok());
        assert!(check_template("{name}").is_ok());
        assert_eq!(check_template("{date}"), Err(TemplateError::NotUnique));
        assert_eq!(
            check_template("{date}_{camera}_{seq}"),
            Err(TemplateError::Unknown("{camera}".into()))
        );
        assert_eq!(check_template("a/{seq}"), Err(TemplateError::BadChar('/')));
    }
}
