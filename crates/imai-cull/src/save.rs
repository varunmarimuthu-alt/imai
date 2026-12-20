// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving a session's keepers: verified copies, the checksum list, and stopping cleanly when
//! the card goes away.
//!
//! - Every keeper is copied with [`GuardedWriter::copy_file`] (hashed, read back, verified).
//! - A keeper already in the output folder with the same size and hash counts as saved, so
//!   saving again, or resuming after an interrupted save, copies only what is missing.
//! - A different file under a keeper's name is a conflict: it is left alone and reported; the
//!   rest carry on.
//! - Any other failure (a source read error, the card pulled out, a full or read-only drive, a
//!   copy that does not verify) stops the save after the current file. The writer has already
//!   removed that file's temporary copy, so nothing partial or unverified is left; the report
//!   lists what was not copied.
//! - Newly copied keepers are appended to `imai-checksums.csv`, so after a resume the list has
//!   one row per keeper.

use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::writer::{Begun, CopyReceipt, CopyStatus, CullError, GuardedWriter, PendingCopy};

/// One keeper to save: the original file and where it goes, relative to the output folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The original (the RAW, even when only its JPEG could be shown).
    pub src: PathBuf,
    /// Destination relative to the output root, e.g. `Picks/DSC_8172.NEF`.
    pub dest: PathBuf,
}

/// What a save did.
#[derive(Debug, Default)]
pub struct SaveReport {
    /// Copied and verified now.
    pub copied: Vec<CopyReceipt>,
    /// Already in the output folder, identical: nothing written.
    pub already_saved: Vec<CopyReceipt>,
    /// A different file was under the keeper's name; left untouched. The user chooses: skip, or
    /// save under a numbered name.
    pub conflicts: Vec<Job>,
    /// The keepers that failed, and why. The first stopped the save; more than one is possible
    /// because the keeper being written and the one being verified can both fail (an output
    /// drive pulled out, for example).
    pub failed: Vec<(Job, CullError)>,
    /// Keepers not attempted because the save stopped.
    pub not_attempted: Vec<Job>,
    /// The checksum-list error, if writing it failed (the copies themselves are verified).
    pub checksum_error: Option<CullError>,
}

impl SaveReport {
    /// Keepers that are safely in the output folder now.
    pub fn saved(&self) -> usize {
        self.copied.len() + self.already_saved.len()
    }

    /// Keepers that are **not** in the output folder: the failed ones, the ones never tried,
    /// and conflicts.
    pub fn not_copied(&self) -> Vec<&Job> {
        self.failed
            .iter()
            .map(|(j, _)| j)
            .chain(&self.not_attempted)
            .chain(&self.conflicts)
            .collect()
    }

    /// Keepers verified only through the file cache (shown in the save summary).
    pub fn cache_verified(&self) -> Vec<&CopyReceipt> {
        self.copied
            .iter()
            .chain(&self.already_saved)
            .filter(|r| r.verified == crate::writer::Verified::CachedRead)
            .collect()
    }
}

/// Saves `jobs` in order. `stop` is checked before each file, so the user can cancel.
///
/// While one keeper is written, the previous one is read back and verified on a second
/// thread, so verification costs little more than the reading it needs. Nothing gets its final
/// name before it is verified. After a failure no new copy is started; a copy already written
/// is still verified and kept.
pub fn save_keepers(
    writer: &GuardedWriter,
    jobs: &[Job],
    mut stop: impl FnMut() -> bool,
) -> SaveReport {
    let mut results: Vec<(usize, Result<CopyReceipt, CullError>)> = Vec::new();
    let failed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // One copy waits while the next is written: enough to overlap the two.
        let (to_verify, pending) = mpsc::sync_channel::<(usize, PendingCopy)>(1);
        let (done_tx, done) = mpsc::channel::<(usize, Result<CopyReceipt, CullError>)>();
        let verifier_tx = done_tx.clone();
        let failed_ref = &failed;
        scope.spawn(move || {
            // Copies already written are finished even after a failure elsewhere: they are
            // complete and verify on their own.
            for (i, copy) in pending {
                let r = copy.finish();
                // A file that appeared under the name meanwhile is a conflict, like one found
                // before copying: it does not stop the save.
                if matches!(&r, Err(e) if !matches!(e, CullError::Exists(_))) {
                    failed_ref.store(true, Ordering::SeqCst);
                }
                let _ = verifier_tx.send((i, r));
            }
        });
        for (i, job) in jobs.iter().enumerate() {
            if failed.load(Ordering::SeqCst) || stop() {
                break;
            }
            match writer.begin_copy(&job.src, &job.dest) {
                Ok(Begun::Done(r)) => {
                    let _ = done_tx.send((i, Ok(r)));
                }
                Ok(Begun::Pending(p)) => {
                    if to_verify.send((i, p)).is_err() {
                        break;
                    }
                }
                Err(e @ CullError::Exists(_)) => {
                    let _ = done_tx.send((i, Err(e)));
                }
                Err(e) => {
                    failed.store(true, Ordering::SeqCst);
                    let _ = done_tx.send((i, Err(e)));
                    break;
                }
            }
        }
        drop(to_verify);
        drop(done_tx);
        results = done.iter().collect();
    });
    let mut report = assemble(jobs, results);
    if !report.copied.is_empty()
        && let Err(e) = writer.append_checksums(&report.copied)
    {
        tracing::error!(op = "checksum_list", error = %e.log_text(), "checksum list not written");
        report.checksum_error = Some(e);
    }
    report
}

