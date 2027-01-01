// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling in the app: the marks book, the writer thread for the output folder, filters,
//! counts, the status line, and the small record that remembers each opened folder's output.
//!
//! - The marks (decision, rating, label) and undo live in [`imai_cull::book::Book`] on the UI
//!   thread, so keys answer at once.
//! - Each change is sent to the output folder's writer thread ([`imai_cull::worker`]), which
//!   copies, removes and writes XMP sidecars and the session file `imai-session.json` there,
//!   and reports every write back to the status line.
//! - Until an output folder is chosen, marks are kept in the opened folder's record in Imai's
//!   settings folder (`sessions/session-<hash>.json`, through [`crate::storage`]), which also
//!   remembers the output, so reopening the folder resumes there.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use imai_cull::book::{Book, Change, Edit, Entry, PhotoKey};
pub use imai_cull::book::{Decision, Marks};
pub use imai_cull::ledger::Sidecars;
use imai_cull::ledger::{Event, SessionSettings, Source};
pub use imai_cull::worker::SaveMode;
use imai_cull::worker::{Command, CullWorker, Report};
pub use imai_cull::xmp::Label;
use serde::{Deserialize, Serialize};

use crate::library::Photo;

/// The record kept for an opened folder in Imai's settings folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pointer {
    /// The opened folder.
    pub root: String,
    /// The output folder its session lives in, once chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Marks, kept here too so none are lost before an output is chosen or while it is away.
    #[serde(default)]
    pub marks: BTreeMap<String, Entry>,
    /// Photos unmarked here and not yet sent to the output folder's writer (the drive was
    /// away): their old marks in the output's session must not come back.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub cleared: std::collections::BTreeSet<String>,
    /// What was culled here before, when the folder is on a card: every card has the same drive
    /// letter, and the keepers of one never go to the folder of another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<Earlier>,
    /// Imai 2.0-alpha.3 kept decisions here as `photos`; read once and carried over.
    #[serde(default, skip_serializing)]
    photos: BTreeMap<String, OldEntry>,
}

/// Another card that was culled at the same place.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Earlier {
    /// Where its keepers are.
    #[serde(default)]
    pub output: Option<String>,
    /// Its marks.
    #[serde(default)]
    pub marks: BTreeMap<String, Entry>,
    /// Unmarked there, and not yet sent to the output folder.
    #[serde(default)]
    pub cleared: std::collections::BTreeSet<String>,
}

/// So many photos of a cull are looked for on a card.
const LOOKED_FOR: usize = 50;

/// So many earlier cards are remembered.
const EARLIER: usize = 20;

impl Earlier {
    fn is_empty(&self) -> bool {
        self.output.is_none() && self.marks.is_empty() && self.cleared.is_empty()
    }

