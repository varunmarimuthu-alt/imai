// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The guarded writer: the only place in Imai that creates files or folders.
//!
//! Rules it enforces (CLAUDE.md, "Data safety"):
//! - the input root is never written, renamed, moved or deleted, and is opened read-only;
//! - the output root may not be, contain, or sit inside the input root, compared both by path
//!   and by folder identity (so case variants on FAT/exFAT cards and bind mounts are caught);
//! - destinations are relative paths of plain, portable names (no `..`, roots, drive prefixes,
//!   `:` streams, Windows device names or characters FAT and Windows refuse);
//! - every folder on the way to a destination is checked after symlinks are resolved, and may
//!   not be the input folder under another path;
//! - files are copied, never moved: written to a temporary name in the destination folder,
//!   flushed with `fsync`, then given their final name;
//! - an existing destination is never overwritten: the final name is taken with a hard link,
//!   which fails if the name exists (check-then-rename only where hard links are unsupported);
//! - a copied file is **verified** before it gets its final name: the source is hashed
//!   (xxHash3-128) as it streams, the temporary file is read back from the drive, not the
//!   computer's memory, and only a matching hash is published. A file under its final name
//!   therefore always means verified ([`CopyReceipt`]).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Errors from the guarded writer.
#[derive(Debug, thiserror::Error)]
pub enum CullError {
    /// The output folder is the input folder, inside it, or contains it.
    #[error("the output folder {output} overlaps the input folder {input}")]
    Overlap {
        /// The input root.
        input: PathBuf,
        /// The output root.
        output: PathBuf,
    },
    /// A destination was not a relative path of plain names.
    #[error("refusing destination {0:?}: it must be a relative path without `..`")]
    BadDestination(PathBuf),
    /// A destination resolved (after following symlinks) outside the output folder or into the
    /// input folder.
    #[error("refusing to write {0}: it resolves outside the output folder or into the input")]
    Escapes(PathBuf),
    /// The destination already exists.
    #[error("{0} already exists; Imai never overwrites")]
    Exists(PathBuf),
    /// The copy read back from the drive does not match the source. The temporary file was
    /// deleted; nothing was published.
    #[error("the copy of {src} at {dest} did not match the source; it was not saved")]
    VerifyMismatch {
        /// The source file.
        src: PathBuf,
        /// The destination it was meant for.
        dest: PathBuf,
    },
    /// The source changed size or disappeared while it was being copied (a card pulled out, or
    /// another program writing it). Nothing was published.
    #[error("{0} changed or disappeared while it was being copied; it was not saved")]
    SourceChanged(PathBuf),
    /// One of Imai's own files (a copy, its sidecar, the session or an XMP) is not what Imai
    /// recorded: it was changed or replaced since, so Imai leaves it alone.
    #[error("{0} was changed since Imai wrote it; it was left as it is")]
    NotOwn(PathBuf),
    /// A folder photos are read from, or one on a camera's card: Imai changes nothing there.
    #[error("{0} is where photos are read from, or on a card; Imai changes nothing there")]
    ReadOnly(PathBuf),
    /// A folder Imai is writing to, or one that holds it.
    #[error("{0} is being used for this cull; rename it when the cull is done")]
    InUse(PathBuf),
    /// The user stopped it in the middle. Nothing was published.
    #[error("copying {0} was stopped")]
    Stopped(PathBuf),
    /// A file-system operation failed.
    #[error("{op} {path}: {source}")]
    Io {
        /// What was being done.
        op: &'static str,
        /// The path involved.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
}

impl CullError {
    /// The error for the log: like its `Display`, but with file names instead of full paths,
    /// which name the user's folders (docs/LOGGING.md, *Never in a log*).
    pub fn log_text(&self) -> String {
        match self {
            Self::Overlap { .. } => "the output folder overlaps the input folder".to_owned(),
            Self::BadDestination(p) => {
                format!(
                    "refusing destination {}: not a plain relative path",
                    name(p)
                )
            }
            Self::Escapes(p) => format!(
                "refusing to write {}: it resolves outside the output folder or into the input",
                name(p)
            ),
            Self::Exists(p) => format!("{} already exists; Imai never overwrites", name(p)),
            Self::VerifyMismatch { src, .. } => format!(
                "the copy of {} did not match the source; it was not saved",
                name(src)
            ),
            Self::SourceChanged(p) => format!(
                "{} changed or disappeared while it was being copied; it was not saved",
                name(p)
            ),
            Self::NotOwn(p) => format!(
                "{} was changed since Imai wrote it; it was left as it is",
                name(p)
            ),
            Self::ReadOnly(p) => format!(
                "{} is where photos are read from, or on a card; Imai changes nothing there",
                name(p)
            ),
            Self::InUse(p) => format!(
                "{} is being used for this cull; rename it when the cull is done",
                name(p)
            ),
            Self::Stopped(p) => format!("copying {} was stopped", name(p)),
            Self::Io { op, path, source } => match source.kind() {
                // Also shown to the user: what to do about it, not which system call it was.
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                    "the drive is full. Make room, then save the keepers again".to_owned()
                }
                io::ErrorKind::NotFound if op.starts_with("create") => {
                    "the keepers folder is not there now. Connect its drive, then save the keepers \
                     again"
                        .to_owned()
                }
                io::ErrorKind::ReadOnlyFilesystem => "the drive is write-protected".to_owned(),
                _ => format!("{op} {}: {source}", name(path)),
            },
        }
    }
}

/// A path's last component, for logs and messages that must not show full paths.
fn name(p: &Path) -> String {
    p.file_name().map_or_else(
        || "(no name)".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// How a copy's read-back reached the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verified {
    /// Read back from the drive, with the computer's file cache bypassed.
    FromDisk,
    /// Read back, but the cache could not be bypassed on this file system, so the check proves
    /// the data reached the operating system, not necessarily the drive. Logged with the reason.
    CachedRead,
    /// Not read again: Imai's own copy, verified when it was made, was given another folder.
    Moved,
}

impl Verified {
    /// The name written to `imai-checksums.csv`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FromDisk => "disk",
            Self::CachedRead => "cache",
            Self::Moved => "moved",
        }
    }
}

/// What a copy did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyStatus {
    /// Copied and verified now.
    Copied,
    /// A file with the same size and xxHash3-128 was already there; nothing was written.
    AlreadySaved,
}

/// Proof of a verified copy, kept in the session record and in `imai-checksums.csv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyReceipt {
    /// The file under its final name.
    pub final_path: PathBuf,
    /// Its size in bytes.
    pub bytes: u64,
    /// xxHash3-128 of its contents (equal to the source's).
    pub xxh3_128: u128,
    /// How the read-back was done.
    pub verified: Verified,
    /// Copied now, or already there.
    pub status: CopyStatus,
}

impl CopyReceipt {
    /// The hash as 32 lowercase hex digits.
    pub fn hash_hex(&self) -> String {
        format!("{:032x}", self.xxh3_128)
    }
}

/// What [`GuardedWriter::begin_copy`] did.
#[derive(Debug)]
pub enum Begun {
    /// An identical file was already there: nothing to finish.
    Done(CopyReceipt),
    /// Written and flushed to a temporary name; [`PendingCopy::finish`] verifies and publishes.
    Pending(PendingCopy),
}

/// A copy written to a flushed temporary file, not yet verified or published. Dropping it
/// unfinished removes the temporary file.
#[derive(Debug)]
pub struct PendingCopy {
    src: PathBuf,
    tmp: PathBuf,
    target: PathBuf,
    dir: PathBuf,
    bytes: u64,
    xxh3_128: u128,
    /// The date it gets, if it is to keep the original's.
    date: Option<SystemTime>,
    done: bool,
}