/// Builds the report from each attempted job's result, in job order. Every job ends up in
/// exactly one list: copied, already saved, conflicts, failed, or not attempted.
fn assemble(jobs: &[Job], mut results: Vec<(usize, Result<CopyReceipt, CullError>)>) -> SaveReport {
    results.sort_by_key(|(i, _)| *i);
    let mut report = SaveReport::default();
    let mut handled = vec![false; jobs.len()];
    for (i, r) in results {
        let (Some(job), Some(seen)) = (jobs.get(i), handled.get_mut(i)) else {
            continue;
        };
        *seen = true;
        match r {
            Ok(r) if r.status == CopyStatus::AlreadySaved => report.already_saved.push(r),
            Ok(r) => report.copied.push(r),
            Err(CullError::Exists(_)) => report.conflicts.push(job.clone()),
            Err(e) => {
                tracing::error!(
                    op = "save_keeper",
                    file = %file_name(&job.src),
                    error = %e.log_text(),
                    "keeper not saved; stopping the save"
                );
                report.failed.push((job.clone(), e));
            }
        }
    }
    report.not_attempted = jobs
        .iter()
        .zip(&handled)
        .filter(|(_, h)| !**h)
        .map(|(j, _)| j.clone())
        .collect();
    report
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::Verified;
    use std::io;

    fn job(i: usize) -> Job {
        Job {
            src: PathBuf::from(format!("/card/DSC_{i}.NEF")),
            dest: PathBuf::from(format!("Picks/DSC_{i}.NEF")),
        }
    }

    fn io_fail(i: usize) -> CullError {
        CullError::Io {
            op: "write",
            path: PathBuf::from(format!("/out/.imai-tmp-{i}")),
            source: io::Error::other("drive removed"),
        }
    }

    /// Regression: when the keeper being verified and the one being written both failed (an
    /// output drive pulled out), only the first was reported; the second was in no list, so the
    /// summary did not name it and *Resume saving* did not retry it.
    #[test]
    fn every_failure_is_reported_and_every_job_is_in_one_list() {
        let jobs: Vec<Job> = (0..5).map(job).collect();
        let receipt = CopyReceipt {
            final_path: PathBuf::from("/out/Picks/DSC_0.NEF"),
            bytes: 1,
            xxh3_128: 7,
            verified: Verified::FromDisk,
            status: CopyStatus::Copied,
        };
        // Results arrive out of order from the two threads.
        let results = vec![
            (2, Err(io_fail(2))),
            (0, Ok(receipt)),
            (
                1,
                Err(CullError::VerifyMismatch {
                    src: jobs[1].src.clone(),
                    dest: jobs[1].dest.clone(),
                }),
            ),
        ];
        let r = assemble(&jobs, results);
        assert_eq!(r.copied.len(), 1);
        let failed: Vec<&Job> = r.failed.iter().map(|(j, _)| j).collect();
        assert_eq!(failed, vec![&jobs[1], &jobs[2]], "in job order");
        assert_eq!(r.not_attempted, vec![jobs[3].clone(), jobs[4].clone()]);
        assert_eq!(r.not_copied().len(), 4);
        assert_eq!(r.saved() + r.not_copied().len(), jobs.len());
    }
}