    /// How many of its photos are on the card: among the photos opened (`ids`), or else, of the
    /// first few, there on the drive (`on_card`), only not shown, such as the JPEG of a RAW file.
    fn on(
        &self,
        ids: &std::collections::HashSet<String>,
        on_card: &impl Fn(&str) -> bool,
    ) -> usize {
        let all = || self.marks.keys().chain(&self.cleared);
        match all().filter(|id| ids.contains(*id)).count() {
            0 => all().take(LOOKED_FOR).filter(|id| on_card(id)).count(),
            n => n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct OldEntry {
    bytes: u64,
    decision: Option<Decision>,
}

/// The record's file name for a folder: a hash of its path, so names stay plain.
pub fn record_name(root: &Path) -> String {
    let h = xxhash_rust::xxh3::xxh3_64(root.to_string_lossy().as_bytes());
    format!("session-{h:016x}.json")
}

impl Pointer {
    /// Parses a saved record for `root`; anything unreadable or for another folder is ignored.
    pub fn parse(root: &Path, saved: Option<&[u8]>) -> Self {
        let mut p = saved
            .and_then(|b| serde_json::from_slice::<Self>(b).ok())
            .filter(|p| p.root == root.to_string_lossy())
            .unwrap_or_else(|| Self {
                root: root.to_string_lossy().into_owned(),
                ..Self::default()
            });
        p.marks = imai_cull::book::rekey(std::mem::take(&mut p.marks));
        for (rel, old) in std::mem::take(&mut p.photos) {
            if let Some(d) = old.decision {
                p.marks
                    .entry(imai_cull::book::photo_id(&rel, old.bytes))
                    .or_insert(Entry {
                        bytes: old.bytes,
                        captured: None,
                        marks: Marks {
                            decision: Some(d),
                            ..Marks::default()
                        },
                    });
            }
        }
        p
    }

    /// Goes on with what belongs to the card that is in, by the photos (`ids`) on it: the marks
    /// and the output folder of the last one stay its own. Whether it is another card than the
    /// last time.
    pub fn for_card(
        &mut self,
        ids: &std::collections::HashSet<String>,
        on_card: impl Fn(&str) -> bool,
    ) -> bool {
        let last = Earlier {
            output: self.output.take(),
            marks: std::mem::take(&mut self.marks),
            cleared: std::mem::take(&mut self.cleared),
        };
        let here = last.on(ids, &on_card);
        let best = self.earlier.iter().enumerate();
        let best = best
            .map(|(i, e)| (e.on(ids, &on_card), i))
            .filter(|(n, _)| *n > here)
            .max();
        // An empty card says nothing about whose it is.
        let same = last.is_empty() || here > 0 || ids.is_empty();
        let now = match best {
            Some((_, i)) => self.earlier.remove(i),
            None if same => {
                (self.output, self.marks, self.cleared) = (last.output, last.marks, last.cleared);
                return false;
            }
            None => Earlier::default(),
        };
        if !last.is_empty() {
            self.earlier.push(last);
            let over = self.earlier.len().saturating_sub(EARLIER);
            self.earlier.drain(..over);
        }
        (self.output, self.marks, self.cleared) = (now.output, now.marks, now.cleared);
        true
    }
}

/// Which photos the filmstrip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// Every photo.
    #[default]
    All,
    /// Neither picked nor rejected.
    Unmarked,
    /// Picks.
    Picks,
    /// Rejects.
    Rejects,
    /// At least this many stars (1–5).
    RatingAtLeast(u8),
    /// This colour label.
    Label(Label),
}

impl Filter {
    /// Whether marks pass.
    pub fn matches(self, m: Marks) -> bool {
        match self {
            Self::All => true,
            Self::Unmarked => m.decision.is_none(),
            Self::Picks => m.decision == Some(Decision::Pick),
            Self::Rejects => m.decision == Some(Decision::Reject),
            Self::RatingAtLeast(n) => m.rating >= n,
            Self::Label(l) => m.label == Some(l),
        }
    }

    /// For the toolbar.
    pub fn name(self) -> String {
        match self {
            Self::All => "All".into(),
            Self::Unmarked => "Unmarked".into(),
            Self::Picks => "Picks".into(),
            Self::Rejects => "Rejects".into(),
            Self::RatingAtLeast(n) => format!("{} or more", stars(n)),
            Self::Label(l) => format!("{} label", l.as_str()),
        }
    }
}

/// `3` → "★★★".
pub fn stars(n: u8) -> String {
    "★".repeat(usize::from(n.min(5)))
}

/// A label's key (6–9; Purple has none).
pub fn label_key(l: Label) -> Option<u8> {
    match l {
        Label::Red => Some(6),
        Label::Yellow => Some(7),
        Label::Green => Some(8),
        Label::Blue => Some(9),
        Label::Purple => None,
    }
}

/// The label for keys 6–9.
pub fn label_for_key(k: u8) -> Option<Label> {
    match k {
        6 => Some(Label::Red),
        7 => Some(Label::Yellow),
        8 => Some(Label::Green),
        9 => Some(Label::Blue),
        _ => None,
    }
}

/// Counts for the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// Photos.
    pub total: usize,
    /// Picks.
    pub picks: usize,
    /// Rejects.
    pub rejects: usize,
    /// Neither.
    pub unmarked: usize,
    /// Shown by the current filter.
    pub shown: usize,
}

/// A photo's capture time as `YYYY-MM-DDTHH:MM:SS`, once its metadata is read.
pub fn captured(p: &Photo) -> Option<String> {
    let t = p
        .meta
        .as_ref()?
        .inspection
        .as_ref()?
        .metadata
        .captured
        .as_ref()?;
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    ))
}

/// The id a photo is filed under (relative path and size).
pub fn photo_id(p: &Photo) -> String {
    imai_cull::book::photo_id(&p.rel, p.bytes)
}

/// Which file a photo is, for the marks book.
pub fn key(p: &Photo) -> PhotoKey {
    PhotoKey {
        rel: p.rel.clone(),
        bytes: p.bytes,
        captured: captured(p),
    }
}

/// The card files of a photo, for the writer.
pub fn source(p: &Photo) -> Source {
    Source {
        rel: p.rel.clone(),
        path: p.path.clone(),
        bytes: p.bytes,
        captured: captured(p),
        sidecars: p.sidecar.iter().chain(&p.xmp).cloned().collect(),
    }
}

/// One line of the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    /// The text.
    pub text: String,
    /// A failure (shown until dismissed).
    pub failure: bool,
}

/// What a batch save did, for its summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// The output folder.
    pub output: PathBuf,
    /// Files copied and verified now.
    pub copied: usize,
    /// Files already there, identical.
    pub already: usize,
    /// Of those copied, verified only through the file cache.
    pub cache_verified: Vec<String>,
    /// Imai's earlier copies removed (photos moved or unmarked).
    pub removed: usize,
    /// Imai's copies moved into other folders.
    pub moved: usize,
    /// XMP sidecars written.
    pub xmp: usize,
    /// Failures, with why.
    pub failed: Vec<(String, String)>,
    /// Files left alone (changed since, or found there).
    pub left: Vec<(String, String)>,
    /// The input is a removable card.
    pub card: bool,
    /// Stopped before the end.
    pub stopped: bool,
    /// Picks were put into species folders, or taken out: not the end of a cull.
    pub sorted: bool,
}

impl Summary {
    /// The headline.
    pub fn headline(&self) -> String {
        let n = self.copied + self.already;
        if self.sorted && n == 0 {
            let mut s = format!(
                "{} {} moved in {}.",
                thousands(self.moved),
                if self.moved == 1 { "file" } else { "files" },
                self.output.display()
            );
            if !self.failed.is_empty() {
                let _ = write!(s, " {} could not be moved.", thousands(self.failed.len()));
            }
            if self.stopped {
                s.push_str(" Stopped before the end.");
            }
            return s;
        }
        let mut s = format!(
            "{} {} copied and verified to {}",
            thousands(n),
            if n == 1 { "file" } else { "files" },
            self.output.display()
        );
        if self.already > 0 {
            let _ = write!(s, " ({} were already there)", thousands(self.already));
        }
        s.push('.');
        if !self.failed.is_empty() {
            let _ = write!(s, " {} could not be saved.", thousands(self.failed.len()));
        }
        if self.stopped {
            s.push_str(" Stopped before the end.");
        }
        s
    }

