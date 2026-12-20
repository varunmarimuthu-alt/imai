// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ledger: every file Imai has written into an output folder, and the reconciler that
//! makes the folder match the marks.
//!
//! The output folder holds `Picks/` and `Rejects/`, each mirroring the opened folder's layout,
//! and `imai-session.json` (the marks and this ledger, with a schema version). A photo's files
//! are its original (a RAW, or a standalone JPEG), its sidecars (the camera's JPEG, an XMP) and
//! an XMP Imai writes for its rating and label.
//!
//! Reconciling one photo:
//! 1. Work out where it belongs: `Picks/` if picked, `Rejects/` if rejected and rejects are
//!    copied, nowhere otherwise.
//! 2. If it is not there yet, copy the original and sidecars there (verified copies, see
//!    [`GuardedWriter::copy_file`]). A different file already at a name gets the next free
//!    number (`-2`, `-3`…). An identical one is recorded as *found*, not as Imai's.
//! 3. Write the rating and label into its XMP there, merging with what the XMP already holds.
//! 4. Only then remove Imai's earlier copies elsewhere, each only if it still has the hash Imai
//!    recorded. Files Imai found, or that were changed since, are left alone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::book::{Decision, Entry, Marks};
use crate::writer::{CopyReceipt, CopyStatus, CullError, GuardedWriter, numbered};
use crate::xmp::{self, XmpMarks};

/// The session file's name, at the output folder's top.
pub const SESSION_FILE: &str = "imai-session.json";
/// The schema this version writes. A newer file is not opened (it may hold things this
/// version would drop).
pub const SCHEMA_VERSION: u32 = 1;

/// Where a photo's copies go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bin {
    /// `Picks/`.
    Picks,
    /// `Rejects/`.
    Rejects,
}

impl Bin {
    /// The folder name.
    pub fn dir(self) -> &'static str {
        match self {
            Self::Picks => "Picks",
            Self::Rejects => "Rejects",
        }
    }
}

/// What kind of file a ledger line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The RAW or standalone JPEG.
    Original,
    /// A copied sidecar (the camera's JPEG).
    Sidecar,
    /// An XMP Imai wrote next to the copy for its rating and label. Removed again when the
    /// photo has neither.
    Xmp,
    /// An XMP copied from the card (another program's), with Imai's values merged in. Kept
    /// while the photo is in this bin.
    #[serde(rename = "xmp_copy")]
    XmpCopy,
}

/// One file in the output folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnFile {
    /// Path relative to the output folder, `/`-separated.
    pub dest: String,
    /// Which bin it is in.
    pub bin: Bin,
    /// What it is.
    pub kind: Kind,
    /// Size in bytes.
    pub bytes: u64,
    /// xxHash3-128, 32 hex digits.
    pub xxh3_128: String,
    /// The file was already there, identical, when Imai went to copy it: it is recorded so it
    /// is not copied again, but it is not Imai's and is never removed or replaced.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub found: bool,
}

impl OwnFile {
    fn hash(&self) -> Option<u128> {
        u128::from_str_radix(&self.xxh3_128, 16).ok()
    }
}

/// One photo in the session file: the marks and the files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoDoc {
    /// The marks and which file they belong to.
    #[serde(flatten)]
    pub entry: Entry,
    /// Files in the output folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<OwnFile>,
}

/// Settings kept with the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SessionSettings {
    /// Copy rejects into `Rejects/` (otherwise rejects are only marked).
    #[serde(default)]
    pub copy_rejects: bool,
}

/// The session file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDoc {
    /// [`SCHEMA_VERSION`] when written.
    pub schema_version: u32,
    /// The Imai version that wrote it.
    #[serde(default)]
    pub written_by: String,
    /// Settings.
    #[serde(default)]
    pub settings: SessionSettings,
    /// Marked photos, and photos with files, by path relative to the opened folder.
    #[serde(default)]
    pub photos: BTreeMap<String, PhotoDoc>,
    /// Files whose photo is no longer marked but which Imai could not remove (changed since, or
    /// the removal failed): kept so a later reconcile can try again or report them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphans: Vec<OwnFile>,
}