impl PendingCopy {
    /// The source file.
    pub fn src(&self) -> &Path {
        &self.src
    }

    /// Reads the temporary file back from the drive, compares it with the source's hash, and
    /// gives it its final name only if they match.
    ///
    /// # Errors
    /// [`CullError::VerifyMismatch`] if the read-back differs, or any publishing error. The
    /// temporary file is removed on every error.
    pub fn finish(mut self) -> Result<CopyReceipt, CullError> {
        #[cfg(feature = "test-hooks")]
        hooks::fire(&hooks::Stage::BeforeVerify { tmp: &self.tmp })
            .map_err(io_err("verify", &self.tmp))?;
        let (len, hash, verified) = read_back(&self.tmp)?;
        if len != self.bytes || hash != self.xxh3_128 {
            return Err(CullError::VerifyMismatch {
                src: self.src.clone(),
                dest: self.target.clone(),
            });
        }
        if let Some(date) = self.date {
            // Last, as a temporary file with an old date would look like a leftover. A drive that
            // does not take dates keeps today's: the copy is no worse for it.
            let set = OpenOptions::new().write(true).open(&self.tmp);
            if let Err(e) = set.and_then(|f| f.set_modified(date)) {
                tracing::debug!(op = "keep_date", error = %e);
            }
        }
        publish_no_replace(&self.tmp, &self.target)?;
        self.done = true;
        sync_dir(&self.dir);
        Ok(CopyReceipt {
            final_path: self.target.clone(),
            bytes: self.bytes,
            xxh3_128: self.xxh3_128,
            verified,
            status: CopyStatus::Copied,
        })
    }
}

impl Drop for PendingCopy {
    fn drop(&mut self) {
        if !self.done {
            // Best effort: the temporary file is inside the output folder, never the input.
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

/// Bytes per read while copying and verifying: a multiple of every sector size.
const CHUNK: usize = 1 << 20;

/// Test-only fault injection: a hook called at each stage of a copy. It may change files (flip a
/// byte in the temporary file, shorten the source) or return an error (a full drive).
#[cfg(feature = "test-hooks")]
pub mod hooks {
    use std::cell::RefCell;
    use std::path::Path;

    /// Where a copy is.
    #[derive(Debug)]
    pub enum Stage<'a> {
        /// The first chunk has been written to the temporary file.
        Copying {
            /// The source.
            src: &'a Path,
            /// The temporary file.
            tmp: &'a Path,
        },
        /// Written and flushed; about to be read back.
        BeforeVerify {
            /// The temporary file.
            tmp: &'a Path,
        },
    }

    type Hook = Box<dyn FnMut(&Stage<'_>) -> std::io::Result<()>>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Installs `hook` for copies on this thread until [`clear`].
    pub fn set(hook: impl FnMut(&Stage<'_>) -> std::io::Result<()> + 'static) {
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    }

    /// Removes the hook.
    pub fn clear() {
        HOOK.with(|h| *h.borrow_mut() = None);
    }

    pub(crate) fn fire(stage: &Stage<'_>) -> std::io::Result<()> {
        HOOK.with(|h| h.borrow_mut().as_mut().map_or(Ok(()), |f| f(stage)))
    }
}

pub(crate) fn io_err<'a>(
    op: &'static str,
    path: &'a Path,
) -> impl FnOnce(io::Error) -> CullError + 'a {
    move |source| CullError::Io {
        op,
        path: path.to_path_buf(),
        source,
    }
}

/// Counter that keeps temporary names unique within this process.
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes into an output folder while guaranteeing the input folder is never touched.
#[derive(Clone)]
pub struct GuardedWriter {
    input: PathBuf,
    output: PathBuf,
    pace: Option<Pace>,
    dates: bool,
}

/// Called before each chunk of a copy is read: it may wait, so that a long copy leaves the drive
/// to something more urgent. `false` ends the copy there ([`CullError::Stopped`]). See
/// [`GuardedWriter::paced`].
pub type Pace = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

impl std::fmt::Debug for GuardedWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuardedWriter")
            .field("input", &self.input)
            .field("output", &self.output)
            .finish_non_exhaustive()
    }
}

impl GuardedWriter {
    /// Creates a writer. `input_root` must exist. `output_root` is created if missing, but only
    /// after checking that it does not overlap the input.
    ///
    /// # Errors
    /// [`CullError::Overlap`] if the two folders overlap, or [`CullError::Io`] if a folder
    /// cannot be resolved or created.
    pub fn new(input_root: &Path, output_root: &Path) -> Result<Self, CullError> {
        let input = fs::canonicalize(input_root).map_err(io_err("resolve", input_root))?;
        let (existing, tail) = resolve_planned(output_root)?;
        let planned = tail.iter().fold(existing.clone(), |p, name| p.join(name));
        // Before anything is created. Paths alone are not enough: on a FAT/exFAT card mounted on
        // Linux, `/media/card/dcim` is the same folder as `/media/card/DCIM`, and a bind mount
        // gives a folder a second path. So folders are also compared by identity.
        let overlap = || CullError::Overlap {
            input: input.clone(),
            output: planned.clone(),
        };
        check_no_overlap(&input, &planned)?;
        if is_within(&existing, &input)? || (tail.is_empty() && is_within(&input, &existing)?) {
            return Err(overlap());
        }
        fs::create_dir_all(&planned).map_err(io_err("create folder", &planned))?;
        // Re-resolve after creation: a symlink could have appeared in between.
        let output = fs::canonicalize(&planned).map_err(io_err("resolve", &planned))?;
        check_no_overlap(&input, &output)?;
        if is_within(&output, &input)? || is_within(&input, &output)? {
            return Err(overlap());
        }
        tracing::debug!(output = %name(&output), "guarded writer ready");
        Ok(Self {
            input,
            output,
            pace: None,
            dates: false,
        })
    }

    /// Copies at this pace.
    #[must_use]
    pub fn paced(mut self, pace: Option<Pace>) -> Self {
        self.pace = pace;
        self
    }

    /// Copies get the date of the file they are of, as a backup's should.
    #[must_use]
    pub fn keeping_dates(mut self) -> Self {
        self.dates = true;
        self
    }

    /// The resolved input root.
    pub fn input_root(&self) -> &Path {
        &self.input
    }

    /// The resolved output root.
    pub fn output_root(&self) -> &Path {
        &self.output
    }

    /// Copies `src` to `dest` (relative to the output root) and verifies it. `src` is opened
    /// read-only, read once, and never changed.
    ///
    /// The source is hashed as it streams into a temporary file; the temporary file is flushed,
    /// read back from the drive and hashed again; only a match is given the final name. If the
    /// destination already holds a file of the same size and hash, nothing is written and the
    /// receipt says [`CopyStatus::AlreadySaved`]; a different file there is refused.
    ///
    /// # Errors
    /// Any [`CullError`]. On error no file is left under the final name or the temporary name.
    pub fn copy_file(&self, src: &Path, dest: &Path) -> Result<CopyReceipt, CullError> {
        match self.begin_copy(src, dest)? {
            Begun::Done(receipt) => Ok(receipt),
            Begun::Pending(p) => p.finish(),
        }
    }