    fn add(&mut self, e: &Event) {
        match e {
            Event::Copied { dest, from_disk } => {
                self.copied += 1;
                if !from_disk {
                    self.cache_verified.push(dest.clone());
                }
            }
            Event::AlreadyThere { .. } => self.already += 1,
            Event::Removed { .. } => self.removed += 1,
            Event::Moved { .. } => self.moved += 1,
            Event::Xmp { .. } => self.xmp += 1,
            Event::Left { dest, why } => self.left.push((dest.clone(), why.clone())),
            Event::Failed { what, error } => self.failed.push((what.clone(), error.clone())),
            Event::SessionSaved | Event::Exported { .. } => {}
        }
    }
}

/// 1388 → "1,388".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The status line's text for one writer event.
pub fn describe(e: &Event) -> StatusLine {
    let name = |d: &str| d.rsplit('/').next().unwrap_or(d).to_owned();
    let folder = |d: &str| d.split('/').next().unwrap_or("").to_owned();
    let (text, failure) = match e {
        Event::Copied { dest, from_disk } => (
            format!(
                "Copied {} to {} — verified{}",
                name(dest),
                folder(dest),
                if *from_disk {
                    ""
                } else {
                    " (through the cache)"
                }
            ),
            false,
        ),
        Event::AlreadyThere { dest } => (
            format!("{} is already in {}, identical", name(dest), folder(dest)),
            false,
        ),
        Event::Moved { dest } => {
            let folder = dest.rsplit_once('/').map_or("", |d| d.0);
            (format!("Moved {} to {folder}", name(dest)), false)
        }
        Event::Xmp { dest } => (format!("Wrote rating and label to {}", name(dest)), false),
        Event::Removed { dest } => (
            format!(
                "Removed Imai's earlier copy {} from {}",
                name(dest),
                folder(dest)
            ),
            false,
        ),
        Event::Left { dest, why } => (format!("Left {} as it is: {why}", name(dest)), false),
        Event::SessionSaved => ("Session saved".to_owned(), false),
        Event::Exported { dest } => (format!("Saved the scorecard as {}", name(dest)), false),
        Event::Failed { what, error } => (format!("Could not save {what}: {error}"), true),
    };
    StatusLine { text, failure }
}

/// Culling state for an opened folder.
// The flags are independent facts, not states of one thing.
#[allow(clippy::struct_excessive_bools)]
pub struct Cull {
    /// The marks.
    pub book: Book,
    /// The opened folder's record (marks and where the output is).
    pub pointer: Pointer,
    /// Changed since the record was last written.
    pub dirty: bool,
    worker: Option<CullWorker>,
    /// An output folder being opened on a worker thread.
    attaching: Option<Attaching>,
    /// Photo ids whose marks changed and are not yet sent to the writer.
    unsent: Vec<String>,
    /// An output folder is needed (a mark was made without one): the app asks for it.
    pub needs_output: bool,
    /// Why the output folder could not be opened, if it could not.
    pub output_error: Option<String>,
    /// The last writes, newest last.
    pub status: VecDeque<StatusLine>,
    /// Failures not yet dismissed.
    pub failures: Vec<String>,
    /// When the last write was reported.
    pub last_write: Option<Instant>,
    /// Live or batch.
    pub mode: SaveMode,
    /// Copy rejects too.
    pub copy_rejects: bool,
    /// Copy the camera's JPEG beside a RAW too.
    pub copy_jpegs: bool,
    /// The XMP sidecars to write (from Settings → Image editors).
    pub sidecars: Sidecars,
    /// Marks changed here that no finished save has covered (in live mode the writer covers
    /// them at once, so this only matters in batch mode or without an output folder).
    pub unsaved: bool,
    /// The species folder each sorted pick's copy is in, by photo id.
    pub folders: BTreeMap<String, String>,
    /// A batch save in progress, collecting its summary.
    saving: Option<Summary>,
    /// The summary of the last batch save, to show.
    pub summary: Option<Summary>,
    /// Bumped on every change of marks (to redo the filter).
    pub generation: u64,
    /// Writes reported this session: (copied, XMP written, removed).
    pub totals: (usize, usize, usize),
    /// Commands sent to the writer and not yet finished.
    pending: usize,
    /// The photos are on a card: nothing is written anywhere on it.
    pub on_card: bool,
    /// Whether a folder is on a camera's card (tests put in their own answer).
    pub is_card: fn(&Path) -> bool,
}

/// Status lines kept.
const STATUS_KEPT: usize = 200;

impl Cull {
    /// Culling for a folder, with its record (from the settings folder).
    pub fn new(pointer: Pointer, mode: SaveMode, copy_rejects: bool) -> Self {
        let book = Book::from_entries(pointer.marks.clone());
        let unsent = book
            .entries()
            .keys()
            .chain(&pointer.cleared)
            .cloned()
            .collect();
        Self {
            book,
            pointer,
            dirty: false,
            worker: None,
            attaching: None,
            unsent,
            needs_output: false,
            output_error: None,
            status: VecDeque::new(),
            failures: Vec::new(),
            last_write: None,
            mode,
            copy_rejects,
            copy_jpegs: false,
            sidecars: Sidecars::default(),
            unsaved: false,
            folders: BTreeMap::new(),
            saving: None,
            summary: None,
            generation: 0,
            totals: (0, 0, 0),
            pending: 0,
            on_card: false,
            is_card: imai_raw::media::is_camera_card,
        }
    }