/// Why a session file could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// Written by a newer Imai.
    #[error(
        "this output folder's session was written by a newer Imai (schema {0}); update Imai to continue it"
    )]
    Newer(u32),
    /// Not valid JSON for a session.
    #[error("the session file is damaged: {0}")]
    Damaged(String),
    /// Reading it failed.
    #[error("the session file could not be read: {0}")]
    Io(#[from] std::io::Error),
}

impl SessionDoc {
    /// An empty session.
    pub fn new(settings: SessionSettings) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            written_by: env!("CARGO_PKG_VERSION").to_owned(),
            settings,
            photos: BTreeMap::new(),
            orphans: Vec::new(),
        }
    }

    /// Parses a session file.
    ///
    /// # Errors
    /// [`SessionError::Newer`] or [`SessionError::Damaged`].
    pub fn parse(bytes: &[u8]) -> Result<Self, SessionError> {
        #[derive(Deserialize)]
        struct Head {
            schema_version: u32,
        }
        let head: Head =
            serde_json::from_slice(bytes).map_err(|e| SessionError::Damaged(e.to_string()))?;
        if head.schema_version > SCHEMA_VERSION {
            return Err(SessionError::Newer(head.schema_version));
        }
        serde_json::from_slice(bytes).map_err(|e| SessionError::Damaged(e.to_string()))
    }

    /// Reads `output/imai-session.json`, if there is one (a plain read; nothing is written).
    ///
    /// # Errors
    /// As [`SessionDoc::parse`], or if the file exists but cannot be read.
    pub fn load(output: &Path) -> Result<Option<(Self, u128)>, SessionError> {
        match std::fs::read(output.join(SESSION_FILE)) {
            Ok(b) => Ok(Some((Self::parse(&b)?, xxhash_rust::xxh3::xxh3_128(&b)))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The marks, for [`crate::book::Book::from_entries`].
    pub fn entries(&self) -> BTreeMap<String, Entry> {
        self.photos
            .iter()
            .filter(|(_, p)| !p.entry.marks.is_empty())
            .map(|(rel, p)| (rel.clone(), p.entry.clone()))
            .collect()
    }

    /// Pretty JSON.
    pub fn to_json(&self) -> Vec<u8> {
        let mut v = serde_json::to_vec_pretty(self).unwrap_or_default();
        v.push(b'\n');
        v
    }
}

/// The card files of one photo, as read when the folder was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Path relative to the opened folder, `/`-separated (the original's).
    pub rel: String,
    /// The original.
    pub path: PathBuf,
    /// Its size.
    pub bytes: u64,
    /// Its capture time, if known.
    pub captured: Option<String>,
    /// Sidecars next to it (the camera's JPEG, an XMP), copied with it.
    pub sidecars: Vec<PathBuf>,
}

/// One thing the writer did or failed to do, for the status line. Every write is reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A verified copy was made.
    Copied {
        /// Output-relative path.
        dest: String,
        /// Read back from the drive (not the cache).
        from_disk: bool,
    },
    /// An identical file was already there.
    AlreadyThere {
        /// Output-relative path.
        dest: String,
    },
    /// An XMP sidecar was written or updated.
    Xmp {
        /// Output-relative path.
        dest: String,
    },
    /// Imai's earlier copy was removed (the photo moved to another bin or was unmarked).
    Removed {
        /// Output-relative path.
        dest: String,
    },
    /// A file was left as it was: changed since Imai wrote it, or found there.
    Left {
        /// Output-relative path.
        dest: String,
        /// Why.
        why: String,
    },
    /// The session file was written.
    SessionSaved,
    /// Something failed. Nothing is silent: the UI shows these until dismissed.
    Failed {
        /// The photo or file it concerns (a name, never a full path).
        what: String,
        /// The error.
        error: String,
    },
}