    /// The first half of [`GuardedWriter::copy_file`]: hashes the source into a flushed
    /// temporary file. [`PendingCopy::finish`] verifies and publishes it, possibly on another
    /// thread, so saving can write one keeper while the previous one is read back. A
    /// [`PendingCopy`] dropped unfinished removes its temporary file.
    ///
    /// # Errors
    /// As [`GuardedWriter::copy_file`].
    pub fn begin_copy(&self, src: &Path, dest: &Path) -> Result<Begun, CullError> {
        let (dir_parts, name) = split_destination(dest)?;
        // The source first: a missing source creates no folders.
        let mut reader = File::open(src).map_err(io_err("open", src))?;
        let dir = self.ensure_dir(&dir_parts)?;
        let target = dir.join(&name);
        if fs::symlink_metadata(&target).is_ok() {
            drop(reader);
            return already_saved(src, &target).map(Begun::Done);
        }
        let src_meta = reader.metadata().map_err(io_err("inspect", src))?;
        let (src_len, src_modified) = (src_meta.len(), src_meta.modified().ok());
        let (tmp, mut file) = new_temp(&dir)?;
        // Owns the temporary file from here: dropped on any error, it removes it.
        let mut pending = PendingCopy {
            src: src.to_path_buf(),
            tmp,
            target,
            dir,
            bytes: 0,
            xxh3_128: 0,
            date: src_modified.filter(|_| self.dates),
            done: false,
        };
        let mut hasher = xxhash_rust::xxh3::Xxh3::new();
        let mut buf = vec![0u8; CHUNK];
        loop {
            if self.pace.as_ref().is_some_and(|go_on| !go_on()) {
                return Err(CullError::Stopped(src.to_path_buf()));
            }
            let n = read_full(&mut reader, &mut buf).map_err(io_err("read", src))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])
                .map_err(io_err("write", &pending.tmp))?;
            if pending.bytes == 0 {
                #[cfg(feature = "test-hooks")]
                hooks::fire(&hooks::Stage::Copying {
                    src,
                    tmp: &pending.tmp,
                })
                .map_err(io_err("write", &pending.tmp))?;
            }
            pending.bytes += n as u64;
        }
        pending.xxh3_128 = hasher.digest128();
        // A card pulled out, or a file changed by another program while it was read: a
        // different size, or the same size with a new modification time (a torn copy would
        // otherwise verify, since it matches the bytes that were read).
        let now = fs::metadata(src).map(|m| (m.len(), m.modified().ok()));
        if pending.bytes != src_len || now.ok() != Some((src_len, src_modified)) {
            return Err(CullError::SourceChanged(src.to_path_buf()));
        }
        file.sync_all().map_err(io_err("fsync", &pending.tmp))?;
        Ok(Begun::Pending(pending))
    }

    /// A copy without hashing or verifying, for the verification benchmark only.
    ///
    /// # Errors
    /// Any [`CullError`].
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn copy_file_unverified(&self, src: &Path, dest: &Path) -> Result<PathBuf, CullError> {
        let mut reader = File::open(src).map_err(io_err("open", src))?;
        self.write_with(dest, |out| io::copy(&mut reader, out).map(|_| ()))
    }

    /// Appends rows to `imai-checksums.csv` in the output root, creating it with a header if
    /// needed. Earlier rows are never rewritten. `dest` paths are relative to the output root.
    ///
    /// # Errors
    /// [`CullError::Io`] if the list cannot be written, [`CullError::Escapes`] if
    /// `imai-checksums.csv` is not a plain file inside the output folder.
    pub fn append_checksums(&self, receipts: &[CopyReceipt]) -> Result<PathBuf, CullError> {
        let path = self.output.join(CHECKSUM_FILE);
        let before = match fs::symlink_metadata(&path) {
            Ok(m) if !m.file_type().is_file() => return Err(CullError::Escapes(path)),
            Ok(m) => Some(m),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err("inspect", &path)(e)),
        };
        let mut rows = String::new();
        let written = utc_now();
        for r in receipts {
            let rel = r
                .final_path
                .strip_prefix(&self.output)
                .map_err(|_| CullError::Escapes(r.final_path.clone()))?;
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            // Writing to a String cannot fail.
            let _ = writeln!(
                rows,
                "{},{},{},{},{written}",
                csv_field(&rel),
                r.bytes,
                r.hash_hex(),
                if r.status == CopyStatus::AlreadySaved {
                    // It was there before: checked, but not made by Imai.
                    "found"
                } else {
                    r.verified.as_str()
                }
            );
        }
        let new = before.is_none();
        // `create_new` refuses a name that appeared meanwhile, symlinks included.
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(new)
            .open(&path)
            .map_err(io_err("open", &path))?;
        let opened = file.metadata().map_err(io_err("inspect", &path))?;
        if !opened.file_type().is_file() || !same_plain_file(before.as_ref(), &opened) {
            // Swapped for a link after the check, or a hard link that also has another name
            // (perhaps in the input, or in a backup): appending would change that file too.
            return Err(CullError::Escapes(path));
        }
        let mut text = String::new();
        if opened.len() == 0 {
            text.push_str("path,bytes,xxh3_128,verified,written_utc\n");
        } else if !ends_with_newline(&mut file, opened.len()).map_err(io_err("read", &path))? {
            // An earlier write was cut short (power lost, drive full): end that line so the
            // new rows stay whole. The partial line itself is left as it is.
            text.push('\n');
        }
        text.push_str(&rows);
        // One write, so a crash leaves at worst one incomplete last line.
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(io_err("write", &path))?;
        Ok(path)
    }

    /// What the checksum list says Imai itself put in the output folder at `since` or later
    /// (`YYYY-MM-DDTHH:MM:SSZ`): size and hash by path, the last line of each path.
    pub fn made_since(&self, since: &str) -> HashMap<String, (u64, u128)> {
        let text = fs::read(self.output.join(CHECKSUM_FILE)).unwrap_or_default();
        let mut made = HashMap::new();
        for line in String::from_utf8_lossy(&text).lines() {
            // From the end: only the path can hold commas.
            let mut f = line.rsplitn(5, ',');
            let (Some(at), Some(how), Some(hash), Some(bytes), Some(path)) =
                (f.next(), f.next(), f.next(), f.next(), f.next())
            else {
                continue;
            };
            let path = path
                .strip_prefix('"')
                .and_then(|p| p.strip_suffix('"'))
                .map_or_else(|| path.to_owned(), |p| p.replace("\"\"", "\""));
            let (Ok(bytes), Ok(hash)) = (bytes.parse(), u128::from_str_radix(hash, 16)) else {
                continue;
            };
            if how == "found" || at < since {
                made.remove(&path);
            } else {
                made.insert(path, (bytes, hash));
            }
        }
        made
    }

    /// Every plain file in the folder `top` of the output and the folders in it, with its size:
    /// the path as recorded (`/`-separated). Links, mount points and temporary files are left out.
    pub fn files_in(&self, top: &str) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        let input_id = file_id(&self.input).ok();
        let mut stack = vec![top.to_owned()];
        while let Some(dir) = stack.pop() {
            let path = self.output.join(&dir);
            let safe = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_dir())
                && fs::canonicalize(&path)
                    .is_ok_and(|r| self.check_folder(&r, input_id.as_ref()).is_ok());
            let Some(read) = safe.then(|| fs::read_dir(&path).ok()).flatten() else {
                continue;
            };
            for e in read.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let Ok(m) = e.metadata() else { continue };
                if m.file_type().is_dir() {
                    stack.push(format!("{dir}/{name}"));
                } else if m.file_type().is_file() && !name.starts_with(".imai-tmp-") {
                    out.push((format!("{dir}/{name}"), m.len()));
                }
            }
        }
        out
    }

    /// Takes the name `second` from a file that is also at `own`, one of Imai's own copies: what
    /// is left when Imai is killed in the middle of [`Self::move_own`]. The file itself stays,
    /// under its other name. Returns whether it was done.
    pub fn drop_second_name(&self, own: &Path, second: &Path) -> bool {
        let at = |p: &Path| -> Option<PathBuf> {
            let (dir, name) = split_destination(p).ok()?;
            let path = self.existing_dir(&dir).ok()??.join(name);
            let plain = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file());
            plain.then_some(path)
        };
        let (Some(a), Some(b)) = (at(own), at(second)) else {
            return false;
        };
        let two = same_file::is_same_file(&a, &b).unwrap_or(false) && has_two_names(&a, &b);
        if !two || fs::remove_file(&b).is_err() {
            return false;
        }
        if let Some(dir) = b.parent() {
            sync_dir(dir);
        }
        true
    }

    /// Writes `bytes` to one of Imai's own files at `dest` (the session record, an XMP sidecar
    /// next to a copy), replacing it. This is the one exception to "never overwrite", allowed
    /// by the owner for Imai's own files only (CLAUDE.md rule 4):
    ///
    /// - `expect` is the xxHash3-128 of what is there now, as Imai last wrote or read it. A
    ///   file that differs (changed by someone else since) is refused with
    ///   [`CullError::NotOwn`]; `None` means the file must not exist yet.
    /// - The new contents go to a temporary file, are flushed, and are renamed over the old
    ///   file, so a crash leaves either the old or the new version, never a mix.
    /// - Links are refused: the target must be a plain file with no other name.
    ///
    /// Returns the final path and the new contents' hash.
    ///
    /// # Errors
    /// Any [`CullError`]; on error the existing file is unchanged.
    pub fn replace_own(
        &self,
        dest: &Path,
        bytes: &[u8],
        expect: Option<u128>,
    ) -> Result<(PathBuf, u128), CullError> {
        let (dir_parts, name) = split_destination(dest)?;
        let dir = self.ensure_dir(&dir_parts)?;
        let target = dir.join(&name);
        // Ok(true): Imai's file is there as recorded; Ok(false): nothing there (never written,
        // or deleted by the user since: written afresh, never over anything).
        let check_current = |target: &Path| -> Result<bool, CullError> {
            match (fs::symlink_metadata(target), expect) {
                (Err(e), _) if e.kind() == io::ErrorKind::NotFound => Ok(false),
                (Err(e), _) => Err(io_err("inspect", target)(e)),
                (Ok(_), None) => Err(CullError::Exists(target.to_path_buf())),
                (Ok(m), Some(want)) => {
                    if !m.file_type().is_file() || !same_plain_file(None, &m) {
                        return Err(CullError::NotOwn(target.to_path_buf()));
                    }
                    let (_, have) = hash_cached(target).map_err(io_err("read", target))?;
                    if have == want {
                        Ok(true)
                    } else {
                        Err(CullError::NotOwn(target.to_path_buf()))
                    }
                }
            }
        };
        check_current(&target)?;
        let (tmp, mut file) = new_temp(&dir)?;
        let result = file
            .write_all(bytes)
            .map_err(io_err("write", &tmp))
            .and_then(|()| file.sync_all().map_err(io_err("fsync", &tmp)))
            .and_then(|()| {
                drop(file);
                // Checked again right before the swap, to keep the window small.
                if check_current(&target)? {
                    fs::rename(&tmp, &target).map_err(io_err("replace", &target))
                } else {
                    publish_no_replace(&tmp, &target)
                }
            });
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        sync_dir(&dir);
        Ok((target, xxhash_rust::xxh3::xxh3_128(bytes)))
    }

    /// Removes one of Imai's own copies at `dest` (relative to the output root), only if it is
    /// a plain file with no other name whose xxHash3-128 is `expect` (as Imai recorded when it
    /// copied it). A file that is already gone counts as removed. Anything else is left alone
    /// with [`CullError::NotOwn`]. Never touches the input: `dest` is resolved inside the output
    /// folder like every write.
    ///
    /// # Errors
    /// [`CullError::NotOwn`] if the file differs from Imai's record, or any other [`CullError`].
    pub fn remove_own(&self, dest: &Path, expect: u128) -> Result<(), CullError> {
        let (dir_parts, name) = split_destination(dest)?;
        let Some(dir) = self.existing_dir(&dir_parts)? else {
            return Ok(());
        };
        let target = dir.join(&name);
        let m = match fs::symlink_metadata(&target) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_err("inspect", &target)(e)),
        };
        if !m.file_type().is_file() || !same_plain_file(None, &m) {
            return Err(CullError::NotOwn(target));
        }
        let (_, have) = hash_cached(&target).map_err(io_err("read", &target))?;
        if have != expect {
            return Err(CullError::NotOwn(target));
        }
        fs::remove_file(&target).map_err(io_err("remove", &target))?;
        sync_dir(&dir);
        Ok(())
    }

    /// Gives one of Imai's own copies another name inside the output folder, without copying it
    /// (approved by the owner for Imai's own copies, CLAUDE.md rule 4). `from` must be a plain
    /// file with no other name and `bytes` long, as Imai recorded it; its contents are not read
    /// or changed. Never replaces anything: a file at `to` is [`CullError::Exists`]. If `to` is
    /// the same file (one folder under two spellings), nothing is done.
    ///
    /// The new name is made before the old one goes, so a crash leaves the file under one name
    /// or both, never neither.
    ///
    /// # Errors
    /// [`CullError::NotOwn`] if the file is gone or not as recorded, or any other [`CullError`].
    /// On error the file is still at `from`.
    pub fn move_own(&self, from: &Path, to: &Path, bytes: u64) -> Result<(), CullError> {
        let (from_parts, from_name) = split_destination(from)?;
        let (to_parts, to_name) = split_destination(to)?;
        let Some(from_dir) = self.existing_dir(&from_parts)? else {
            return Err(CullError::NotOwn(self.output.join(from)));
        };
        let source = from_dir.join(&from_name);
        let m = fs::symlink_metadata(&source).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                CullError::NotOwn(source.clone())
            } else {
                io_err("inspect", &source)(e)
            }
        })?;
        if !m.file_type().is_file() || m.len() != bytes {
            return Err(CullError::NotOwn(source));
        }
        let to_dir = self.ensure_dir(&to_parts)?;
        let target = to_dir.join(&to_name);
        if let Ok(there) = fs::symlink_metadata(&target) {
            let same = there.file_type().is_file()
                && same_file::is_same_file(&source, &target).map_err(io_err("inspect", &source))?;
            if !same {
                return Err(CullError::Exists(target));
            }
            if !has_two_names(&source, &target) {
                // One name, spelled two ways.
                return Ok(());
            }
            // A crash came between the two steps below: finish it. The file keeps its new name.
        } else {
            if !same_plain_file(None, &m) {
                return Err(CullError::NotOwn(source));
            }
            if let Err(e) = fs::hard_link(&source, &target) {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    return Err(CullError::Exists(target));
                }
                // No hard links here (FAT, exFAT, some network shares): renaming, after a last
                // look that the name is still free.
                if fs::symlink_metadata(&target).is_ok() {
                    return Err(CullError::Exists(target));
                }
                fs::rename(&source, &target).map_err(io_err("rename", &source))?;
                sync_dir(&to_dir);
                sync_dir(&from_dir);
                return Ok(());
            }
        }
        sync_dir(&to_dir);
        if let Err(e) = fs::remove_file(&source) {
            // Held by another program: back to the one name it had.
            let _ = fs::remove_file(&target);
            return Err(io_err("rename", &source)(e));
        }
        sync_dir(&from_dir);
        Ok(())
    }

    /// Removes the folder `dir` (relative to the output root) if nothing at all is in it, then the
    /// one it was in if that is empty now, and so on; the first level (`Picks/`) always stays.
    /// For folders Imai's own copies have just left. A folder with anything in it, hidden files
    /// included, a link, and anything outside the output are left alone: the system itself
    /// refuses to remove a folder that is not empty, so no file can be lost.
    pub fn tidy_empty(&self, dir: &Path) {
        // Checked like a file in it would be.
        let Ok((mut parts, _)) = split_destination(&dir.join("x")) else {
            return;
        };
        while parts.len() > 1 {
            let Some(name) = parts.pop() else { return };
            let Ok(Some(parent)) = self.existing_dir(&parts) else {
                return;
            };
            let folder = parent.join(name);
            let real = fs::symlink_metadata(&folder).is_ok_and(|m| m.file_type().is_dir());
            let input_id = file_id(&self.input).ok();
            let ours = real
                && fs::canonicalize(&folder)
                    .is_ok_and(|r| self.check_folder(&r, input_id.as_ref()).is_ok());
            if !ours || fs::remove_dir(&folder).is_err() {
                return;
            }
            sync_dir(&parent);
        }
    }

    /// Whether two paths (relative to the output root) are one existing file: a folder under
    /// two spellings on Windows and on cards, or a link.
    pub fn is_same_file(&self, a: &Path, b: &Path) -> bool {
        let id = |p: &Path| file_id(&self.output.join(p));
        matches!((id(a), id(b)), (Ok(a), Ok(b)) if a == b)
    }

    /// The first free name for `dest`: `dest` itself, else `stem-2.ext`, `stem-3.ext`, …
    /// (never stacking numbers: `DSC_1-2.NEF` is followed by `DSC_1-3.NEF`).
    ///
    /// # Errors
    /// [`CullError::BadDestination`] for a destination that is not a plain relative path.
    pub fn next_free(&self, dest: &Path) -> Result<PathBuf, CullError> {
        let (dir_parts, _) = split_destination(dest)?;
        let dir = self.existing_dir(&dir_parts)?;
        let taken = |p: &Path| {
            dir.as_ref().is_some_and(|d| {
                p.file_name()
                    .is_some_and(|n| fs::symlink_metadata(d.join(n)).is_ok())
            })
        };
        if !taken(dest) {
            return Ok(dest.to_path_buf());
        }
        for n in 2..100_000u32 {
            let candidate = numbered(dest, n);
            if !taken(&candidate) {
                return Ok(candidate);
            }
        }
        Err(CullError::Exists(dest.to_path_buf()))
    }

    /// Removes temporary files (`.imai-tmp-*`) older than `age` anywhere in the output folder:
    /// leftovers of a crash or a pulled drive. Newer ones may belong to another Imai at work and
    /// are left. Returns how many were removed.
    pub fn clean_stale_temps(&self, age: std::time::Duration) -> usize {
        self.clean_temps_in(None, age)
    }

    /// The same, only in the folder `name` of the output: the output may be a whole drive.
    pub fn clean_stale_temps_in(&self, name: &str, age: std::time::Duration) -> usize {
        self.clean_temps_in(Some(name), age)
    }

    fn clean_temps_in(&self, only: Option<&str>, age: std::time::Duration) -> usize {
        let mut removed = 0;
        let input_id = file_id(&self.input).ok();
        let from = match only {
            None => self.output.clone(),
            // Checked like a folder that is written in.
            Some(n) => match self.existing_dir(&[OsString::from(n)]) {
                Ok(Some(d)) => d,
                _ => return 0,
            },
        };
        let mut stack = vec![from];
        while let Some(dir) = stack.pop() {
            let Ok(read) = fs::read_dir(&dir) else {
                continue;
            };
            for e in read.flatten() {
                let Ok(t) = e.file_type() else { continue };
                let path = e.path();
                if t.is_dir() {
                    // Only folders every write would accept: never a mount point (a bind mount
                    // of the card inside the output) or the input under another name.
                    let safe = fs::canonicalize(&path)
                        .is_ok_and(|r| self.check_folder(&r, input_id.as_ref()).is_ok());
                    if safe {
                        stack.push(path);
                    }
                } else if t.is_file()
                    && e.file_name().to_string_lossy().starts_with(".imai-tmp-")
                    && e.metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|m| m.elapsed().ok())
                        .is_some_and(|d| d > age)
                    && fs::remove_file(&path).is_ok()
                {
                    removed += 1;
                }
            }
        }
        if removed > 0 {
            tracing::info!(op = "clean_temps", removed, "stale temporary files removed");
        }
        removed
    }

    /// Resolves `output/parts…` if it exists (never creating it), checked like [`Self::ensure_dir`].
    fn existing_dir(&self, parts: &[OsString]) -> Result<Option<PathBuf>, CullError> {
        let input_id = match file_id(&self.input) {
            Ok(id) => Some(id),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err("inspect", &self.input)(e)),
        };
        let mut cur = self.output.clone();
        for part in parts {
            let next = cur.join(part);
            match fs::symlink_metadata(&next) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(io_err("inspect", &next)(e)),
            }
            let resolved = fs::canonicalize(&next).map_err(io_err("resolve", &next))?;
            self.check_folder(&resolved, input_id.as_ref())?;
            cur = resolved;
        }
        Ok(Some(cur))
    }

    /// Writes `bytes` to `dest` (relative to the output root). Returns the final path.
    ///
    /// # Errors
    /// Any [`CullError`]; on error no destination file is left behind.
    pub fn write_bytes(&self, dest: &Path, bytes: &[u8]) -> Result<PathBuf, CullError> {
        self.write_with(dest, |out| out.write_all(bytes))
    }

    fn write_with(
        &self,
        dest: &Path,
        write_contents: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<PathBuf, CullError> {
        let (dir_parts, name) = split_destination(dest)?;
        let dir = self.ensure_dir(&dir_parts)?;
        let target = dir.join(&name);
        if fs::symlink_metadata(&target).is_ok() {
            return Err(CullError::Exists(target));
        }

        let (tmp, mut file) = new_temp(&dir)?;
        // From here on the temporary file is ours, and is removed on any error. (Before this
        // point it is not: if `create_new` failed, the name belongs to someone else.)
        let result = write_contents(&mut file)
            .map_err(io_err("write", &tmp))
            .and_then(|()| file.sync_all().map_err(io_err("fsync", &tmp)))
            .and_then(|()| {
                drop(file);
                publish_no_replace(&tmp, &target)
            });
        if let Err(e) = result {
            // Best effort: the temporary file is inside the output folder, never the input.
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        sync_dir(&dir);
        Ok(target)
    }

    /// Creates (if needed) and returns the resolved folder `output/parts...`, checking every
    /// step after symlinks are resolved.
    fn ensure_dir(&self, parts: &[OsString]) -> Result<PathBuf, CullError> {
        // Looked up on every call: a card that is ejected and put back gets a new identity. If
        // the input is gone, no folder can be it.
        let input_id = match file_id(&self.input) {
            Ok(id) => Some(id),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err("inspect", &self.input)(e)),
        };
        let mut cur = self.output.clone();
        for part in parts {
            let next = cur.join(part);
            match fs::symlink_metadata(&next) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&next).map_err(io_err("create folder", &next))?;
                }
                Err(e) => return Err(io_err("inspect", &next)(e)),
            }
            let resolved = fs::canonicalize(&next).map_err(io_err("resolve", &next))?;
            self.check_folder(&resolved, input_id.as_ref())?;
            cur = resolved;
        }
        Ok(cur)
    }

    /// A folder inside the output that Imai may write in or remove from: inside the output and
    /// not the input by path, not the input's folder under another path, not a mount point (a
    /// bind mount of some folder of the card would otherwise pass both), and a folder.
    fn check_folder(&self, resolved: &Path, input_id: Option<&FileId>) -> Result<(), CullError> {
        self.check_inside(resolved)?;
        if let Some(input_id) = input_id
            && file_id(resolved).map_err(io_err("inspect", resolved))? == *input_id
        {
            return Err(CullError::Escapes(resolved.to_path_buf()));
        }
        if resolved != self.output && mounts::is_mount_point(resolved) {
            return Err(CullError::Escapes(resolved.to_path_buf()));
        }
        if !resolved.is_dir() {
            return Err(CullError::Escapes(resolved.to_path_buf()));
        }
        Ok(())
    }

    fn check_inside(&self, resolved: &Path) -> Result<(), CullError> {
        if resolved.starts_with(&self.output) && !resolved.starts_with(&self.input) {
            Ok(())
        } else {
            Err(CullError::Escapes(resolved.to_path_buf()))
        }
    }
}

