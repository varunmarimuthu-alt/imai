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
/// The schema written once any photo is sorted into a species folder, so an older Imai does not
/// open the session and forget the folders.
pub const SORTED_SCHEMA_VERSION: u32 = 2;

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

/// Where a photo's copies are, or belong.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    bin: Bin,
    /// The folder inside the bin its subject belongs in, once sorted ("Birds/Indian Pitta").
    folder: Option<String>,
}

impl Place {
    fn holds(&self, f: &OwnFile) -> bool {
        f.bin == self.bin && f.folder == self.folder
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
    /// The species folder it was sorted into, inside the bin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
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
    /// The card file it was copied from (its name), for copies; empty for Imai's own XMP.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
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
    /// The species folder inside `Picks/` it belongs in ("Birds/Indian Pitta"), once sorted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Files in the output folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<OwnFile>,
}

impl PhotoDoc {
    /// The species folder its copy is in now.
    pub fn placed_in(&self) -> Option<String> {
        self.files
            .iter()
            .find(|f| f.bin == Bin::Picks && f.kind == Kind::Original)?
            .folder
            .clone()
    }
}

/// Settings kept with the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SessionSettings {
    /// Copy rejects into `Rejects/` (otherwise rejects are only marked).
    #[serde(default)]
    pub copy_rejects: bool,
    /// Copy the camera's JPEG of the same name beside a RAW too (otherwise only the RAW).
    #[serde(default)]
    pub copy_jpegs: bool,
    /// Which XMP sidecars to write, for the editors the user works with.
    #[serde(default)]
    pub sidecars: Sidecars,
}

/// The XMP sidecars written next to each copy, chosen from the editors in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecars {
    /// `DSC_0001.xmp`: Lightroom, Camera Raw, Bridge, Capture One, darktable (on import),
    /// Photo Mechanic, ON1 and most others.
    #[serde(default = "yes")]
    pub stem: bool,
    /// `DSC_0001.NEF.xmp`: digiKam's default.
    #[serde(default)]
    pub with_extension: bool,
    /// Extra colour-label fields.
    #[serde(default)]
    pub extras: xmp::Extras,
}

fn yes() -> bool {
    true
}

impl Default for Sidecars {
    fn default() -> Self {
        Self {
            stem: true,
            with_extension: false,
            extras: xmp::Extras::default(),
        }
    }
}

