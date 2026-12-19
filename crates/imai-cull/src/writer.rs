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
//!   which fails if the name exists (check-then-rename only where hard links are unsupported).

use std::ffi::{OsStr, OsString};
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

fn io_err<'a>(op: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> CullError + 'a {
    move |source| CullError::Io {
        op,
        path: path.to_path_buf(),
        source,
    }
}

/// Counter that keeps temporary names unique within this process.
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes into an output folder while guaranteeing the input folder is never touched.
#[derive(Debug, Clone)]
pub struct GuardedWriter {
    input: PathBuf,
    output: PathBuf,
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
        tracing::debug!(input = %input.display(), output = %output.display(), "guarded writer ready");
        Ok(Self { input, output })
    }

    /// The resolved input root.
    pub fn input_root(&self) -> &Path {
        &self.input
    }

    /// The resolved output root.
    pub fn output_root(&self) -> &Path {
        &self.output
    }

    /// Copies `src` to `dest` (relative to the output root). `src` is opened read-only and is
    /// never changed. Returns the final path.
    ///
    /// # Errors
    /// Any [`CullError`]; on error no destination file is left behind.
    pub fn copy_file(&self, src: &Path, dest: &Path) -> Result<PathBuf, CullError> {
        let mut reader = File::open(src).map_err(io_err("open", src))?;
        self.write_with(dest, |out| io::copy(&mut reader, out).map(|_| ()))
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

        // The temporary name does not repeat `name`, so a long file name cannot push it past
        // the file system's limit. The time keeps it unique across processes that share a pid
        // (separate PID namespaces, e.g. two sandboxed copies of Imai).
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let tmp = dir.join(format!(
            ".imai-tmp-{}-{nanos:09}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(io_err("create", &tmp))?;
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
            self.check_inside(&resolved)?;
            // Same folder as the input under another path (a bind mount inside the output).
            if let Some(input_id) = &input_id
                && file_id(&resolved).map_err(io_err("inspect", &resolved))? == *input_id
            {
                return Err(CullError::Escapes(resolved));
            }
            if !resolved.is_dir() {
                return Err(CullError::Escapes(resolved));
            }
            cur = resolved;
        }
        Ok(cur)
    }

    fn check_inside(&self, resolved: &Path) -> Result<(), CullError> {
        if resolved.starts_with(&self.output) && !resolved.starts_with(&self.input) {
            Ok(())
        } else {
            Err(CullError::Escapes(resolved.to_path_buf()))
        }
    }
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
fn is_portable_name(name: &OsStr) -> bool {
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
#[cfg(unix)]
fn file_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_id(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

/// True if the existing folder `inner` is `outer` or inside it, comparing every ancestor of
/// `inner` with `outer` by identity. Both must exist; `inner` must be canonical.
fn is_within(inner: &Path, outer: &Path) -> Result<bool, CullError> {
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
                tracing::warn!(tmp = %tmp.display(), error = %e, "temporary file left behind");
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
        tracing::warn!(dir = %dir.display(), error = %e, "folder fsync failed");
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
    fn overlap_detection() {
        let a = Path::new("/x/card");
        assert!(check_no_overlap(a, Path::new("/x/card")).is_err());
        assert!(check_no_overlap(a, Path::new("/x/card/out")).is_err());
        assert!(check_no_overlap(a, Path::new("/x")).is_err());
        assert!(check_no_overlap(a, Path::new("/x/card-out")).is_ok());
    }
}
