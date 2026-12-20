// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A culling session: decisions with undo, the session record kept between runs, and saving
//! the keepers on a worker thread.
//!
//! The session record (`sessions/<id>.json` in Imai's settings folder, through
//! [`crate::storage`]) keeps each photo's decision by its path relative to the opened folder,
//! with its size, and the receipt of every keeper saved. It is written on the store's thread.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::library::Photo;

/// A culling decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    /// Keep: copied when saving.
    Pick,
    /// Reject.
    Reject,
}

/// One saved keeper, from its `CopyReceipt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedKeeper {
    /// Path relative to the output folder.
    pub dest: String,
    /// The output folder.
    pub output: String,
    /// Size in bytes.
    pub bytes: u64,
    /// xxHash3-128, hex.
    pub xxh3_128: String,
    /// "disk" or "cache".
    pub verified: String,
}

/// What is kept for one photo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Size when decided, so a different file under the same name is not mistaken for it.
    pub bytes: u64,
    /// The decision, if any.
    pub decision: Option<Decision>,
    /// Receipts of saved copies (the RAW and its JPEG sidecar).
    #[serde(default)]
    pub saved: Vec<SavedKeeper>,
}

/// The session record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The opened folder.
    pub root: String,
    /// By path relative to the folder.
    pub photos: BTreeMap<String, Entry>,
}

/// The session record's file name for a folder: a hash of its path, so names stay plain.
pub fn record_name(root: &Path) -> String {
    let h = xxhash_rust::xxh3::xxh3_64(root.to_string_lossy().as_bytes());
    format!("session-{h:016x}.json")
}

/// Decisions for the photos of one folder, with undo.
#[derive(Debug, Default)]
pub struct Session {
    /// The record (decisions and receipts).
    pub record: Record,
    undo: Vec<(String, u64, Option<Decision>)>,
    /// Changed since the last save of the record.
    pub dirty: bool,
}

impl Session {
    /// A session for `root`, picking up a saved record if one exists.
    pub fn new(root: &Path, saved: Option<&[u8]>) -> Self {
        let record = saved
            .and_then(|b| serde_json::from_slice::<Record>(b).ok())
            .filter(|r| r.root == root.to_string_lossy())
            .unwrap_or_else(|| Record {
                root: root.to_string_lossy().into_owned(),
                photos: BTreeMap::new(),
            });
        Self {
            record,
            undo: Vec::new(),
            dirty: false,
        }
    }

    /// The decision for a photo (only if the file still has the size it had).
    pub fn decision(&self, p: &Photo) -> Option<Decision> {
        self.record
            .photos
            .get(&p.rel)
            .filter(|e| e.bytes == p.bytes)
            .and_then(|e| e.decision)
    }

    /// Sets (or clears) a decision, remembering the old one for undo.
    pub fn decide(&mut self, p: &Photo, d: Option<Decision>) {
        let old = self.decision(p);
        if old == d {
            return;
        }
        self.undo.push((p.rel.clone(), p.bytes, old));
        let e = self.record.photos.entry(p.rel.clone()).or_insert(Entry {
            bytes: p.bytes,
            decision: None,
            saved: Vec::new(),
        });
        e.bytes = p.bytes;
        e.decision = d;
        self.dirty = true;
    }

    /// Undoes the last decision; returns the photo's relative path.
    pub fn undo(&mut self) -> Option<String> {
        let (rel, bytes, old) = self.undo.pop()?;
        if let Some(e) = self.record.photos.get_mut(&rel) {
            e.bytes = bytes;
            e.decision = old;
        }
        self.dirty = true;
        Some(rel)
    }

    /// Counts of picks and rejects among `photos`.
    pub fn counts(&self, photos: &[Photo]) -> (usize, usize) {
        photos
            .iter()
            .fold((0, 0), |(p, r), ph| match self.decision(ph) {
                Some(Decision::Pick) => (p + 1, r),
                Some(Decision::Reject) => (p, r + 1),
                None => (p, r),
            })
    }