    /// The output folder, if one is open.
    pub fn output(&self) -> Option<&Path> {
        self.worker.as_ref().map(CullWorker::output)
    }

    /// The marks of a photo.
    pub fn marks(&self, p: &Photo) -> Marks {
        self.book.marks(&key(p))
    }

    /// The decision of a photo.
    pub fn decision(&self, p: &Photo) -> Option<Decision> {
        self.marks(p).decision
    }

    fn settings(&self) -> SessionSettings {
        SessionSettings {
            copy_rejects: self.copy_rejects,
            copy_jpegs: self.copy_jpegs,
            sidecars: self.sidecars,
        }
    }

    /// Opens the output folder's session on its writer thread, off the UI thread (a sleeping
    /// drive cannot freeze the window). Until it is open the current output, if any, stays in
    /// use; once open, marks already in the session are taken in (marks made here win, and
    /// unmarks made here stay unmarked) and every mark is sent, so the folder catches up with
    /// anything made while it was away. With `must_exist`, a folder that is not there (a drive
    /// not plugged in) is not created.
    ///
    /// # Errors
    /// Refused while a batch save runs; other failures arrive later in `output_error`.
    pub fn attach(
        &mut self,
        input: &Path,
        output: &Path,
        must_exist: bool,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        let out = output.to_path_buf();
        // The folder that is open already, chosen again: its writer ends first (waited for in
        // `attach_to`), as two would each find the session file changed by the other.
        if self.saving.is_none()
            && self
                .worker
                .as_ref()
                .is_some_and(|w| one_folder(w.output(), output))
        {
            self.close_worker();
        }
        self.attach_to(input, repaint, move || {
            if must_exist && !out.is_dir() {
                Err(unavailable(&out))
            } else {
                Ok(out)
            }
        })
    }