/// The checksum list Imai keeps in the output folder.
pub const CHECKSUM_FILE: &str = "imai-checksums.csv";

/// Creates a new temporary file in `dir`. The name does not repeat the destination's, so a long
/// file name cannot push it past the file system's limit; the time keeps it unique across
/// processes that share a pid (separate PID namespaces, e.g. two sandboxed copies of Imai).
fn new_temp(dir: &Path) -> Result<(PathBuf, File), CullError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let tmp = dir.join(format!(
        ".imai-tmp-{}-{nanos:09}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(io_err("create", &tmp))?;
    Ok((tmp, file))
}

/// Reads until `buf` is full or the end of the file: fewer bytes only at the end.
fn read_full(r: &mut impl io::Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Hashes a whole file with xxHash3-128 through an ordinary (cached) read.
fn hash_cached(path: &Path) -> io::Result<(u64, u128)> {
    let mut f = File::open(path)?;
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = vec![0u8; CHUNK];
    let mut len = 0u64;
    loop {
        let n = read_full(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        len += n as u64;
    }
    Ok((len, h.digest128()))
}

/// Reads a just-written file back, bypassing the file cache where the system allows, and
/// returns its length, hash and how it was read. Falls back to a cached read (logged) where
/// the cache cannot be bypassed.
fn read_back(path: &Path) -> Result<(u64, u128, Verified), CullError> {
    let why = match uncached::hash(path) {
        Ok(Some((len, hash))) => return Ok((len, hash, Verified::FromDisk)),
        Ok(None) => "this file system keeps files in memory or has no cache bypass".to_owned(),
        Err(e) => e.to_string(),
    };
    tracing::warn!(
        op = "verify_copy",
        file = %name(path),
        reason = %why,
        "copy verified from the file cache, not the drive"
    );
    let (len, hash) = hash_cached(path).map_err(io_err("verify", path))?;
    Ok((len, hash, Verified::CachedRead))
}

/// Reading a file from the drive rather than the file cache.
/// `Ok(None)`: this system or file system cannot bypass the cache.
#[cfg(target_os = "linux")]
mod uncached {
    use std::fs::File;
    use std::io;
    use std::path::Path;

    /// File systems on a local drive whose cached pages `posix_fadvise(DONTNEED)` really drops,
    /// so the read that follows comes from the drive: ext2/3/4, XFS, Btrfs, F2FS, FAT, exFAT,
    /// NTFS (ntfs3 and the old driver), HFS+, JFS and bcachefs.
    ///
    /// Anything else is verified through the cache and reported so: tmpfs and ramfs live in
    /// memory; ZFS keeps its own cache (the ARC) that the advice does not reach; FUSE file
    /// systems (ntfs-3g and exfat-fuse for USB drives, virtiofs) read through the block
    /// device's cache or a daemon's; overlayfs ignored the advice on older kernels; network
    /// file systems (NFS, SMB) answer from the server's memory. Claiming *verified from the
    /// drive* there would be wrong.
    const FROM_DISK: [u64; 12] = [
        0xEF53,      // ext2, ext3, ext4
        0x5846_5342, // XFS
        0x9123_683E, // Btrfs
        0xF2F5_2010, // F2FS
        0x4D44,      // FAT (vfat, msdos)
        0x2011_BAB0, // exFAT (kernel driver)
        0x7366_746E, // NTFS (ntfs3)
        0x5346_544E, // NTFS (old driver)
        0x482B,      // HFS+
        0x4244,      // HFS
        0x3153_464A, // JFS
        0xCA45_1A4E, // bcachefs
    ];

    pub(super) fn hash(path: &Path) -> io::Result<Option<(u64, u128)>> {
        let f = File::open(path)?;
        let fs = rustix::fs::fstatfs(&f)?;
        // `f_type` is signed on some targets; a negative value is no known type, so it falls
        // back to a cached read.
        #[allow(clippy::useless_conversion, clippy::unnecessary_fallible_conversions)]
        let kind = u64::try_from(fs.f_type).unwrap_or(0);
        if !from_disk(kind) {
            return Err(io::Error::other(format!(
                "file system type {kind:#x} cannot be read past the cache"
            )));
        }
        // The file was fsync'ed, so its cached pages are clean and are dropped here; the read
        // that follows has to come from the drive.
        rustix::fs::fadvise(&f, 0, None, rustix::fs::Advice::DontNeed)?;
        drop(f);
        let (len, hash) = super::hash_cached(path)?;
        Ok(Some((len, hash)))
    }

    /// True if a read after `DONTNEED` on this file system type comes from the drive.
    pub(super) fn from_disk(kind: u64) -> bool {
        FROM_DISK.contains(&kind)
    }

    #[cfg(test)]
    mod tests {
        use super::from_disk;

        #[test]
        fn only_local_drive_file_systems_count_as_from_disk() {
            for local in [0xEF53, 0x5846_5342, 0x9123_683E, 0x4D44, 0x2011_BAB0] {
                assert!(from_disk(local), "{local:#x}");
            }
            // tmpfs, ramfs, overlayfs, FUSE, NFS, SMB2, CIFS, ZFS, 9p, unknown.
            for other in [
                0x0102_1994,
                0x8584_58f6,
                0x794C_7630,
                0x6573_5546,
                0x6969,
                0xFE53_4D42,
                0xFF53_4D42,
                0x2FC1_2FC1,
                0x0102_1997,
                0,
            ] {
                assert!(!from_disk(other), "{other:#x}");
            }
        }
    }
}

#[cfg(windows)]
mod uncached {
    use std::fs::OpenOptions;
    use std::io::{self, Read as _};
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::Path;

    /// `FILE_FLAG_NO_BUFFERING`: reads go to the drive, in sector-aligned sizes and buffers.
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    /// Covers 512-byte and 4 KiB sectors.
    const ALIGN: usize = 4096;

    pub(super) fn hash(path: &Path) -> io::Result<Option<(u64, u128)>> {
        let mut f = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_NO_BUFFERING)
            .open(path)?;
        // An aligned window into a larger buffer: no `unsafe` needed.
        let mut backing = vec![0u8; super::CHUNK + ALIGN];
        let addr = backing.as_ptr() as usize;
        let start = (ALIGN - addr % ALIGN) % ALIGN;
        let buf = &mut backing[start..start + super::CHUNK];
        let mut h = xxhash_rust::xxh3::Xxh3::new();
        let mut len = 0u64;
        // Unbuffered reads must start at a multiple of the sector size. After the last, short
        // read the position is the end of the file, which usually is not one, so reading on
        // to get 0 bytes may fail with "invalid parameter": stop at the known size instead.
        // A short read before the end leaves the position unaligned too; the next read then
        // fails and the copy is verified through the cache (never reported as from the drive),
        // or, if the read did return a whole number of sectors, simply goes on.
        let size = f.metadata()?.len();
        while len < size {
            // Each read asks for a whole aligned chunk.
            let n = match f.read(buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            len += n as u64;
        }
        Ok(Some((len, h.digest128())))
    }
}

/// No portable cache bypass here: verified from the cache, and reported as such.
#[cfg(not(any(target_os = "linux", windows)))]
mod uncached {
    use std::io;
    use std::path::Path;

    pub(super) fn hash(_path: &Path) -> io::Result<Option<(u64, u128)>> {
        Ok(None)
    }
}

/// The destination exists: it counts as already saved if its size and hash match the source;
/// anything else is refused and left untouched.
fn already_saved(src: &Path, target: &Path) -> Result<CopyReceipt, CullError> {
    let meta = fs::symlink_metadata(target).map_err(io_err("inspect", target))?;
    let src_len = fs::metadata(src).map_err(io_err("inspect", src))?.len();
    if !meta.file_type().is_file() || meta.len() != src_len {
        return Err(CullError::Exists(target.to_path_buf()));
    }
    let (_, src_hash) = hash_cached(src).map_err(io_err("read", src))?;
    let (len, hash, verified) = read_back(target)?;
    if len != src_len || hash != src_hash {
        return Err(CullError::Exists(target.to_path_buf()));
    }
    Ok(CopyReceipt {
        final_path: target.to_path_buf(),
        bytes: len,
        xxh3_128: hash,
        verified,
        status: CopyStatus::AlreadySaved,
    })
}

/// True if the file's last byte is a line break.
fn ends_with_newline(file: &mut File, len: u64) -> io::Result<bool> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    file.seek(SeekFrom::Start(len - 1))?;
    let mut last = [0u8; 1];
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

/// The opened checksum list is the plain file that was checked (`before`, if it existed) and
/// has no other name. Unix compares device and inode and counts links. On Windows a symbolic
/// link at the name is refused by the check before opening, but stable Rust cannot count hard
/// links there, so only the file type is checked.
#[cfg(unix)]
fn same_plain_file(before: Option<&fs::Metadata>, opened: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    opened.nlink() == 1 && before.is_none_or(|b| (b.dev(), b.ino()) == (opened.dev(), opened.ino()))
}

#[cfg(not(unix))]
fn same_plain_file(_before: Option<&fs::Metadata>, _opened: &fs::Metadata) -> bool {
    true
}

/// Whether `a` and `b`, which are one file, are two names of it, so that one can go: not one name
/// spelled in two ways, on a card or a drive that does not tell capitals apart. In doubt, no.
#[cfg(unix)]
fn has_two_names(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    a != b && fs::symlink_metadata(a).is_ok_and(|m| m.nlink() > 1)
}

#[cfg(not(unix))]
fn has_two_names(a: &Path, b: &Path) -> bool {
    // The names as they are on the drive, capitals and all.
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a != b)
}

/// `dir/DSC_1.NEF` → `dir/DSC_1-n.NEF`.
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

/// xxHash3-128 of a file, read through the cache (for checking Imai's own files).
///
/// # Errors
/// If the file cannot be read.
pub fn hash_file(path: &Path) -> io::Result<u128> {
    hash_cached(path).map(|(_, h)| h)
}

/// A CSV field, quoted when it holds a comma, quote or line break.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// The current UTC time as `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc_text(secs)
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ` (Howard Hinnant's civil-from-days).
pub(crate) fn utc_text(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Splits a destination into its folder parts and file name, accepting only plain names.
fn split_destination(dest: &Path) -> Result<(Vec<OsString>, OsString), CullError> {
    let mut parts = Vec::new();
    for c in dest.components() {
        match c {
            Component::Normal(p) if is_portable_name(p) => parts.push(p.to_os_string()),
            Component::CurDir => {}
            _ => return Err(CullError::BadDestination(dest.to_path_buf())),
        }
    }
    let name = parts
        .pop()
        .ok_or_else(|| CullError::BadDestination(dest.to_path_buf()))?;
    Ok((parts, name))
}

/// True if `name` is one plain file or folder name that means the same on Windows, macOS, Linux and
/// FAT/exFAT cards.
///
/// On Windows a component such as `C:evil.nef` is not a plain name: `Path::join` treats it as a
/// drive-relative path and replaces the whole output path with it, so the file would land in
/// the current folder of drive C (which may be the card). `name:stream` writes an alternate data
/// stream, device names such as `NUL` or `COM1.txt` open devices, and trailing dots and spaces
/// are silently dropped. All of these are refused on every system, so behaviour is the same
/// everywhere and output folders stay copyable to Windows and cards.
pub(crate) fn is_portable_name(name: &OsStr) -> bool {
    // Parsed on its own, the name must be exactly one plain component (no prefix, root or `..`).
    let mut comps = Path::new(name).components();
    if !matches!((comps.next(), comps.next()), (Some(Component::Normal(n)), None) if n == name) {
        return false;
    }
    let Some(s) = name.to_str() else {
        // Not Unicode: allowed on Linux file systems, but it cannot be checked or shown.
        return false;
    };
    if s.chars().any(|c| {
        c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    }) {
        return false;
    }
    if s.ends_with('.') || s.ends_with(' ') {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or(s)
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.len() == 4
        && stem[3..].chars().all(|c| c.is_ascii_digit()))
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(&stem[3..], "\u{b9}" | "\u{b2}" | "\u{b3}"));
    !reserved
}

/// Resolves a path that may not exist yet: returns its nearest existing ancestor, canonicalized,
/// and the missing tail (plain names only, outermost first).
fn resolve_planned(path: &Path) -> Result<(PathBuf, Vec<OsString>), CullError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(io_err("resolve", path))?
            .join(path)
    };
    let mut existing = abs.as_path();
    let mut tail = Vec::new();
    while fs::symlink_metadata(existing).is_err() {
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name.to_os_string());
                existing = parent;
            }
            _ => return Err(CullError::BadDestination(path.to_path_buf())),
        }
    }
    let resolved = fs::canonicalize(existing).map_err(io_err("resolve", existing))?;
    tail.reverse();
    for name in &tail {
        if Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(CullError::BadDestination(path.to_path_buf()));
        }
    }
    Ok((resolved, tail))
}

/// A folder's identity: device and inode on Unix, so two paths to one folder (case variants on
/// FAT/exFAT, bind mounts, hard-linked mount points) compare equal. On Windows the canonical
/// path already carries the on-disk case and resolves junctions and links, so it is the
/// identity.
/// A folder's identity (see [`file_id`]).
#[cfg(unix)]
pub(crate) type FileId = (u64, u64);
/// A folder's identity (see [`file_id`]).
#[cfg(not(unix))]
pub(crate) type FileId = PathBuf;

#[cfg(unix)]
pub(crate) fn file_id(path: &Path) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
pub(crate) fn file_id(path: &Path) -> io::Result<FileId> {
    fs::canonicalize(path)
}

/// True if the existing folder `inner` is `outer` or inside it, comparing every ancestor of
/// `inner` with `outer` by identity. Both must exist; `inner` must be canonical.
pub(crate) fn is_within(inner: &Path, outer: &Path) -> Result<bool, CullError> {
    let outer_id = file_id(outer).map_err(io_err("inspect", outer))?;
    for ancestor in inner.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        if file_id(ancestor).map_err(io_err("inspect", ancestor))? == outer_id {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_no_overlap(input: &Path, output: &Path) -> Result<(), CullError> {
    if output.starts_with(input) || input.starts_with(output) {
        Err(CullError::Overlap {
            input: input.to_path_buf(),
            output: output.to_path_buf(),
        })
    } else {
        Ok(())
    }
}

/// Gives the finished temporary file its final name without ever replacing an existing file.
///
/// A hard link is created under the final name, which fails if the name exists, even if another
/// program creates it at the same moment; then the temporary name is removed. File systems
/// without hard links (FAT and exFAT cards and drives, some network shares) fall back to
/// check-then-rename, where a file created by another program in between could be replaced.
fn publish_no_replace(tmp: &Path, target: &Path) -> Result<(), CullError> {
    match fs::hard_link(tmp, target) {
        Ok(()) => {
            if let Err(e) = fs::remove_file(tmp) {
                tracing::warn!(op = "copy", file = %name(tmp), error = %e, "temporary file left behind");
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            Err(CullError::Exists(target.to_path_buf()))
        }
        Err(e) => {
            tracing::debug!(error = %e, "no hard links here; renaming instead");
            if fs::symlink_metadata(target).is_ok() {
                return Err(CullError::Exists(target.to_path_buf()));
            }
            fs::rename(tmp, target).map_err(io_err("rename", tmp))
        }
    }
}

/// Flushes a folder's entries so a rename survives power loss. Unix only; on Windows the
/// rename is already durable once the file data is flushed, and folders cannot be opened.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Err(e) = File::open(dir).and_then(|d| d.sync_all()) {
        tracing::warn!(op = "copy", folder = %name(dir), error = %e, "folder fsync failed");
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_must_be_plain_relative_names() {
        assert!(split_destination(Path::new("Picks/a.nef")).is_ok());
        assert!(split_destination(Path::new("./Picks/a.nef")).is_ok());
        for good in [
            "Picks/DSC_0001.NEF",
            "Kingfisher 2026-12-18/a b.nef",
            "COM10.nef",
            "console.log",
        ] {
            assert!(
                split_destination(Path::new(good)).is_ok(),
                "{good:?} should be accepted"
            );
        }
        for bad in [
            "",
            "../a.nef",
            "Picks/../../a.nef",
            "/abs/a.nef",
            ".",
            "Picks/C:evil.nef",
            "Picks/C:",
            "a.nef:stream",
            "NUL",
            "Picks/con.txt",
            "lpt1",
            "COM\u{b9}.nef",
            "a.nef.",
            "a.nef ",
            "Picks./a.nef",
            "a?.nef",
            "a\u{7}.nef",
        ] {
            assert!(
                matches!(
                    split_destination(Path::new(bad)),
                    Err(CullError::BadDestination(_))
                ),
                "{bad:?} should be refused"
            );
        }
    }

    #[test]
    fn backslash_is_a_separator_on_windows_and_refused_in_names_elsewhere() {
        let r = split_destination(Path::new("Picks\\a.nef"));
        if cfg!(windows) {
            assert_eq!(r.unwrap().0, vec![OsString::from("Picks")]);
        } else {
            assert!(matches!(r, Err(CullError::BadDestination(_))), "{r:?}");
        }
    }

    #[test]
    fn publishing_never_replaces_a_file_that_appeared_meanwhile() {
        // The race the up-front check cannot close: the target appears after the check.
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join(".imai-tmp-test");
        let target = dir.path().join("a.nef");
        fs::write(&tmp, b"new").unwrap();
        fs::write(&target, b"someone else's").unwrap();
        let err = publish_no_replace(&tmp, &target).unwrap_err();
        assert!(matches!(err, CullError::Exists(_)), "{err}");
        assert_eq!(fs::read(&target).unwrap(), b"someone else's");

        fs::remove_file(&target).unwrap();
        publish_no_replace(&tmp, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(!tmp.exists(), "temporary name removed");
    }

    #[test]
    fn utc_and_csv_formatting() {
        assert_eq!(utc_text(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_text(1_797_132_265), "2026-12-13T03:24:25Z");
        assert_eq!(utc_text(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(csv_field("Picks/a.nef"), "Picks/a.nef");
        assert_eq!(csv_field("a,b \"c\".nef"), "\"a,b \"\"c\"\".nef\"");
    }

    #[test]
    fn log_text_has_no_full_paths() {
        let errors = [
            CullError::Overlap {
                input: PathBuf::from("/media/alice/CARD"),
                output: PathBuf::from("/home/alice/Pictures"),
            },
            CullError::Io {
                op: "read",
                path: PathBuf::from("/home/alice/Pictures/Picks/DSC_1.NEF"),
                source: io::Error::other("I/O error"),
            },
            CullError::VerifyMismatch {
                src: PathBuf::from("/media/alice/CARD/DSC_1.NEF"),
                dest: PathBuf::from("/home/alice/Pictures/DSC_1.NEF"),
            },
            CullError::SourceChanged(PathBuf::from("/media/alice/CARD/DSC_1.NEF")),
            CullError::Exists(PathBuf::from("/home/alice/Pictures/DSC_1.NEF")),
        ];
        for e in &errors {
            let t = e.log_text();
            assert!(!t.contains("alice"), "{t}");
        }
        assert_eq!(errors[1].log_text(), "read DSC_1.NEF: I/O error");
    }

    #[test]
    fn overlap_detection() {
        let a = Path::new("/x/card");
        assert!(check_no_overlap(a, Path::new("/x/card")).is_err());
        assert!(check_no_overlap(a, Path::new("/x/card/out")).is_err());
        assert!(check_no_overlap(a, Path::new("/x")).is_err());
        assert!(check_no_overlap(a, Path::new("/x/card-out")).is_ok());
    }
}

/// Mount points, so a folder inside the output that is another mount (a bind mount of a card
/// folder, say) is refused. Linux reads `/proc/self/mountinfo`; elsewhere, junctions and links
/// are already resolved by canonicalising, and the identity check covers the rest.
mod mounts {
    use std::path::Path;

    /// Whether `dir` (canonical) is a mount point.
    #[cfg(target_os = "linux")]
    pub(super) fn is_mount_point(dir: &Path) -> bool {
        let Ok(info) = std::fs::read_to_string("/proc/self/mountinfo") else {
            return false;
        };
        info.lines()
            .filter_map(|l| l.split(' ').nth(4))
            .any(|m| Path::new(&unescape(m)) == dir)
    }

    /// Whether `dir` is a mount point (not checked on this system).
    #[cfg(not(target_os = "linux"))]
    pub(super) fn is_mount_point(_dir: &Path) -> bool {
        false
    }

    /// mountinfo writes space, tab, newline and backslash as `\ooo`.
    #[cfg(target_os = "linux")]
    fn unescape(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\'
                && i + 3 < b.len()
                && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
            {
                out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
                i += 4;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[cfg(all(test, target_os = "linux"))]
    mod tests {
        #[test]
        fn root_is_a_mount_point_and_escapes_decode() {
            assert!(super::is_mount_point(std::path::Path::new("/")));
            assert_eq!(super::unescape("/media/my\\040card"), "/media/my card");
        }
    }
}