    /// Records the receipts of a save. `output` is the folder as the user chose it (kept in
    /// the record); `root` is the writer's resolved output root, which receipts' paths start
    /// with.
    pub fn record_saved(
        &mut self,
        output: &Path,
        root: &Path,
        saved: &[(String, imai_cull::CopyReceipt)],
    ) {
        for (rel, r) in saved {
            let Some(e) = self.record.photos.get_mut(rel) else {
                continue;
            };
            let dest = rel_to(root, &r.final_path);
            let keeper = SavedKeeper {
                dest,
                output: output.to_string_lossy().into_owned(),
                bytes: r.bytes,
                xxh3_128: r.hash_hex(),
                verified: r.verified.as_str().to_owned(),
            };
            if !e.saved.contains(&keeper) {
                e.saved.push(keeper);
            }
        }
        self.dirty = true;
    }

    /// How many of these photos' files (originals and sidecars) have a verified copy in
    /// `output`, from this save or an earlier one.
    pub fn saved_files<'a>(
        &self,
        photos: impl IntoIterator<Item = &'a Photo>,
        output: &Path,
    ) -> usize {
        let output = output.to_string_lossy();
        photos
            .into_iter()
            .filter_map(|p| {
                self.record
                    .photos
                    .get(&p.rel)
                    .filter(|e| e.bytes == p.bytes)
            })
            .map(|e| {
                let mut dests: Vec<&str> = e
                    .saved
                    .iter()
                    .filter(|k| k.output == output)
                    .map(|k| k.dest.as_str())
                    .collect();
                dests.sort_unstable();
                dests.dedup();
                // A photo has at most two files: the original and its JPEG sidecar.
                dests.len().min(2)
            })
            .sum()
    }

    /// The record as JSON.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(&self.record).unwrap_or_default()
    }
}

/// A receipt's path relative to the writer's output root, `/`-separated. Compared by
/// components, so it works with Windows' `\\?\` form of a resolved path, which the folder the
/// user chose does not have.
pub fn rel_to(root: &Path, final_path: &Path) -> String {
    final_path
        .strip_prefix(root)
        .map_or_else(|_| final_path.to_path_buf(), Path::to_path_buf)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The photo (relative path) a receipt belongs to: the job whose destination it is.
pub fn owner_of<'a>(
    owners: &'a [(String, imai_cull::Job)],
    root: &Path,
    final_path: &Path,
) -> Option<&'a str> {
    let rel = final_path.strip_prefix(root).ok()?;
    owners
        .iter()
        .find(|(_, j)| j.dest.as_path() == rel)
        .map(|(owner, _)| owner.as_str())
}

/// The copies a save makes for the picked photos: each RAW (or standalone JPEG) and a RAW's
/// JPEG sidecar, at the same relative path under the output folder.
pub fn jobs_for(photos: &[Photo], session: &Session) -> Vec<(String, imai_cull::Job)> {
    let mut jobs = Vec::new();
    for p in photos {
        if session.decision(p) != Some(Decision::Pick) {
            continue;
        }
        jobs.push((
            p.rel.clone(),
            imai_cull::Job {
                src: p.path.clone(),
                dest: PathBuf::from(&p.rel),
            },
        ));
        if let Some(side) = &p.sidecar {
            let rel_side = Path::new(&p.rel)
                .with_file_name(side.file_name().unwrap_or_default())
                .to_string_lossy()
                .replace('\\', "/");
            jobs.push((
                p.rel.clone(),
                imai_cull::Job {
                    src: side.clone(),
                    dest: PathBuf::from(rel_side),
                },
            ));
        }
    }
    jobs
}

/// What a photo's original looked like when the folder was read: its path and size. Checked
/// again on the save's worker just before copying, so a different card at the same place (a
/// second card from the same camera has the same folder and file names) is never saved in the
/// keepers' place.
pub type Identity = BTreeMap<String, (PathBuf, u64)>;

/// Save jobs with the photo (relative path) each belongs to.
pub type OwnedJobs = Vec<(String, imai_cull::Job)>;

/// The identity of each photo that owns one of `jobs`.
pub fn identity_of<'a>(
    photos: impl IntoIterator<Item = &'a Photo>,
    jobs: &[(String, imai_cull::Job)],
) -> Identity {
    let wanted: std::collections::BTreeSet<&str> = jobs.iter().map(|(o, _)| o.as_str()).collect();
    photos
        .into_iter()
        .filter(|p| wanted.contains(p.rel.as_str()))
        .map(|p| (p.rel.clone(), (p.path.clone(), p.bytes)))
        .collect()
}