    /// Opens a new folder for this shoot in `home`, called `name`, or "name (2)" if there is one
    /// already: another shoot's keepers are never mixed with these.
    ///
    /// # Errors
    /// As for [`Self::attach`].
    pub fn attach_new(
        &mut self,
        input: &Path,
        home: &Path,
        name: &str,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        let (home, name) = (home.to_path_buf(), name.to_owned());
        self.attach_to(input, repaint, move || {
            // A drive that is not plugged in is not made up for.
            if !home.is_dir() {
                return Err(unavailable(&home));
            }
            let names = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name} ({n})")));
            names
                .map(|n| home.join(n))
                .find(|p| p.symlink_metadata().is_err())
                .ok_or_else(|| unavailable(&home))
        })
    }

    /// Opens the folder that `place` finds, which runs off the UI thread too.
    fn attach_to(
        &mut self,
        input: &Path,
        repaint: Arc<dyn Fn() + Send + Sync>,
        place: impl FnOnce() -> Result<PathBuf, Unavailable> + Send + 'static,
    ) -> Result<(), String> {
        if self.saving.is_some() {
            return Err("wait for the save to finish before changing the output folder".into());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let input = input.to_path_buf();
        let (mode, settings) = (self.mode, self.settings());
        let (on_card, is_card) = (self.on_card, self.is_card);
        let r2 = Arc::clone(&repaint);
        std::thread::Builder::new()
            .name("imai-cull-open".into())
            .spawn(move || {
                let out = match place() {
                    Ok(out) => out,
                    Err((out, e)) => {
                        let _ = tx.send((out, Err(e)));
                        repaint();
                        return;
                    }
                };
                // Before anything is made there.
                if is_on_card(&out, on_card.then_some(input.as_path()), is_card) {
                    let e = imai_cull::worker::StartError {
                        user: format!(
                            "{} is on a card, and Imai writes nothing on cards. Choose a folder \
                             on your computer",
                            out.display()
                        ),
                        log: "the output folder is on a card".to_owned(),
                    };
                    let _ = tx.send((out, Err(e)));
                    repaint();
                    return;
                }
                // A writer for this folder still finishing (the folder was closed a moment
                // ago) must be done before a new one reads the session.
                closers::wait_for(&out);
                let started = CullWorker::start(&input, &out, mode, settings, r2);
                let _ = tx.send((out, started));
                repaint();
            })
            .map_err(|e| e.to_string())?;
        self.attaching = Some(Attaching { rx });
        Ok(())
    }

    /// A mark needs an output folder, and none is open or on its way.
    pub fn asks_for_output(&self) -> bool {
        self.needs_output && !self.is_attaching()
    }

    /// An output folder is being opened.
    pub fn is_attaching(&self) -> bool {
        self.attaching.is_some()
    }

    /// Takes in a finished `attach`.
    fn finish_attach(&mut self, photos: &[Photo]) {
        let Some(a) = &self.attaching else { return };
        let (output, started) = match a.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                // The marks are kept, and choosing the folder again tries again.
                tracing::error!(op = "cull_output", "opening the output folder stopped");
                self.attaching = None;
                let e = "The output folder could not be opened. Choose it again.";
                self.failure(e);
                self.output_error = Some(e.to_owned());
                return;
            }
        };
        self.attaching = None;
        match started {
            Ok((worker, doc)) => {
                self.close_worker();
                self.worker = Some(worker);
                self.pending = 0;
                self.saving = None;
                let cleared = self.pointer.cleared.clone();
                self.book.absorb(doc.entries(), &cleared);
                self.folders = doc
                    .photos
                    .iter()
                    .filter_map(|(id, p)| Some((id.clone(), p.placed_in()?)))
                    .collect();
                self.pointer.output = Some(output.to_string_lossy().into_owned());
                self.needs_output = false;
                self.output_error = None;
                // Every mark here, every unmark here, and photos with copies but no marks.
                let mut ids: Vec<String> = self.book.entries().keys().cloned().collect();
                ids.extend(cleared);
                ids.extend(doc.photos.keys().cloned());
                self.unsent.extend(ids);
                self.flush(photos);
                self.dirty = true;
                self.generation += 1;
                tracing::info!(
                    op = "cull_output",
                    marks = self.book.entries().len(),
                    "output folder opened"
                );
            }
            Err(e) => {
                tracing::error!(op = "cull_output", error = %e.log, "output folder could not be opened");
                // A drive not plugged in is not a failure: the banner says marks are kept.
                if e.log != "the output folder is not available" {
                    self.failure(&format!("{} cannot be used: {}", output.display(), e.user));
                }
                self.output_error = Some(e.user);
            }
        }
    }

    /// Stops the writer thread without blocking: it finishes what was sent on its own thread,
    /// registered so a new writer for the same folder waits for it, Imai waits for it on exit,
    /// and its last failures still reach the status line.
    fn close_worker(&mut self) {
        if let Some(w) = self.worker.take() {
            self.pending = 0;
            closers::close(w);
        }
    }

    /// Waits for the writer to finish everything sent (on exit).
    pub fn finish(&mut self) {
        if let Some(w) = self.worker.take() {
            for r in w.finish() {
                self.report(r);
            }
        }
        closers::join_all();
    }

    /// Waits until the writer has handled everything sent so far (tests).
    pub fn wait_idle_for(&mut self, photos: &[Photo], timeout: std::time::Duration) {
        let end = Instant::now() + timeout;
        while self.attaching.is_some() && Instant::now() < end {
            self.finish_attach(photos);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.wait_idle(end.saturating_duration_since(Instant::now()));
    }

    /// Waits until the writer has handled every command sent so far (tests).
    pub fn wait_idle(&mut self, timeout: std::time::Duration) {
        let end = Instant::now() + timeout;
        while self.pending > 0 {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                break;
            };
            let reports = self
                .worker
                .as_ref()
                .map(|w| w.wait_idle(left))
                .unwrap_or_default();
            if reports.is_empty() {
                break;
            }
            for r in reports {
                self.report(r);
            }
        }
    }

    /// Commands the writer has not finished yet.
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Saves the scorecard's CSV and JSON at the top of the output folder, each under the first
    /// free name. Returns false when no output folder is open.
    pub fn export(&mut self, files: Vec<(String, Vec<u8>)>) -> bool {
        self.send(Command::Export(files))
    }

    fn send(&mut self, c: Command) -> bool {
        let ok = self.worker.as_ref().is_some_and(|w| w.send(c));
        if ok {
            self.pending += 1;
        }
        ok
    }

    /// Applies edits as one undoable action. Returns whether anything changed.
    pub fn apply(&mut self, edits: Vec<(PhotoKey, Edit)>, photos: &[Photo]) -> bool {
        let changes = self.book.apply(edits);
        self.after(&changes, photos)
    }

    /// Undoes the last action; returns the photo to show.
    pub fn undo(&mut self, photos: &[Photo]) -> Option<String> {
        let changes = self.book.undo()?;
        self.after(&changes, photos);
        changes.last().map(|c| c.key.rel.clone())
    }

    /// Redoes the last undone action; returns the photo to show.
    pub fn redo(&mut self, photos: &[Photo]) -> Option<String> {
        let changes = self.book.redo()?;
        self.after(&changes, photos);
        changes.last().map(|c| c.key.rel.clone())
    }

    fn after(&mut self, changes: &[Change], photos: &[Photo]) -> bool {
        if changes.is_empty() {
            return false;
        }
        self.generation += 1;
        self.dirty = true;
        self.unsaved = true;
        for c in changes {
            let id = c.key.id();
            if c.after.is_empty() {
                self.pointer.cleared.insert(id.clone());
            } else {
                self.pointer.cleared.remove(&id);
            }
            self.unsent.push(id);
        }
        if self.worker.is_some() {
            self.flush(photos);
        } else if changes.iter().any(|c| c.after.decision.is_some()) {
            self.needs_output = true;
        }
        true
    }

    /// Sends unsent marks to the writer.
    fn flush(&mut self, photos: &[Photo]) {
        if self.worker.is_none() {
            return;
        }
        let by_id: std::collections::HashMap<String, &Photo> =
            photos.iter().map(|p| (photo_id(p), p)).collect();
        let mut items = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for id in std::mem::take(&mut self.unsent) {
            if !seen.insert(id.clone()) {
                continue;
            }
            match by_id.get(&id) {
                Some(p) => {
                    items.push((source(p), self.marks(p)));
                    self.pointer.cleared.remove(&id);
                }
                // Not in this folder (another card's photo, or hidden by a setting): kept,
                // and never sent, so that photo's copies are left exactly as they are.
                None => self.unsent.push(id),
            }
        }
        if !items.is_empty() {
            self.dirty = true;
        }
        if items.is_empty() {
            return;
        }
        if self.send(Command::Marks(items)) {
            // Live, the writer copies them as they come.
            self.unsaved &= self.mode == SaveMode::Batch;
        } else {
            self.unsaved = true;
            self.failure("the writer stopped; marks are kept and will be saved next time");
        }
    }

    /// Saves now (batch mode's Save): every marked photo, hidden ones included, and every one
    /// that is not marked any more but still has its copy.
    pub fn save_all(&mut self, photos: &[Photo], card: bool) {
        let Some(w) = &self.worker else {
            self.needs_output = true;
            return;
        };
        // The writer knows which of them have marks or copies.
        let sources: Vec<Source> = photos.iter().map(source).collect();
        let listed: std::collections::HashSet<String> = photos.iter().map(photo_id).collect();
        // Sent now; ids of photos not in this folder stay for later.
        self.unsent.retain(|id| !listed.contains(id));
        for id in &listed {
            self.pointer.cleared.remove(id);
        }
        // A Stop pressed for an earlier save does not stop this one.
        w.progress.stop.store(false, Ordering::Relaxed);
        self.saving = Some(Summary {
            output: w.output().to_path_buf(),
            card,
            ..Summary::default()
        });
        // Marks made while it runs set this again.
        self.unsaved = false;
        if !self.send(Command::SaveAll(sources)) {
            self.unsaved = true;
            self.failure("the writer stopped");
        }
    }

    /// Puts picks into their species folders in the output (`None`: back to the usual place),
    /// with the same progress, Stop and summary as a save. Returns false without an output
    /// folder, or while another save runs.
    pub fn sort(&mut self, items: Vec<(Source, Marks, Option<String>)>) -> bool {
        let Some(w) = &self.worker else { return false };
        if self.saving.is_some() || items.is_empty() {
            return false;
        }
        w.progress.stop.store(false, Ordering::Relaxed);
        self.saving = Some(Summary {
            output: w.output().to_path_buf(),
            sorted: true,
            ..Summary::default()
        });
        self.send(Command::Sort(items))
    }

    /// Stops a batch save after the current photo.
    pub fn stop_save(&self) {
        if let Some(w) = &self.worker {
            w.progress.stop.store(true, Ordering::Relaxed);
        }
    }

    /// A batch save is running: (done, total).
    pub fn save_progress(&self) -> Option<(usize, usize)> {
        self.saving.as_ref()?;
        let w = self.worker.as_ref()?;
        Some((
            w.progress.done.load(Ordering::Relaxed),
            w.progress.total.load(Ordering::Relaxed),
        ))
    }

    /// Changes live/batch and copy-rejects.
    pub fn set_mode(&mut self, mode: SaveMode, copy_rejects: bool, photos: &[Photo]) {
        let changed_rejects = copy_rejects != self.copy_rejects;
        let to_live = self.mode == SaveMode::Batch && mode == SaveMode::Live;
        self.mode = mode;
        self.copy_rejects = copy_rejects;
        let settings = self.settings();
        self.send(Command::Settings(mode, settings));
        if to_live {
            // Marks made in batch mode are copied now.
            let marked: Vec<String> = photos
                .iter()
                .filter(|p| !self.marks(p).is_empty())
                .map(photo_id)
                .collect();
            self.unsent.extend(marked);
            self.flush(photos);
        } else if changed_rejects && mode == SaveMode::Live {
            // Rejects are copied in or taken out now.
            let rejects: Vec<String> = photos
                .iter()
                .filter(|p| self.decision(p) == Some(Decision::Reject))
                .map(photo_id)
                .collect();
            self.unsent.extend(rejects);
            self.flush(photos);
        }
    }

    /// Changes which XMP sidecars are written. In live mode every photo with copies is brought
    /// up to date now (new sidecars written, Imai's own under names no longer chosen removed).
    pub fn set_sidecars(&mut self, sidecars: Sidecars, photos: &[Photo]) {
        if sidecars == self.sidecars {
            return;
        }
        self.sidecars = sidecars;
        self.settings_changed(photos);
    }

    /// Changes whether a RAW's JPEG is copied too. Turned on in live mode, the picks' are copied
    /// now; turned off, Imai's copies of them are taken out.
    pub fn set_copy_jpegs(&mut self, on: bool, photos: &[Photo]) {
        if on != self.copy_jpegs {
            self.copy_jpegs = on;
            self.settings_changed(photos);
        }
    }

    /// Tells the writer, and in live mode brings every photo with copies up to date.
    fn settings_changed(&mut self, photos: &[Photo]) {
        let settings = self.settings();
        self.send(Command::Settings(self.mode, settings));
        self.copy_again(photos);
    }

    /// Sends every decided photo again, in live mode: what could not be copied while the card was
    /// out is copied now. Those that are there already are left as they are.
    pub fn copy_again(&mut self, photos: &[Photo]) {
        if self.mode == SaveMode::Live {
            let marked: Vec<String> = photos
                .iter()
                .filter(|p| self.decision(p).is_some())
                .map(photo_id)
                .collect();
            self.unsent.extend(marked);
            self.flush(photos);
        }
    }

    /// Takes in the writer's reports, a finished `attach`, and failures from writers that were
    /// closing. Returns whether anything arrived.
    pub fn poll(&mut self, photos: &[Photo]) -> bool {
        let was_attaching = self.attaching.is_some();
        self.finish_attach(photos);
        let mut any = was_attaching && self.attaching.is_none();
        for text in closers::late_failures() {
            self.failure(&text);
            any = true;
        }
        // Asked first: what it reported before it ended is still taken in.
        let dead = self.worker.as_ref().is_some_and(CullWorker::is_dead);
        let reports = self
            .worker
            .as_ref()
            .map(CullWorker::poll)
            .unwrap_or_default();
        any |= !reports.is_empty();
        for r in reports {
            self.report(r);
        }
        if dead {
            self.writer_died();
            any = true;
        }
        any
    }

    /// The writer ended by itself: no save is waited for any longer, and the output counts as not
    /// open. The marks are kept, and all sent again when it is opened again.
    fn writer_died(&mut self) {
        self.worker = None;
        self.saving = None;
        self.pending = 0;
        self.unsaved = true;
        let why =
            "saving stopped unexpectedly. Your marks are kept: choose the output folder again";
        self.output_error = Some(why.to_owned());
        self.failure(why);
    }

    fn report(&mut self, r: Report) {
        match r {
            Report::Event(e) => {
                if let Some(s) = &mut self.saving {
                    s.add(&e);
                }
                match e {
                    Event::Copied { .. } => self.totals.0 += 1,
                    Event::Xmp { .. } => self.totals.1 += 1,
                    Event::Removed { .. } => self.totals.2 += 1,
                    // Saving the session follows every change; not news on the status line.
                    Event::SessionSaved => return,
                    _ => {}
                }
                let line = describe(&e);
                if line.failure {
                    self.failures.push(line.text.clone());
                }
                self.last_write = Some(Instant::now());
                self.status.push_back(line);
                while self.status.len() > STATUS_KEPT {
                    self.status.pop_front();
                }
            }
            Report::Placed { id, folder } => {
                match folder {
                    Some(f) => self.folders.insert(id, f),
                    None => self.folders.remove(&id),
                };
            }
            Report::SaveDone { stopped } => {
                if let Some(mut s) = self.saving.take() {
                    s.stopped = stopped;
                    if stopped || !s.failed.is_empty() {
                        self.unsaved = true;
                    }
                    self.summary = Some(s);
                }
            }
            Report::Idle => {
                self.pending = self.pending.saturating_sub(1);
            }
        }
    }

    fn failure(&mut self, text: &str) {
        tracing::error!(op = "cull", error = text);
        self.failures.push(text.to_owned());
        self.status.push_back(StatusLine {
            text: text.to_owned(),
            failure: true,
        });
    }

    /// Counts among `photos`, and how many `filter` shows.
    pub fn counts(&self, photos: &[Photo], filter: Filter) -> Counts {
        let mut c = Counts {
            total: photos.len(),
            ..Counts::default()
        };
        for p in photos {
            let m = self.marks(p);
            match m.decision {
                Some(Decision::Pick) => c.picks += 1,
                Some(Decision::Reject) => c.rejects += 1,
                None => c.unmarked += 1,
            }
            if filter.matches(m) {
                c.shown += 1;
            }
        }
        c
    }

    /// The record as JSON.
    pub fn pointer_json(&mut self) -> Vec<u8> {
        self.pointer.marks.clone_from(self.book.entries());
        serde_json::to_vec(&self.pointer).unwrap_or_default()
    }

    /// The last status line, if any.
    pub fn last_status(&self) -> Option<&StatusLine> {
        self.status.back()
    }
}