impl Sidecars {
    /// The sidecar names for a copy at `original` (output-relative).
    pub fn names(self, original: &Path) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if self.stem {
            v.push(original.with_file_name(xmp_name(original)));
        }
        if self.with_extension {
            let name = format!("{}.xmp", file_name(original));
            v.push(original.with_file_name(name));
        }
        v
    }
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
    /// Marked photos, and photos with files, by photo id (path relative to the opened folder
    /// and size: `DCIM/DSC_0001.NEF|52428800`).
    #[serde(default)]
    pub photos: BTreeMap<String, PhotoDoc>,
    /// Files whose photo is no longer marked but which Imai could not remove (changed since, or
    /// the removal failed): kept so a later reconcile can try again or report them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphans: Vec<OwnFile>,
    /// Since when Imai has been changing the folder; taken out when it is done. Still there when
    /// the file is read again: Imai was stopped in the middle ([`Ledger::recover`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_since: Option<String>,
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
            open_since: None,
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
        if head.schema_version > SORTED_SCHEMA_VERSION {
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

impl crate::book::HasBytes for PhotoDoc {
    fn bytes(&self) -> u64 {
        self.entry.bytes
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

impl Source {
    /// The id it is filed under (relative path and size).
    pub fn id(&self) -> String {
        crate::book::photo_id(&self.rel, self.bytes)
    }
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
    /// Imai's own copy was moved into another folder (sorting).
    Moved {
        /// Output-relative path, where it is now.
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
    /// A new file asked for by the user (the scorecard) was written.
    Exported {
        /// Output-relative path.
        dest: String,
    },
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

/// `Picks/sub/DSC_1.NEF` from the place and the photo's relative path, with the file name
/// replaced; `Picks/Birds/Indian Pitta/DSC_1.NEF` when the photo is sorted.
fn dest_in(at: &Place, rel: &str, name: &str) -> PathBuf {
    let mut p = PathBuf::from(at.bin.dir());
    if let Some(f) = &at.folder {
        p.push(f);
        p.push(name);
        return p;
    }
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
    /// Copies Imai made before it was stopped, whether the session knows them or not: size and
    /// hash by path. Empty unless it was.
    made: std::collections::HashMap<String, (u64, u128)>,
}

/// What [`Ledger::recover`] put right.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recovered {
    /// Copies found under the place they had been moved to.
    pub moved: usize,
    /// Copies that are not there, so they are made again where they are wanted.
    pub gone: usize,
    /// Copies that had two names, of which one went.
    pub twice: usize,
}

impl Ledger {
    /// The ledger for an output folder: its session file if it has one, else an empty one.
    ///
    /// # Errors
    /// [`SessionError`] if the file is newer or damaged; the caller should not write to this
    /// folder then.
    pub fn open(output: &Path, settings: SessionSettings) -> Result<Self, SessionError> {
        Ok(match SessionDoc::load(output)? {
            Some((mut doc, hash)) => {
                doc.photos = crate::book::rekey(std::mem::take(&mut doc.photos));
                Self {
                    doc,
                    on_disk: Some(hash),
                    made: std::collections::HashMap::new(),
                }
            }
            None => Self {
                doc: SessionDoc::new(settings),
                on_disk: None,
                made: std::collections::HashMap::new(),
            },
        })
    }

    /// The session document.
    pub fn doc(&self) -> &SessionDoc {
        &self.doc
    }

    /// Before the first change to the output folder: says so in the session file, for
    /// [`Self::recover`]. Returns whether the file is to be saved.
    pub fn begin(&mut self) -> bool {
        let new = self.doc.open_since.is_none();
        if new {
            self.doc.open_since = Some(crate::writer::utc_now());
        }
        new
    }

    /// Everything is done and recorded. Returns whether the file is to be saved.
    pub fn end(&mut self) -> bool {
        self.doc.open_since.take().is_some()
    }

    /// If Imai was stopped in the middle (killed, or the power went), the session may be older
    /// than the folder: compares the two. A copy that was moved is found again; one that is not
    /// there is no longer recorded, so it is made again where it is wanted, instead of a keeper
    /// missing without a word; one with two names keeps the recorded one. Does nothing otherwise:
    /// what the user takes out of the folder is not put back.
    pub fn recover(&mut self, w: &GuardedWriter) -> Recovered {
        let mut done = Recovered::default();
        let Some(since) = self.doc.open_since.clone() else {
            return done;
        };
        self.made = w.made_since(&since);
        let recorded: std::collections::HashSet<&str> = self
            .doc
            .photos
            .values()
            .flat_map(|p| &p.files)
            .chain(&self.doc.orphans)
            .map(|f| f.dest.as_str())
            .collect();
        // Files the session does not know, by size.
        let mut loose: std::collections::HashMap<u64, Vec<String>> =
            std::collections::HashMap::new();
        for bin in [Bin::Picks, Bin::Rejects] {
            for (path, bytes) in w.files_in(bin.dir()) {
                if !recorded.contains(path.as_str()) {
                    loose.entry(bytes).or_default().push(path);
                }
            }
        }
        let root = w.output_root();
        for (id, p) in &mut self.doc.photos {
            let rel = id.rsplit_once('|').map_or(id.as_str(), |x| x.0).to_owned();
            p.files.retain_mut(|f| {
                if f.found || !in_bins(&f.dest) {
                    return true;
                }
                let unknown = loose.entry(f.bytes).or_default();
                let gone = std::fs::symlink_metadata(root.join(&f.dest))
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                if !gone {
                    unknown.retain(|other| {
                        let second = same_name(&f.dest, other)
                            && w.drop_second_name(Path::new(&f.dest), Path::new(other));
                        done.twice += usize::from(second);
                        if second && let Some(left) = Path::new(other).parent() {
                            w.tidy_empty(left);
                        }
                        !second
                    });
                    return true;
                }
                let found = unknown.iter().position(|other| {
                    same_name(&f.dest, other)
                        && crate::writer::hash_file(&root.join(other)).ok() == f.hash()
                });
                let Some(at) = found.map(|i| unknown.swap_remove(i)) else {
                    done.gone += 1;
                    return false;
                };
                (f.bin, f.folder) = place_of(&at, &rel);
                f.dest = at;
                done.moved += 1;
                true
            });
        }
        done
    }

    /// Whether there is anything to do for a photo: it has marks, or copies, or had them.
    pub fn knows(&self, src: &Source) -> bool {
        self.doc.photos.contains_key(&src.id())
    }

    /// Changes the settings (applied at the next reconcile of each photo).
    pub fn set_settings(&mut self, s: SessionSettings) {
        self.doc.settings = s;
    }

    /// Records a photo's marks (no disk access).
    ///
    /// If the record under this name and size is another photo's (another capture time), that one
    /// is set aside with its copies, never emptied; and if this photo has no marks, nothing
    /// changes at all.
    pub fn set_marks(&mut self, src: &Source, marks: Marks) {
        let id = src.id();
        if self.is_anothers(src) {
            if marks.is_empty() {
                return;
            }
            if let Some(other) = self.doc.photos.remove(&id) {
                let aside = set_aside(src, other.entry.captured.as_deref());
                self.doc.photos.insert(aside, other);
            }
        }
        // This photo's own record may have been set aside for that other one.
        if !self.doc.photos.contains_key(&id)
            && let Some(own) = self
                .doc
                .photos
                .remove(&set_aside(src, src.captured.as_deref()))
        {
            self.doc.photos.insert(id.clone(), own);
        }
        let p = self.doc.photos.entry(id).or_insert_with(|| PhotoDoc {
            entry: Entry {
                bytes: src.bytes,
                captured: None,
                marks: Marks::default(),
            },
            folder: None,
            files: Vec::new(),
        });
        p.entry.bytes = src.bytes;
        // A time once known tells it from other photos: not forgotten if it cannot be read now.
        if src.captured.is_some() {
            p.entry.captured.clone_from(&src.captured);
        }
        p.entry.marks = marks;
    }

    /// Whether the record under this photo's name and size is that of another photo: one taken at
    /// another time. (A camera's counter starts again, and uncompressed RAWs are all one size.)
    fn is_anothers(&self, src: &Source) -> bool {
        self.doc.photos.get(&src.id()).is_some_and(
            |p| matches!((&p.entry.captured, &src.captured), (Some(a), Some(b)) if a != b),
        )
    }

    /// Records the species folder a pick belongs in, or `None` for its usual place (no disk
    /// access). Only for photos with marks.
    ///
    /// A folder already used under another spelling ("tree frog", "Tree frog") keeps that one:
    /// they are the same folder on Windows and on most cards.
    pub fn set_folder(&mut self, id: &str, folder: Option<String>) {
        let folder = folder.map(|f| {
            let key = f.to_lowercase();
            self.doc
                .photos
                .values()
                .flat_map(|p| p.files.iter().filter_map(|f| f.folder.as_ref()))
                .find(|used| used.to_lowercase() == key)
                .cloned()
                .unwrap_or(f)
        });
        if let Some(p) = self.doc.photos.get_mut(id) {
            p.folder = folder;
        }
    }

    /// The species folder the photo's copy is in now, by photo id.
    pub fn placed_in(&self, id: &str) -> Option<String> {
        self.doc.photos.get(id)?.placed_in()
    }

    /// The photo's recorded marks, by photo id.
    pub fn marks(&self, id: &str) -> Marks {
        self.doc
            .photos
            .get(id)
            .map(|p| p.entry.marks)
            .unwrap_or_default()
    }

    /// Makes the output folder match the photo's recorded marks. Returns what was done.
    pub fn reconcile(&mut self, w: &GuardedWriter, src: &Source) -> Vec<Event> {
        if self.is_anothers(src) {
            // This photo has no marks, and those copies are not of it.
            return Vec::new();
        }
        let (raw_only, unwanted) = without_jpegs(src, self.doc.settings.copy_jpegs);
        let src = &raw_only;
        let mut events = Vec::new();
        let id = src.id();
        let marks = self.marks(&id);
        let folder = self.doc.photos.get(&id).and_then(|p| p.folder.clone());
        let mut want = bin_for(marks, self.doc.settings).map(|bin| Place {
            bin,
            folder: folder.filter(|_| bin == Bin::Picks),
        });
        let mut files = self
            .doc
            .photos
            .get_mut(&id)
            .map(|p| std::mem::take(&mut p.files))
            .unwrap_or_default();
        let mut receipts = Vec::new();

        let original_in = |files: &[OwnFile], at: &Place| {
            files
                .iter()
                .find(|f| at.holds(f) && f.kind == Kind::Original)
                .map(|f| PathBuf::from(&f.dest))
        };
        if let Some(at) = want.take() {
            want = Some(self.settle(w, src, at, &mut files, &mut receipts, &mut events));
        }
        if let Some(at) = &want {
            match original_in(&files, at) {
                None => copy_in(w, src, at, &mut files, &mut receipts, &mut events),
                // Sidecars that failed to copy before are tried again.
                Some(orig) => {
                    copy_sidecars(w, src, at, &orig, &mut files, &mut receipts, &mut events);
                }
            }
            // A copy that lands where an orphan of Imai's is (an earlier copy whose removal
            // failed) takes it back as Imai's own, so it is not removed later.
            for f in &mut files {
                if let Some(i) = self
                    .doc
                    .orphans
                    .iter()
                    .position(|o| o.dest == f.dest && o.xxh3_128 == f.xxh3_128)
                {
                    self.doc.orphans.remove(i);
                    f.found = false;
                }
            }
            if original_in(&files, at).is_some() {
                write_xmp(
                    w,
                    at,
                    marks,
                    self.doc.settings.sidecars,
                    &mut files,
                    &mut events,
                );
            }
        }
        self.claim(&mut files);
        // Earlier copies elsewhere (or all, if unmarked): only once the photo is safely
        // in its new bin. If that copy failed, the earlier one stays.
        let placed = want
            .as_ref()
            .is_none_or(|at| original_in(&files, at).is_some());
        let mut kept: Vec<OwnFile> = Vec::with_capacity(files.len());
        // Those that stay first, so the others can be compared with them.
        files.sort_by_key(|f| !want.as_ref().is_some_and(|at| at.holds(f)));
        for f in files {
            let extra = want.is_some()
                && placed
                && f.kind == Kind::Sidecar
                && !f.found
                && unwanted.contains(&(f.from.clone(), f.bytes));
            if !extra && want.as_ref().is_some_and(|at| at.holds(&f)) || !placed {
                kept.push(f);
            } else if extra {
                if !remove(w, &f, &mut events) {
                    self.doc.orphans.push(f);
                }
            } else if let Some(k) = kept
                .iter_mut()
                .find(|k| w.is_same_file(Path::new(&k.dest), Path::new(&f.dest)))
            {
                // The same file under another spelling of its folder: never removed, and still
                // Imai's if it was.
                k.found &= f.found;
            } else if !remove(w, &f, &mut events) {
                self.doc.orphans.push(f);
            }
        }
        if let Some(p) = self.doc.photos.get_mut(&id) {
            p.files = kept;
            if p.files.is_empty() && p.entry.marks.is_empty() {
                self.doc.photos.remove(&id);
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

    /// Copies made just before Imai was stopped, and never recorded, are its own after all.
    fn claim(&self, files: &mut [OwnFile]) {
        for f in files.iter_mut().filter(|f| f.found) {
            let made = self.made.get(&f.dest);
            f.found = made.is_none_or(|&(bytes, hash)| bytes != f.bytes || Some(hash) != f.hash());
        }
    }

    /// Before a photo goes to another folder of its bin: moves Imai's copies there, unless the
    /// user has worked on them, for example edited the sidecar in Lightroom: then the photo stays
    /// with its edits. Returns where it belongs after that.
    fn settle(
        &mut self,
        w: &GuardedWriter,
        src: &Source,
        at: Place,
        files: &mut [OwnFile],
        receipts: &mut Vec<CopyReceipt>,
        events: &mut Vec<Event>,
    ) -> Place {
        let original = |f: &&OwnFile| f.bin == at.bin && f.kind == Kind::Original;
        if files.iter().any(|f| at.holds(f) && original(&f)) {
            return at;
        }
        let Some(now) = files.iter().find(original).map(|f| Place {
            bin: f.bin,
            folder: f.folder.clone(),
        }) else {
            return at;
        };
        if adopt_moved(w, src, &now, &at, files) {
            return at;
        }
        let recorded = |dest: &str| {
            self.doc
                .photos
                .values()
                .flat_map(|p| &p.files)
                .chain(&self.doc.orphans)
                .chain(files.iter())
                .any(|f| f.dest == dest)
        };
        if let Some((dest, why)) = worked_on(w, &now, files, &recorded) {
            events.push(Event::Left { dest, why });
            if let Some(p) = self.doc.photos.get_mut(&src.id()) {
                p.folder.clone_from(&now.folder);
            }
            return now;
        }
        // Imai's own copies, as they were made: moved, not copied again.
        move_in(w, src, &now, &at, files, receipts, events);
        at
    }

    /// Tries again to remove orphaned files (Imai's, whose photo is no longer marked).
    pub fn retry_orphans(&mut self, w: &GuardedWriter) -> Vec<Event> {
        let mut events = Vec::new();
        let orphans = std::mem::take(&mut self.doc.orphans);
        for f in orphans {
            // Never one a photo's record refers to now.
            let live = self
                .doc
                .photos
                .values()
                .any(|p| p.files.iter().any(|x| x.dest == f.dest));
            if live {
                continue;
            }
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
        // A drive that was pulled out: not a session somebody changed.
        std::fs::symlink_metadata(w.output_root())
            .map_err(crate::writer::io_err("create", w.output_root()))?;
        let sorted = self
            .doc
            .photos
            .values()
            .any(|p| p.folder.is_some() || p.files.iter().any(|f| f.folder.is_some()));
        self.doc.schema_version = if sorted {
            SORTED_SCHEMA_VERSION
        } else {
            SCHEMA_VERSION
        };
        let (_, hash) =
            w.replace_own(Path::new(SESSION_FILE), &self.doc.to_json(), self.on_disk)?;
        self.on_disk = Some(hash);
        Ok(())
    }
}

/// Whether two copies have the same name, whatever folder they are in and whatever number they
/// got there (`DSC_1.NEF`, `DSC_1-2.NEF`).
fn same_name(a: &str, b: &str) -> bool {
    let plain = |p: &str| {
        let name = p.rsplit('/').next().unwrap_or_default().to_lowercase();
        let (stem, ext) = name.split_once('.').unwrap_or((&name, ""));
        let stem = match stem.rsplit_once('-') {
            Some((s, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => s,
            _ => stem,
        };
        format!("{stem}.{ext}")
    };
    plain(a) == plain(b)
}

/// The bin and the species folder of a copy at `dest`, of the photo at `rel` on the card.
fn place_of(dest: &str, rel: &str) -> (Bin, Option<String>) {
    let bin = if dest.starts_with(&format!("{}/", Bin::Rejects.dir())) {
        Bin::Rejects
    } else {
        Bin::Picks
    };
    let dir = |p: &str| p.rsplit_once('/').map_or("", |x| x.0).to_owned();
    let inside = dir(dest.split_once('/').map_or("", |x| x.1));
    let usual = inside.to_lowercase() == dir(rel).to_lowercase();
    (bin, (!usual).then_some(inside))
}

/// Where the record of a photo is kept while another of the same name and size, taken at another
/// time, has its place.
fn set_aside(src: &Source, captured: Option<&str>) -> String {
    let rel = format!("{} ({})", src.rel, captured.unwrap_or_default());
    crate::book::photo_id(&rel, src.bytes)
}

/// Why a photo's copy at `at` should stay there, if it should: the file, and why. The user has
/// worked on it: a sidecar holds other bytes, the photo is gone or of another size, or another
/// program has put its own file beside it (Lightroom's XMP, darktable's or `RawTherapee`'s
/// sidecar), which would be left behind.
fn worked_on(
    w: &GuardedWriter,
    at: &Place,
    files: &[OwnFile],
    recorded: &dyn Fn(&str) -> bool,
) -> Option<(String, String)> {
    let changed = files.iter().filter(|f| at.holds(f)).find(|f| {
        let path = w.output_root().join(&f.dest);
        match f.kind {
            Kind::Xmp | Kind::XmpCopy => {
                f.found || crate::writer::hash_file(&path).ok() != f.hash()
            }
            Kind::Original | Kind::Sidecar => {
                std::fs::metadata(&path).map_or(true, |m| m.len() != f.bytes)
            }
        }
    });
    if let Some(f) = changed {
        let why = "it was changed since Imai wrote it, so the photo stays where it is";
        return Some((f.dest.clone(), why.into()));
    }
    let original = files
        .iter()
        .find(|f| at.holds(f) && f.kind == Kind::Original)?;
    let (dir, name) = original.dest.rsplit_once('/')?;
    let stem = Path::new(name)
        .file_stem()?
        .to_string_lossy()
        .to_lowercase()
        + ".";
    std::fs::read_dir(w.output_root().join(dir))
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().starts_with(&stem))
        .map(|n| format!("{dir}/{n}"))
        .find(|dest| !recorded(dest))
        .map(|dest| {
            let why = "it belongs to a photo Imai was to move, so both stay where they are";
            (dest, why.into())
        })
}

/// Finds copies that were moved to `at` just before a crash, so the session still names their
/// earlier place: gone from there, and here with the same contents. Records them here.
fn adopt_moved(
    w: &GuardedWriter,
    src: &Source,
    now: &Place,
    at: &Place,
    files: &mut [OwnFile],
) -> bool {
    let on_disk = |dest: &Path| w.output_root().join(dest);
    let Some(original) = files
        .iter()
        .find(|f| now.holds(f) && f.kind == Kind::Original && !f.found)
        .cloned()
    else {
        return false;
    };
    if std::fs::symlink_metadata(on_disk(Path::new(&original.dest))).is_ok() {
        return false;
    }
    let base = dest_in(at, &src.rel, &file_name(&src.path));
    let Some(found) = std::iter::once(base.clone())
        .chain((2..10_000).map(|n| numbered(&base, n)))
        .take_while(|d| on_disk(d).is_file())
        .find(|d| {
            std::fs::metadata(on_disk(d)).is_ok_and(|m| m.len() == original.bytes)
                && crate::writer::hash_file(&on_disk(d)).ok() == original.hash()
        })
    else {
        return false;
    };
    let (old_stem, new_stem) = (stem_of(&original.dest), stem_of(&slash(&found)));
    for f in files.iter_mut().filter(|f| now.holds(f) && !f.found) {
        let name = f.dest.rsplit('/').next().unwrap_or_default();
        let Some(rest) = name.strip_prefix(old_stem.as_str()) else {
            continue;
        };
        let to = found.with_file_name(format!("{new_stem}{rest}"));
        if crate::writer::hash_file(&on_disk(&to)).ok() == f.hash() {
            f.dest = slash(&to);
            f.folder.clone_from(&at.folder);
        }
    }
    tracing::info!(
        op = "cull_move",
        "found a copy moved before Imai last stopped"
    );
    true
}

/// Moves Imai's own copies of a photo from one folder of its bin to another: the original first,
/// then its sidecars under the same name. What cannot be moved is left for the caller, which
/// copies it afresh and then removes the earlier one.
fn move_in(
    w: &GuardedWriter,
    src: &Source,
    now: &Place,
    at: &Place,
    files: &mut [OwnFile],
    receipts: &mut Vec<CopyReceipt>,
    events: &mut Vec<Event>,
) {
    let Some(i) = files
        .iter()
        .position(|f| now.holds(f) && f.kind == Kind::Original && !f.found)
    else {
        return;
    };
    let old_stem = stem_of(&files[i].dest);
    // The card's own name again: a number was only for the folder it leaves.
    let base = dest_in(at, &src.rel, &file_name(&src.path));
    let mut dest = base.clone();
    let mut n = 1;
    loop {
        match put(w, &mut files[i], at, &dest, receipts, events) {
            Ok(()) => break,
            Err(CullError::Exists(_)) if n < 10_000 => {
                n += 1;
                dest = numbered(&base, n);
            }
            Err(e) => {
                tracing::warn!(op = "cull_move", file = %file_name(&src.path), error = %e.log_text(), "copying instead");
                return;
            }
        }
    }
    let new_stem = stem_of(&slash(&dest));
    for f in files.iter_mut().filter(|f| now.holds(f) && !f.found) {
        let name = f.dest.rsplit('/').next().unwrap_or_default();
        let Some(rest) = name.strip_prefix(old_stem.as_str()) else {
            continue;
        };
        let to = dest.with_file_name(format!("{new_stem}{rest}"));
        if let Err(e) = put(w, f, at, &to, receipts, events) {
            tracing::warn!(op = "cull_move", error = %e.log_text(), "a sidecar is copied instead");
        }
    }
}

fn stem_of(dest: &str) -> String {
    Path::new(dest)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Moves one of Imai's files and its record.
fn put(
    w: &GuardedWriter,
    f: &mut OwnFile,
    at: &Place,
    to: &Path,
    receipts: &mut Vec<CopyReceipt>,
    events: &mut Vec<Event>,
) -> Result<(), CullError> {
    if !in_bins(&f.dest) {
        return Err(CullError::NotOwn(w.output_root().join(&f.dest)));
    }
    w.move_own(Path::new(&f.dest), to, f.bytes)?;
    if let Some(left) = Path::new(&f.dest).parent() {
        w.tidy_empty(left);
    }
    f.dest = slash(to);
    f.folder.clone_from(&at.folder);
    events.push(Event::Moved {
        dest: f.dest.clone(),
    });
    if let Some(hash) = f.hash() {
        // The checksum list names where each copy is now.
        receipts.push(CopyReceipt {
            final_path: w.output_root().join(&f.dest),
            bytes: f.bytes,
            xxh3_128: hash,
            verified: crate::writer::Verified::Moved,
            status: CopyStatus::Copied,
        });
    }
    Ok(())
}

/// Only ever inside `Picks/` or `Rejects/`: a hand-edited session cannot point elsewhere.
fn in_bins(dest: &str) -> bool {
    [Bin::Picks, Bin::Rejects]
        .iter()
        .any(|b| dest.starts_with(&format!("{}/", b.dir())))
}

/// Copies the original and its sidecars into place. On a name taken by a different file, the
/// whole set moves to the next free number, so the sidecars keep the original's name.
fn copy_in(
    w: &GuardedWriter,
    src: &Source,
    at: &Place,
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
    let base = dest_in(at, &src.rel, &file_name(&src.path));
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
    record(
        files,
        events,
        receipts,
        (at, Kind::Original, &file_name(&src.path)),
        &orig_dest,
        r,
    );
    copy_sidecars(w, src, at, &orig_dest, files, receipts, events);
}

/// Where a sidecar's copy goes: next to the original's copy, following its number
/// (`DSC_1-3.NEF` → `DSC_1-3.JPG`). An XMP is named after the original's copy in its own form:
/// `DSC_1.NEF.xmp` (digiKam, darktable) stays so, `DSC_1.xmp` likewise.
fn sidecar_dest(src: &Source, orig_dest: &Path, side: &Path) -> PathBuf {
    if is_xmp(side) {
        let ext_style = side
            .file_stem()
            .is_some_and(|s| Path::new(s).extension().is_some());
        return if ext_style {
            orig_dest.with_file_name(format!("{}.xmp", file_name(orig_dest)))
        } else {
            orig_dest.with_file_name(xmp_name(orig_dest))
        };
    }
    if file_name(orig_dest) == file_name(&src.path) {
        return orig_dest.with_file_name(file_name(side));
    }
    let stem = orig_dest
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = side
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    orig_dest.with_file_name(format!("{stem}{ext}"))
}

/// Copies the photo's sidecars that are not in `bin` yet (all of them after a new copy; any
/// that failed before, on a later reconcile).
fn copy_sidecars(
    w: &GuardedWriter,
    src: &Source,
    at: &Place,
    orig_dest: &Path,
    files: &mut Vec<OwnFile>,
    receipts: &mut Vec<CopyReceipt>,
    events: &mut Vec<Event>,
) {
    for side in &src.sidecars {
        let name = file_name(side);
        if files.iter().any(|f| at.holds(f) && f.from == name) {
            continue;
        }
        let mut dest = sidecar_dest(src, orig_dest, side);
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
            Ok(r) => record(files, events, receipts, (at, kind, &name), &dest, r),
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
    (at, kind, from): (&Place, Kind, &str),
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
        bin: at.bin,
        folder: at.folder.clone(),
        kind,
        bytes: r.bytes,
        xxh3_128: r.hash_hex(),
        found,
        from: from.to_owned(),
    });
    receipts.push(r);
}

/// Puts the rating and label into each XMP sidecar the chosen editors read, next to the
/// original's copy in `bin`, and removes Imai's own sidecars under names no longer chosen.
fn write_xmp(
    w: &GuardedWriter,
    at: &Place,
    marks: Marks,
    sidecars: Sidecars,
    files: &mut Vec<OwnFile>,
    events: &mut Vec<Event>,
) {
    let Some(orig) = files
        .iter()
        .find(|f| at.holds(f) && f.kind == Kind::Original)
        .map(|f| PathBuf::from(&f.dest))
    else {
        return;
    };
    let targets: Vec<String> = sidecars.names(&orig).iter().map(|p| slash(p)).collect();
    for t in &targets {
        write_one(w, at, marks, sidecars.extras, t, files, events);
    }
    // Imai's own sidecar under a name no longer chosen (the editor setting changed).
    let stale: Vec<usize> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            at.holds(f) && f.kind == Kind::Xmp && !f.found && !targets.contains(&f.dest)
        })
        .map(|(i, _)| i)
        .collect();
    for i in stale.into_iter().rev() {
        let f = files.remove(i);
        if !remove(w, &f, events) {
            files.push(f);
        }
    }
}

/// One sidecar at `dest`: merged into the file there if Imai has one (its own or copied from
/// the card), written fresh otherwise, removed if Imai's own and nothing is left to say.
#[allow(clippy::too_many_lines)] // one sidecar from start to finish; split, the cases hide
fn write_one(
    w: &GuardedWriter,
    at: &Place,
    marks: Marks,
    extras: xmp::Extras,
    dest: &str,
    files: &mut Vec<OwnFile>,
    events: &mut Vec<Event>,
) {
    let want = XmpMarks {
        rating: marks.rating,
        label: marks.label,
    };
    let existing = files
        .iter()
        .position(|f| at.holds(f) && matches!(f.kind, Kind::Xmp | Kind::XmpCopy) && f.dest == dest);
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
    let (bytes, expect) = if let Some(i) = existing {
        let f = &files[i];
        if f.found {
            // Not Imai's: leave it.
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
        let extras = xmp::Extras {
            clear_unchosen: f.kind == Kind::Xmp,
            ..extras
        };
        match xmp::merge_with(&current, want, extras) {
            // Unchanged: nothing to write.
            Ok(b) if b == current => return,
            Ok(b) => (b, f.hash()),
            Err(e) => {
                events.push(Event::Left {
                    dest: f.dest.clone(),
                    why: e.to_string(),
                });
                return;
            }
        }
    } else {
        if want == XmpMarks::default() {
            return;
        }
        (xmp::fresh_with(want, extras), None)
    };
    let dest_path = PathBuf::from(dest);
    match w.replace_own(&dest_path, &bytes, expect) {
        Ok((_, hash)) => {
            events.push(Event::Xmp {
                dest: dest.to_owned(),
            });
            let line = OwnFile {
                dest: dest.to_owned(),
                bin: at.bin,
                folder: at.folder.clone(),
                kind: existing.map_or(Kind::Xmp, |i| files[i].kind),
                bytes: bytes.len() as u64,
                xxh3_128: format!("{hash:032x}"),
                found: false,
                from: existing.map(|i| files[i].from.clone()).unwrap_or_default(),
            };
            match existing {
                Some(i) => files[i] = line,
                None => files.push(line),
            }
        }
        Err(CullError::Exists(_)) if existing.is_none() => {
            // Another program's sidecar under this name: recorded as found, left alone.
            events.push(Event::Left {
                dest: dest.to_owned(),
                why: "another program's sidecar is already there".into(),
            });
            files.push(OwnFile {
                dest: dest.to_owned(),
                bin: at.bin,
                folder: at.folder.clone(),
                kind: Kind::Xmp,
                bytes: 0,
                xxh3_128: String::new(),
                found: true,
                from: String::new(),
            });
        }
        Err(e) => {
            tracing::error!(op = "cull_xmp", file = %file_name(&dest_path), error = %e.log_text());
            if let (Some(i), CullError::NotOwn(_)) = (existing, &e) {
                // Changed by another program since: no longer Imai's to update.
                files[i].found = true;
            }
            events.push(Event::Failed {
                what: file_name(&dest_path),
                error: e.log_text(),
            });
        }
    }
}

/// The photo with what is to be copied of it, and the JPEGs that are not: those whose originals
/// are still where they were (name and size), so that Imai's copies of them can go.
fn without_jpegs(src: &Source, copy_jpegs: bool) -> (Source, Vec<(String, u64)>) {
    let mut raw_only = src.clone();
    if copy_jpegs {
        return (raw_only, Vec::new());
    }
    // The photo picked is the RAW. An XMP of its goes with it all the same.
    raw_only.sidecars.retain(|s| is_xmp(s));
    let unwanted = src
        .sidecars
        .iter()
        .filter(|s| !is_xmp(s))
        .filter_map(|s| {
            let there = std::fs::metadata(s)
                .ok()
                .filter(std::fs::Metadata::is_file)?;
            Some((file_name(s), there.len()))
        })
        .collect();
    (raw_only, unwanted)
}

/// Removes one of Imai's files. Returns `true` if it is gone or was never Imai's (nothing left
/// to track), `false` if it should be kept as an orphan and tried again.
fn remove(w: &GuardedWriter, f: &OwnFile, events: &mut Vec<Event>) -> bool {
    if !in_bins(&f.dest) {
        events.push(Event::Left {
            dest: f.dest.clone(),
            why: "it is outside Picks and Rejects".into(),
        });
        return true;
    }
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
            if let Some(left) = Path::new(&f.dest).parent() {
                w.tidy_empty(left);
            }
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