/// Splits `jobs` into those whose photo is still the file that was culled and those whose
/// original is missing or has another size now. Runs on the save's worker (it reads the disk).
pub fn check_identity(jobs: OwnedJobs, identity: &Identity) -> (OwnedJobs, OwnedJobs) {
    let mut same: BTreeMap<&str, bool> = BTreeMap::new();
    for (owner, (path, bytes)) in identity {
        let ok = std::fs::metadata(path).is_ok_and(|m| m.len() == *bytes);
        if !ok {
            tracing::warn!(
                op = "save_keepers",
                file = %path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                bytes,
                "keeper is missing or has another size now; not saved"
            );
        }
        same.insert(owner.as_str(), ok);
    }
    // A job whose photo has no identity (it was not in the folder's list) is not held back.
    jobs.into_iter()
        .partition(|(owner, _)| same.get(owner.as_str()).copied().unwrap_or(true))
}

/// A save running on a worker thread.
pub struct SaveTask {
    /// Files done so far.
    pub done: Arc<AtomicUsize>,
    /// Files in this save.
    pub total: usize,
    /// Set to stop after the current file.
    pub stop: Arc<AtomicBool>,
    /// The output folder.
    pub output: PathBuf,
    rx: std::sync::mpsc::Receiver<SaveOutcome>,
}

/// What a finished save reports.
pub struct SaveOutcome {
    /// The output folder, as chosen.
    pub output: PathBuf,
    /// The writer's resolved output root, which receipts' paths start with (`None` if the
    /// save could not start).
    pub root: Option<PathBuf>,
    /// The writer's report, or why the save could not start.
    pub report: Result<imai_cull::SaveReport, String>,
    /// Photo (relative path) for each job that was run, in job order.
    pub owners: Vec<(String, imai_cull::Job)>,
    /// Jobs held back because their photo's original is missing or is another file now.
    pub changed: Vec<(String, imai_cull::Job)>,
}

impl SaveTask {
    /// Starts saving `jobs` from `input` to `output` on a worker thread.
    pub fn start(
        input: PathBuf,
        output: PathBuf,
        jobs: Vec<(String, imai_cull::Job)>,
        identity: Identity,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let done = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let total = jobs.len();
        let (d, s, out) = (Arc::clone(&done), Arc::clone(&stop), output.clone());
        let spawned = std::thread::Builder::new()
            .name("imai-save".into())
            .spawn(move || {
                let (jobs, changed) = check_identity(jobs, &identity);
                let writer = imai_cull::GuardedWriter::new(&input, &out);
                let root = writer.as_ref().ok().map(|w| w.output_root().to_path_buf());
                let report = writer
                    .map_err(|e| {
                        tracing::error!(
                            op = "save_keepers",
                            error = %e.log_text(),
                            "save could not start"
                        );
                        e.to_string()
                    })
                    .map(|w| {
                        let only: Vec<imai_cull::Job> =
                            jobs.iter().map(|(_, j)| j.clone()).collect();
                        imai_cull::save_keepers(&w, &only, || {
                            d.fetch_add(1, Ordering::Relaxed);
                            repaint();
                            s.load(Ordering::Relaxed)
                        })
                    });
                let _ = tx.send(SaveOutcome {
                    output: out,
                    root,
                    report,
                    owners: jobs,
                    changed,
                });
                repaint();
            });
        if let Err(e) = spawned {
            tracing::error!(op = "save_keepers", error = %e, "save thread not started");
        }
        Self {
            done,
            total,
            stop,
            output,
            rx,
        }
    }

    /// The outcome, once finished.
    pub fn poll(&self) -> Option<SaveOutcome> {
        self.rx.try_recv().ok()
    }
}

/// The save summary shown when a save finishes.
#[derive(Debug, Clone)]
pub struct Summary {
    /// The output folder.
    pub output: PathBuf,
    /// Keeper files copied and verified now.
    pub copied: usize,
    /// Keeper files already there, identical.
    pub already: usize,
    /// Files in the opened folder that were not saved (rejects, unmarked, skipped, videos).
    pub only_on_input: usize,
    /// The input is a removable card.
    pub card: bool,
    /// Keeper files verified only through the file cache.
    pub cache_verified: Vec<String>,
    /// Keeper files not copied, with why.
    pub not_copied: Vec<(String, String)>,
    /// Destinations where a different file already exists (skip, or save under a number),
    /// with the photo (relative path) each belongs to.
    pub conflicts: Vec<(String, imai_cull::Job)>,
    /// Why the save could not start, if it could not.
    pub error: Option<String>,
}