/// An output folder being opened on a worker thread.
struct Attaching {
    rx: std::sync::mpsc::Receiver<(PathBuf, Started)>,
}

type Started = Result<(CullWorker, imai_cull::ledger::SessionDoc), imai_cull::worker::StartError>;

/// Whether `out`, which may not be there yet, is on the card that is being culled (`open` is the
/// folder opened on it) or on any other camera's card.
fn is_on_card(out: &Path, open: Option<&Path>, is_card: fn(&Path) -> bool) -> bool {
    // As the system names it, so that a link or another spelling leads to the same place.
    let real = out.ancestors().find_map(|a| a.canonicalize().ok());
    let Some(real) = real else { return false };
    let top = open.and_then(|o| o.canonicalize().ok());
    let same = top.is_some_and(|t| real.starts_with(imai_raw::media::top_of_card(&t)));
    same || is_card(&real)
}

/// A folder that is not there, and what to say about it.
type Unavailable = (PathBuf, imai_cull::worker::StartError);

fn unavailable(dir: &Path) -> Unavailable {
    let e = imai_cull::worker::StartError {
        user: format!("{} is not available", dir.display()),
        log: "the output folder is not available".to_owned(),
    };
    (dir.to_path_buf(), e)
}

/// Whether two paths are written alike, but for capitals: then they may be one folder.
fn one_folder(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| {
        let p: PathBuf = p.components().collect();
        p.to_string_lossy().to_lowercase()
    };
    plain(a) == plain(b)
}

