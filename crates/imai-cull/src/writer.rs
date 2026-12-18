// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The guarded writer: the only place in Imai that creates files or folders.
//!
//! Rules it enforces (CLAUDE.md, "Data safety"):
//! - the input root is never written, renamed, moved or deleted, and is opened read-only;
//! - the output root may not be, contain, or sit inside the input root;
//! - destinations are relative paths of plain names (no `..`, no roots, no drive prefixes);
//! - every folder on the way to a destination is checked after symlinks are resolved;
//! - files are copied, never moved: written to a temporary name in the destination folder,
//!   flushed with `fsync`, then renamed into place;
//! - an existing destination is never overwritten.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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
        let planned = resolve_planned(output_root)?;
        check_no_overlap(&input, &planned)?;
        fs::create_dir_all(&planned).map_err(io_err("create folder", &planned))?;
        // Re-resolve after creation: a symlink could have appeared in between.
        let output = fs::canonicalize(&planned).map_err(io_err("resolve", &planned))?;
        check_no_overlap(&input, &output)?;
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

        let mut tmp_name = OsString::from(".");
        tmp_name.push(&name);
        tmp_name.push(format!(
            ".imai-tmp-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let tmp = dir.join(tmp_name);

        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(io_err("create", &tmp))?;
            write_contents(&mut file).map_err(io_err("write", &tmp))?;
            file.sync_all().map_err(io_err("fsync", &tmp))?;
            drop(file);
            // Narrow race: another process could create `target` between the check above and
            // this rename. Imai has a single writer per output folder; recorded in the audit.
            if fs::symlink_metadata(&target).is_ok() {
                return Err(CullError::Exists(target.clone()));
            }
            fs::rename(&tmp, &target).map_err(io_err("rename", &tmp))?;
            sync_dir(&dir);
            Ok(())
        })();

        if let Err(e) = result {
            // Best effort: the temporary file is inside the output folder, never the input.
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(target)
    }

    /// Creates (if needed) and returns the resolved folder `output/parts...`, checking every
    /// step after symlinks are resolved.
    fn ensure_dir(&self, parts: &[OsString]) -> Result<PathBuf, CullError> {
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
            Component::Normal(p) => parts.push(p.to_os_string()),
            Component::CurDir => {}
            _ => return Err(CullError::BadDestination(dest.to_path_buf())),
        }
    }
    let name = parts
        .pop()
        .ok_or_else(|| CullError::BadDestination(dest.to_path_buf()))?;
    Ok((parts, name))
}

/// Resolves a path that may not exist yet: the nearest existing ancestor is canonicalized and
/// the missing tail (plain names only) is appended.
fn resolve_planned(path: &Path) -> Result<PathBuf, CullError> {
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
    let mut resolved = fs::canonicalize(existing).map_err(io_err("resolve", existing))?;
    for name in tail.iter().rev() {
        if Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(CullError::BadDestination(path.to_path_buf()));
        }
        resolved.push(name);
    }
    Ok(resolved)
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
        for bad in ["", "../a.nef", "Picks/../../a.nef", "/abs/a.nef", "."] {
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
    fn overlap_detection() {
        let a = Path::new("/x/card");
        assert!(check_no_overlap(a, Path::new("/x/card")).is_err());
        assert!(check_no_overlap(a, Path::new("/x/card/out")).is_err());
        assert!(check_no_overlap(a, Path::new("/x")).is_err());
        assert!(check_no_overlap(a, Path::new("/x/card-out")).is_ok());
    }
}