impl Summary {
    /// The headline, with numbers.
    pub fn headline(&self) -> String {
        if let Some(e) = &self.error {
            return format!("The keepers were not saved: {e}");
        }
        let n = self.copied + self.already;
        let place = if self.card {
            "on the card"
        } else {
            "in the opened folder"
        };
        let already = if self.already > 0 {
            format!(" ({} were already there)", self.already)
        } else {
            String::new()
        };
        format!(
            "{n} keeper {} copied and verified to {}{already}. {} other {} (rejects, unmarked, \
             skipped files, videos) {} only {place}.",
            if n == 1 { "file" } else { "files" },
            self.output.display(),
            thousands(self.only_on_input),
            if self.only_on_input == 1 {
                "file"
            } else {
                "files"
            },
            if self.only_on_input == 1 { "is" } else { "are" },
        )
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

/// A numbered destination for a conflict: `DSC_1.NEF` → `DSC_1-2.NEF`.
pub fn numbered(dest: &Path, n: u32) -> PathBuf {
    let stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned());
    let ext = dest.extension().map(|s| s.to_string_lossy().into_owned());
    let name = match (stem, ext) {
        (Some(s), Some(e)) => format!("{s}-{n}.{e}"),
        (Some(s), None) => format!("{s}-{n}"),
        _ => format!("file-{n}"),
    };
    dest.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Kind;

    fn photo(rel: &str, bytes: u64, sidecar: bool) -> Photo {
        Photo {
            id: 0,
            path: PathBuf::from("/card").join(rel),
            sidecar: sidecar.then(|| PathBuf::from("/card").join(rel).with_extension("JPG")),
            kind: Kind::Raw,
            name: rel.to_owned(),
            rel: rel.to_owned(),
            bytes,
            meta: None,
        }
    }

    #[test]
    fn decide_undo_and_record_round_trip() {
        let root = Path::new("/card");
        let mut s = Session::new(root, None);
        let a = photo("A.NEF", 10, true);
        let b = photo("B.NEF", 20, false);
        s.decide(&a, Some(Decision::Pick));
        s.decide(&b, Some(Decision::Reject));
        s.decide(&b, Some(Decision::Pick));
        assert_eq!(s.counts(&[a.clone(), b.clone()]), (2, 0));
        assert_eq!(s.undo().as_deref(), Some("B.NEF"));
        assert_eq!(s.decision(&b), Some(Decision::Reject));
        // A different file under the same name does not inherit the decision.
        assert_eq!(s.decision(&photo("A.NEF", 11, false)), None);
        let back = Session::new(root, Some(&s.to_json()));
        assert_eq!(back.decision(&a), Some(Decision::Pick));
        // A record for another folder is ignored.
        assert_eq!(
            Session::new(Path::new("/other"), Some(&s.to_json()))
                .record
                .photos
                .len(),
            0
        );
        let jobs = jobs_for(&[a, b], &s);
        let dests: Vec<_> = jobs.iter().map(|(_, j)| j.dest.clone()).collect();
        assert_eq!(dests, vec![PathBuf::from("A.NEF"), PathBuf::from("A.JPG")]);
    }

    fn receipt(final_path: &str) -> imai_cull::CopyReceipt {
        imai_cull::CopyReceipt {
            final_path: PathBuf::from(final_path),
            bytes: 10,
            xxh3_128: 1,
            verified: imai_cull::Verified::FromDisk,
            status: imai_cull::CopyStatus::Copied,
        }
    }

    /// Regression: receipts were matched to photos by joining the folder as chosen with each
    /// destination, but receipts carry the writer's resolved root (on Windows `\\?\D:\...`,
    /// on Linux any path through a symlink), so nothing matched and no receipt was recorded.
    /// The resolved root is now used, and destinations compare by components.
    #[test]
    fn receipts_match_their_photos_through_the_resolved_root() {
        let root = Path::new("/real/Keepers");
        let owners = vec![
            (
                "sub/A.NEF".to_owned(),
                imai_cull::Job {
                    src: PathBuf::from("/card/sub/A.NEF"),
                    dest: PathBuf::from("sub/A.NEF"),
                },
            ),
            (
                "sub/A.NEF".to_owned(),
                imai_cull::Job {
                    src: PathBuf::from("/card/sub/A.JPG"),
                    dest: PathBuf::from("sub/A.JPG"),
                },
            ),
        ];
        assert_eq!(
            owner_of(&owners, root, Path::new("/real/Keepers/sub/A.JPG")),
            Some("sub/A.NEF")
        );
        assert_eq!(
            owner_of(&owners, root, Path::new("/elsewhere/sub/A.JPG")),
            None
        );
        assert_eq!(
            rel_to(root, Path::new("/real/Keepers/sub/A.JPG")),
            "sub/A.JPG"
        );

        let mut s = Session::new(Path::new("/card"), None);
        let a = photo("sub/A.NEF", 10, true);
        let b = photo("B.NEF", 20, false);
        s.decide(&a, Some(Decision::Pick));
        s.decide(&b, Some(Decision::Pick));
        let chosen = Path::new("/link/Keepers");
        s.record_saved(
            chosen,
            root,
            &[
                ("sub/A.NEF".to_owned(), receipt("/real/Keepers/sub/A.NEF")),
                ("sub/A.NEF".to_owned(), receipt("/real/Keepers/sub/A.JPG")),
            ],
        );
        let saved = &s.record.photos["sub/A.NEF"].saved;
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].dest, "sub/A.NEF");
        assert_eq!(saved[0].output, "/link/Keepers");
        // A later save (a resume) of B adds to what is counted as saved in that folder.
        s.record_saved(
            chosen,
            root,
            &[("B.NEF".to_owned(), receipt("/real/Keepers/B.NEF"))],
        );
        assert_eq!(s.saved_files([&a, &b], chosen), 3);
        assert_eq!(s.saved_files([&a, &b], Path::new("/other")), 0);
    }

    /// Regression: a save (or *Resume saving*) after another card was put in at the same
    /// place copied that card's files under the keepers' names. Jobs whose original is missing
    /// or has another size are now held back, sidecar included.
    #[test]
    fn a_different_file_at_a_keepers_path_is_held_back() {
        let dir = tempfile::tempdir().unwrap();
        let card = dir.path();
        std::fs::write(card.join("A.NEF"), vec![1u8; 10]).unwrap();
        std::fs::write(card.join("A.JPG"), vec![2u8; 5]).unwrap();
        std::fs::write(card.join("B.NEF"), vec![3u8; 20]).unwrap();
        let mk = |rel: &str, bytes: u64| Photo {
            path: card.join(rel),
            sidecar: rel.starts_with('A').then(|| card.join("A.JPG")),
            ..photo(rel, bytes, false)
        };
        // A was 10 bytes when culled; B was 21 (the card now holds another B).
        let (a, b) = (mk("A.NEF", 10), mk("B.NEF", 21));
        let mut s = Session::new(card, None);
        s.decide(&a, Some(Decision::Pick));
        s.decide(&b, Some(Decision::Pick));
        let jobs = jobs_for(&[a.clone(), b.clone()], &s);
        assert_eq!(jobs.len(), 3);
        let identity = identity_of([&a, &b], &jobs);
        let (run, held) = check_identity(jobs, &identity);
        let owners =
            |v: &[(String, imai_cull::Job)]| v.iter().map(|(o, _)| o.clone()).collect::<Vec<_>>();
        assert_eq!(owners(&run), vec!["A.NEF", "A.NEF"]);
        assert_eq!(owners(&held), vec!["B.NEF"]);
        // The card is gone entirely: everything is held.
        drop(dir);
        let (run, held) = check_identity(run, &identity);
        assert_eq!(owners(&run), Vec::<String>::new());
        assert_eq!(held.len(), 2);
    }

    #[test]
    fn summary_text_and_helpers() {
        let s = Summary {
            output: PathBuf::from("D:/Photos/2026-12-20"),
            copied: 142,
            already: 0,
            only_on_input: 1388,
            card: true,
            cache_verified: vec![],
            not_copied: vec![],
            conflicts: vec![],
            error: None,
        };
        assert_eq!(
            s.headline(),
            "142 keeper files copied and verified to D:/Photos/2026-12-20. 1,388 other files \
             (rejects, unmarked, skipped files, videos) are only on the card."
        );
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(
            numbered(Path::new("a/DSC_1.NEF"), 2),
            PathBuf::from("a/DSC_1-2.NEF")
        );
        assert!(record_name(Path::new("/card")).starts_with("session-"));
    }
}