/// Writers that are finishing after their folder was closed or another output chosen.
mod closers {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::thread::JoinHandle;

    use imai_cull::ledger::Event;
    use imai_cull::worker::{CullWorker, Report};

    static CLOSING: Mutex<Vec<(PathBuf, JoinHandle<()>)>> = Mutex::new(Vec::new());
    static LATE: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// Lets `w` finish on a thread of its own; failures it reports are kept for the status line.
    pub(super) fn close(w: CullWorker) {
        let out = w.output().to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("imai-cull-close".into())
            .spawn(move || {
                for r in w.finish() {
                    if let Report::Event(e @ Event::Failed { .. }) = r {
                        let text = super::describe(&e).text;
                        if let Ok(mut l) = LATE.lock() {
                            l.push(text);
                        }
                    }
                }
            });
        if let (Ok(h), Ok(mut c)) = (spawned, CLOSING.lock()) {
            c.retain(|(_, h)| !h.is_finished());
            c.push((out, h));
        }
    }

    /// Waits for writers of `output` that are still finishing.
    pub(super) fn wait_for(output: &Path) {
        // They stay in the list until they are done: the folder may be opened twice at once.
        let busy =
            |(p, h): &(PathBuf, JoinHandle<()>)| super::one_folder(p, output) && !h.is_finished();
        while CLOSING.lock().is_ok_and(|c| c.iter().any(busy)) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Waits for every writer still finishing (on exit).
    pub(super) fn join_all() {
        let all: Vec<JoinHandle<()>> = match CLOSING.lock() {
            Ok(mut c) => c.drain(..).map(|(_, h)| h).collect(),
            Err(_) => Vec::new(),
        };
        for h in all {
            let _ = h.join();
        }
    }

    /// Failures reported by finishing writers since the last call.
    pub(super) fn late_failures() -> Vec<String> {
        LATE.lock()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default()
    }
}

impl Drop for Cull {
    fn drop(&mut self) {
        self.close_worker();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_records_carry_their_decisions_over() {
        let root = Path::new("/cards/A");
        let old = br#"{"root":"/cards/A","photos":{"DSC_1.NEF":{"bytes":10,"decision":"Pick","saved":[]},"DSC_2.NEF":{"bytes":11,"decision":null}}}"#;
        let p = Pointer::parse(root, Some(old));
        assert_eq!(p.marks.len(), 1);
        assert_eq!(p.marks["DSC_1.NEF|10"].marks.decision, Some(Decision::Pick));
        // Another folder's record is ignored.
        assert!(
            Pointer::parse(Path::new("/cards/B"), Some(old))
                .marks
                .is_empty()
        );
        // And it writes the new form.
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"marks\"") && !json.contains("\"photos\""));
    }