impl Event {
    /// Whether this is a failure.
    pub fn is_failure(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

/// Where a photo belongs with these marks.
pub fn bin_for(marks: Marks, settings: SessionSettings) -> Option<Bin> {
    match marks.decision {
        Some(Decision::Pick) => Some(Bin::Picks),
        Some(Decision::Reject) if settings.copy_rejects => Some(Bin::Rejects),
        _ => None,
    }
}

fn slash(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_xmp(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
}

/// `Picks/sub/DSC_1.NEF` from bin and the photo's relative path, with the file name replaced.
fn dest_in(bin: Bin, rel: &str, name: &str) -> PathBuf {
    let mut p = PathBuf::from(bin.dir());
    let rel = Path::new(rel);
    if let Some(parent) = rel.parent() {
        p.push(parent);
    }
    p.push(name);
    p
}

/// The XMP name next to an original: `DSC_1.NEF` → `DSC_1.xmp` (as Lightroom names it).
fn xmp_name(original: &Path) -> String {
    let stem = original
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{stem}.xmp")
}

/// The ledger and the session file it is kept in.
#[derive(Debug)]
pub struct Ledger {
    doc: SessionDoc,
    /// Hash of the session file on disk, as last written or read (`None`: no file yet).
    on_disk: Option<u128>,
}

impl Ledger {
    /// The ledger for an output folder: its session file if it has one, else an empty one.
    ///
    /// # Errors
    /// [`SessionError`] if the file is newer or damaged; the caller should not write to this
    /// folder then.
    pub fn open(output: &Path, settings: SessionSettings) -> Result<Self, SessionError> {
        Ok(match SessionDoc::load(output)? {
            Some((doc, hash)) => Self {
                doc,
                on_disk: Some(hash),
            },
            None => Self {
                doc: SessionDoc::new(settings),
                on_disk: None,
            },
        })
    }

    /// The session document.
    pub fn doc(&self) -> &SessionDoc {
        &self.doc
    }

    /// Changes the settings (applied at the next reconcile of each photo).
    pub fn set_settings(&mut self, s: SessionSettings) {
        self.doc.settings = s;
    }

    /// Records a photo's marks (no disk access).
    pub fn set_marks(&mut self, src: &Source, marks: Marks) {
        let p = self
            .doc
            .photos
            .entry(src.rel.clone())
            .or_insert_with(|| PhotoDoc {
                entry: Entry {
                    bytes: src.bytes,
                    captured: src.captured.clone(),
                    marks: Marks::default(),
                },
                files: Vec::new(),
            });
        p.entry.bytes = src.bytes;
        p.entry.captured.clone_from(&src.captured);
        p.entry.marks = marks;
    }

    /// The photo's recorded marks.
    pub fn marks(&self, rel: &str) -> Marks {
        self.doc
            .photos
            .get(rel)
            .map(|p| p.entry.marks)
            .unwrap_or_default()
    }

    /// Makes the output folder match the photo's recorded marks. Returns what was done.
    pub fn reconcile(&mut self, w: &GuardedWriter, src: &Source) -> Vec<Event> {
        let mut events = Vec::new();
        let marks = self.marks(&src.rel);
        let want = bin_for(marks, self.doc.settings);
        let mut files = self
            .doc
            .photos
            .get_mut(&src.rel)
            .map(|p| std::mem::take(&mut p.files))
            .unwrap_or_default();
        let mut receipts = Vec::new();

        if let Some(bin) = want {
            if !files
                .iter()
                .any(|f| f.bin == bin && f.kind == Kind::Original)
            {
                copy_in(w, src, bin, &mut files, &mut receipts, &mut events);
            }
            if files
                .iter()
                .any(|f| f.bin == bin && f.kind == Kind::Original)
            {
                write_xmp(w, bin, marks, &mut files, &mut events);
            }
        }
        // Earlier copies in the other bin (or all, if unmarked): only after the new copies.
        let mut kept = Vec::with_capacity(files.len());
        for f in files {
            if Some(f.bin) == want {
                kept.push(f);
            } else if !remove(w, &f, &mut events) {
                self.doc.orphans.push(f);
            }
        }
        if let Some(p) = self.doc.photos.get_mut(&src.rel) {
            p.files = kept;
            if p.files.is_empty() && p.entry.marks.is_empty() {
                self.doc.photos.remove(&src.rel);
            }
        }
        if !receipts.is_empty()
            && let Err(e) = w.append_checksums(&receipts)
        {
            events.push(Event::Failed {
                what: crate::writer::CHECKSUM_FILE.to_owned(),
                error: e.log_text(),
            });
        }
        events
    }

    /// Tries again to remove orphaned files (Imai's, whose photo is no longer marked).
    pub fn retry_orphans(&mut self, w: &GuardedWriter) -> Vec<Event> {
        let mut events = Vec::new();
        let orphans = std::mem::take(&mut self.doc.orphans);
        for f in orphans {
            if !remove(w, &f, &mut events) {
                self.doc.orphans.push(f);
            }
        }
        events
    }

    /// Writes the session file (replacing Imai's previous one, only if it is unchanged).
    ///
    /// # Errors
    /// Any [`CullError`]: [`CullError::NotOwn`] if someone else changed the file since.
    pub fn save(&mut self, w: &GuardedWriter) -> Result<(), CullError> {
        let (_, hash) =
            w.replace_own(Path::new(SESSION_FILE), &self.doc.to_json(), self.on_disk)?;
        self.on_disk = Some(hash);
        Ok(())
    }
}

/// Copies the original and its sidecars into `bin`. On a name taken by a different file, the
/// whole set moves to the next free number, so the sidecars keep the original's name.
fn copy_in(
    w: &GuardedWriter,
    src: &Source,
    bin: Bin,
    files: &mut Vec<OwnFile>,
    receipts: &mut Vec<CopyReceipt>,
    events: &mut Vec<Event>,
) {
    // The same file that was listed: a second card from the same camera has the same names.
    match std::fs::metadata(&src.path) {
        Ok(m) if m.len() == src.bytes => {}
        _ => {
            tracing::warn!(op = "cull_copy", file = %file_name(&src.path), "missing or another size since the folder was opened");
            events.push(Event::Failed {
                what: file_name(&src.path),
                error: "it is missing or has another size since the folder was opened; not copied"
                    .into(),
            });
            return;
        }
    }
    let base = dest_in(bin, &src.rel, &file_name(&src.path));
    let mut n = 1;
    let original = loop {
        let dest = if n == 1 {
            base.clone()
        } else {
            numbered(&base, n)
        };
        match w.copy_file(&src.path, &dest) {
            Ok(r) => break (dest, r),
            Err(CullError::Exists(_)) if n < 10_000 => n += 1,
            Err(e) => {
                tracing::error!(op = "cull_copy", file = %file_name(&src.path), error = %e.log_text());
                events.push(Event::Failed {
                    what: file_name(&src.path),
                    error: e.log_text(),
                });
                return;
            }
        }
    };
    let (orig_dest, r) = original;
    record(files, events, receipts, bin, Kind::Original, &orig_dest, r);
    for side in &src.sidecars {
        let name = file_name(side);
        let side_base = dest_in(bin, &src.rel, &name);
        let mut dest = if n == 1 {
            side_base
        } else {
            numbered(&side_base, n)
        };
        // An XMP is named after the original's copy, so a numbered original keeps its XMP.
        if is_xmp(side) {
            dest = orig_dest.with_file_name(xmp_name(&orig_dest));
        }
        let kind = if is_xmp(side) {
            Kind::XmpCopy
        } else {
            Kind::Sidecar
        };
        let result = match w.copy_file(side, &dest) {
            Err(CullError::Exists(_)) => w.next_free(&dest).and_then(|d| {
                dest = d;
                w.copy_file(side, &dest)
            }),
            other => other,
        };
        match result {
            Ok(r) => record(files, events, receipts, bin, kind, &dest, r),
            Err(e) => {
                tracing::error!(op = "cull_copy", file = %name, error = %e.log_text());
                events.push(Event::Failed {
                    what: name,
                    error: e.log_text(),
                });
            }
        }
    }
}

fn record(
    files: &mut Vec<OwnFile>,
    events: &mut Vec<Event>,
    receipts: &mut Vec<CopyReceipt>,
    bin: Bin,
    kind: Kind,
    dest: &Path,
    r: CopyReceipt,
) {
    let found = r.status == CopyStatus::AlreadySaved;
    let dest_s = slash(dest);
    events.push(if found {
        Event::AlreadyThere {
            dest: dest_s.clone(),
        }
    } else {
        Event::Copied {
            dest: dest_s.clone(),
            from_disk: r.verified == crate::writer::Verified::FromDisk,
        }
    });
    files.push(OwnFile {
        dest: dest_s,
        bin,
        kind,
        bytes: r.bytes,
        xxh3_128: r.hash_hex(),
        found,
    });
    receipts.push(r);
}

/// Puts the rating and label into the XMP next to the original's copy in `bin`.
fn write_xmp(
    w: &GuardedWriter,
    bin: Bin,
    marks: Marks,
    files: &mut Vec<OwnFile>,
    events: &mut Vec<Event>,
) {
    let want = XmpMarks {
        rating: marks.rating,
        label: marks.label,
    };
    let existing = files
        .iter()
        .position(|f| f.bin == bin && matches!(f.kind, Kind::Xmp | Kind::XmpCopy));
    // Imai's own XMP with nothing left to say: remove it rather than leave an empty one.
    if let Some(i) = existing
        && want == XmpMarks::default()
        && files[i].kind == Kind::Xmp
        && !files[i].found
    {
        let f = files.remove(i);
        if !remove(w, &f, events) {
            files.push(f);
        }
        return;
    }
    let (dest, bytes, expect) = if let Some(i) = existing {
        {
            let f = &files[i];
            if f.found {
                // Not Imai's: leave it, and say so once per reconcile that would change it.
                return;
            }
            let path = w.output_root().join(&f.dest);
            let current = match std::fs::read(&path) {
                Ok(b) => b,
                Err(e) => {
                    events.push(Event::Failed {
                        what: file_name(&path),
                        error: e.to_string(),
                    });
                    return;
                }
            };
            if xmp::read(&current).is_ok_and(|m| m == want) {
                return;
            }
            match xmp::merge(&current, want) {
                Ok(b) => (PathBuf::from(&f.dest), b, f.hash()),
                Err(e) => {
                    events.push(Event::Left {
                        dest: f.dest.clone(),
                        why: e.to_string(),
                    });
                    return;
                }
            }
        }
    } else {
        {
            if want == XmpMarks::default() {
                return;
            }
            let Some(orig) = files
                .iter()
                .find(|f| f.bin == bin && f.kind == Kind::Original)
            else {
                return;
            };
            let orig = PathBuf::from(&orig.dest);
            (orig.with_file_name(xmp_name(&orig)), xmp::fresh(want), None)
        }
    };
    match w.replace_own(&dest, &bytes, expect) {
        Ok((_, hash)) => {
            let dest_s = slash(&dest);
            events.push(Event::Xmp {
                dest: dest_s.clone(),
            });
            let line = OwnFile {
                dest: dest_s,
                bin,
                kind: existing.map_or(Kind::Xmp, |i| files[i].kind),
                bytes: bytes.len() as u64,
                xxh3_128: format!("{hash:032x}"),
                found: false,
            };
            match existing {
                Some(i) => files[i] = line,
                None => files.push(line),
            }
        }
        Err(e) => {
            tracing::error!(op = "cull_xmp", file = %file_name(&dest), error = %e.log_text());
            if let (Some(i), CullError::NotOwn(_)) = (existing, &e) {
                // Changed by another program since: no longer Imai's to update.
                files[i].found = true;
            }
            events.push(Event::Failed {
                what: file_name(&dest),
                error: e.log_text(),
            });
        }
    }
}

/// Removes one of Imai's files. Returns `true` if it is gone or was never Imai's (nothing left
/// to track), `false` if it should be kept as an orphan and tried again.
fn remove(w: &GuardedWriter, f: &OwnFile, events: &mut Vec<Event>) -> bool {
    if f.found {
        events.push(Event::Left {
            dest: f.dest.clone(),
            why: "it was there before Imai".into(),
        });
        return true;
    }
    let Some(hash) = f.hash() else {
        return true;
    };
    match w.remove_own(Path::new(&f.dest), hash) {
        Ok(()) => {
            events.push(Event::Removed {
                dest: f.dest.clone(),
            });
            true
        }
        Err(CullError::NotOwn(_)) => {
            events.push(Event::Left {
                dest: f.dest.clone(),
                why: "it was changed since Imai wrote it".into(),
            });
            true
        }
        Err(e) => {
            tracing::error!(op = "cull_remove", file = %f.dest.rsplit('/').next().unwrap_or_default(), error = %e.log_text());
            events.push(Event::Failed {
                what: f.dest.rsplit('/').next().unwrap_or_default().to_owned(),
                error: e.log_text(),
            });
            false
        }
    }
}