    #[test]
    fn each_card_finds_its_own_marks_and_folder() {
        let ids = |v: &[&str]| -> std::collections::HashSet<String> {
            v.iter().map(ToString::to_string).collect()
        };
        let mark = |p: &mut Pointer, id: &str, out: &str| {
            p.marks.insert(
                id.into(),
                Entry {
                    bytes: 1,
                    captured: None,
                    marks: Marks::default(),
                },
            );
            p.output = Some(out.into());
        };
        let mut p = Pointer::parse(Path::new("/cards/A"), None);
        assert!(
            !p.for_card(&ids(&["a|1", "b|1"]), |_| false),
            "the first ever"
        );
        mark(&mut p, "a|1", "one");
        assert!(
            !p.for_card(&ids(&["a|1", "new|1"]), |_| false),
            "more was taken on it"
        );
        assert!(
            !p.for_card(&ids(&[]), |_| false),
            "an empty card is nobody's"
        );
        assert!(p.for_card(&ids(&["c|1"]), |_| false));
        assert!(p.marks.is_empty() && p.output.is_none());
        mark(&mut p, "c|1", "two");
        assert!(p.for_card(&ids(&["a|1"]), |_| false));
        assert_eq!(p.output.as_deref(), Some("one"));
        assert!(p.for_card(&ids(&["c|1"]), |_| false));
        assert_eq!(p.output.as_deref(), Some("two"));
        assert_eq!(p.earlier.len(), 1);
        // There, but not shown: the JPEG of a RAW file, or in a folder inside.
        assert!(!p.clone().for_card(&ids(&["z|1"]), |id| id == "c|1"));
        // It lasts, and the oldest go first.
        let saved = serde_json::to_vec(&p).unwrap();
        assert_eq!(Pointer::parse(Path::new("/cards/A"), Some(&saved)), p);
        for i in 0..EARLIER + 5 {
            let id = format!("x{i}|1");
            p.for_card(&ids(&[&id]), |_| false);
            mark(&mut p, &id, &id);
        }
        assert_eq!(p.earlier.len(), EARLIER);
        assert!(!p.earlier.iter().any(|e| e.output.as_deref() == Some("one")));
    }

    #[test]
    fn an_output_folder_that_never_opens_is_said() {
        let marks = Pointer::parse(Path::new("/cards/A"), None);
        let mut c = Cull::new(marks, SaveMode::Live, false);
        let (tx, rx) = std::sync::mpsc::channel();
        c.attaching = Some(Attaching { rx });
        c.finish_attach(&[]);
        assert!(c.is_attaching());
        drop(tx);
        c.finish_attach(&[]);
        assert!(!c.is_attaching() && c.output_error.is_some());
    }

    #[test]
    fn a_writer_that_ended_by_itself_is_not_waited_for() {
        let marks = Pointer::parse(Path::new("/cards/A"), None);
        let mut c = Cull::new(marks, SaveMode::Live, false);
        c.saving = Some(Summary::default());
        c.pending = 3;
        c.writer_died();
        assert!(c.save_progress().is_none() && c.saving.is_none());
        assert_eq!(c.pending(), 0);
        assert!(c.unsaved && c.output().is_none());
        assert_eq!(c.failures.len(), 1, "the user is told");
        assert!(c.output_error.is_some());
    }

    #[test]
    fn filters_and_texts() {
        let m = Marks {
            decision: Some(Decision::Pick),
            rating: 3,
            label: Some(Label::Green),
        };
        assert!(Filter::Picks.matches(m) && !Filter::Rejects.matches(m));
        assert!(Filter::RatingAtLeast(3).matches(m) && !Filter::RatingAtLeast(4).matches(m));
        assert!(Filter::Label(Label::Green).matches(m) && !Filter::Unmarked.matches(m));
        assert_eq!(thousands(1388), "1,388");
        assert_eq!(label_for_key(8), Some(Label::Green));
        assert_eq!(label_key(Label::Blue), Some(9));
        let d = describe(&Event::Copied {
            dest: "Picks/DCIM/DSC_1.NEF".into(),
            from_disk: true,
        });
        assert_eq!(d.text, "Copied DSC_1.NEF to Picks — verified");
        assert!(
            describe(&Event::Failed {
                what: "x".into(),
                error: "y".into()
            })
            .failure
        );
    }
}
