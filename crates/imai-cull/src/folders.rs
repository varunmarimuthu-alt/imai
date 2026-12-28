// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Making and renaming folders from the folder chooser, at the user's word: where keepers and
//! imports go is theirs to arrange. The same rules hold as for every write of Imai's: nothing on
//! a card, nothing where photos are read from, and nothing over something that is there.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::writer::{CullError, GuardedWriter, file_id, io_err, is_portable_name, is_within};

/// The folder every camera makes on a card (the DCF standard).
const CAMERA: &str = "DCIM";

/// Whether `dir` is among a camera's own folders: in `DCIM`, on a card or in a copy of one. (The
/// rest of a card is among the folders photos are read from, which the caller gives.)
fn is_cameras(dir: &Path) -> bool {
    dir.ancestors().any(|a| {
        a.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(CAMERA))
    })
}

/// Refuses a folder in one of those photos are read from, or on a card. `dir` is resolved.
fn check_place(dir: &Path, reading: &[PathBuf]) -> Result<(), CullError> {
    if is_cameras(dir) {
        return Err(CullError::ReadOnly(dir.to_path_buf()));
    }
    for r in reading {
        // One that is not there now (a card pulled out) holds nothing.
        if r.exists() && is_within(dir, r)? {
            return Err(CullError::ReadOnly(dir.to_path_buf()));
        }
    }
    Ok(())
}

impl GuardedWriter {
    /// Makes the folder `name` in `parent`. `reading` are the folders photos are read from now.
    ///
    /// # Errors
    /// [`CullError::BadDestination`] for a name not allowed on every system,
    /// [`CullError::ReadOnly`] on a card or where photos are read from, [`CullError::Exists`]
    /// if something has that name, or [`CullError::Io`].
    pub fn new_folder(
        parent: &Path,
        name: &str,
        reading: &[PathBuf],
    ) -> Result<PathBuf, CullError> {
        if !is_portable_name(OsStr::new(name)) {
            return Err(CullError::BadDestination(PathBuf::from(name)));
        }
        let real = fs::canonicalize(parent).map_err(io_err("resolve", parent))?;
        check_place(&real, reading)?;
        fs::create_dir(real.join(name)).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                CullError::Exists(parent.join(name))
            } else {
                io_err("create folder", &parent.join(name))(e)
            }
        })?;
        tracing::info!(op = "new_folder", "made a folder, as asked");
        // The path as the user knows it, not the resolved one (`\\?\C:\…` on Windows).
        Ok(parent.join(name))
    }

    /// Gives the folder `dir` another name in the same place. `reading` are the folders photos
    /// are read from now, `in_use` those Imai writes to now: neither may be `dir` or inside it,
    /// or their paths would no longer be right.
    ///
    /// # Errors
    /// As [`GuardedWriter::new_folder`], and [`CullError::InUse`].
    pub fn rename_folder(
        dir: &Path,
        name: &str,
        reading: &[PathBuf],
        in_use: &[PathBuf],
    ) -> Result<PathBuf, CullError> {
        let bad = || CullError::BadDestination(PathBuf::from(name));
        let (Some(_), Some(parent)) = (dir.file_name(), dir.parent()) else {
            return Err(bad()); // a drive has no name to change here
        };
        if !is_portable_name(OsStr::new(name)) {
            return Err(bad());
        }
        let meta = fs::symlink_metadata(dir).map_err(io_err("inspect", dir))?;
        if !meta.is_dir() {
            return Err(CullError::BadDestination(dir.to_path_buf()));
        }
        let real = fs::canonicalize(dir).map_err(io_err("resolve", dir))?;
        check_place(&real, reading)?;
        for (folders, reads) in [(reading, true), (in_use, false)] {
            for f in folders {
                let Ok(f) = fs::canonicalize(f) else { continue };
                if is_within(&f, &real)? {
                    return Err(if reads {
                        CullError::ReadOnly(dir.to_path_buf())
                    } else {
                        CullError::InUse(dir.to_path_buf())
                    });
                }
            }
        }
        let to = parent.join(name);
        if fs::symlink_metadata(&to).is_ok() {
            // Only another way to write the same name (`birds`, `Birds`) where case is ignored.
            let same = file_id(&to).ok() == file_id(dir).ok();
            if !same || dir.file_name() == Some(OsStr::new(name)) {
                return Err(CullError::Exists(to));
            }
        }
        fs::rename(dir, &to).map_err(io_err("rename", dir))?;
        tracing::info!(op = "rename_folder", "renamed a folder, as asked");
        Ok(to)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn folders_are_made_and_renamed_never_over_another() {
        let t = tempfile::tempdir().unwrap();
        let a = GuardedWriter::new_folder(t.path(), "Kabini 2026", &[]).unwrap();
        assert!(a.is_dir());
        fs::write(a.join("keep.txt"), b"x").unwrap();
        let again = GuardedWriter::new_folder(t.path(), "Kabini 2026", &[]);
        assert!(matches!(again, Err(CullError::Exists(_))));
        let b = GuardedWriter::rename_folder(&a, "Kabini", &[], &[]).unwrap();
        assert_eq!(fs::read(b.join("keep.txt")).unwrap(), b"x");
        assert!(!a.exists());
        // An empty folder in the way is not replaced either.
        fs::create_dir(t.path().join("Empty")).unwrap();
        let over = GuardedWriter::rename_folder(&b, "Empty", &[], &[]);
        assert!(matches!(over, Err(CullError::Exists(_))));
        assert!(b.join("keep.txt").exists());
    }

    #[test]
    fn bad_names_are_refused() {
        let t = tempfile::tempdir().unwrap();
        let a = GuardedWriter::new_folder(t.path(), "a", &[]).unwrap();
        for bad in ["", "..", ".", "a/b", "a\\b", "C:x", "NUL", "x ", "x.", "q?"] {
            assert!(
                matches!(
                    GuardedWriter::new_folder(t.path(), bad, &[]),
                    Err(CullError::BadDestination(_))
                ),
                "{bad:?}"
            );
            assert!(
                matches!(
                    GuardedWriter::rename_folder(&a, bad, &[], &[]),
                    Err(CullError::BadDestination(_))
                ),
                "{bad:?}"
            );
        }
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_folder_imai_writes_to_keeps_its_name() {
        let t = tempfile::tempdir().unwrap();
        let out = t.path().join("Shoots").join("Kabini");
        fs::create_dir_all(&out).unwrap();
        for dir in [out.clone(), t.path().join("Shoots")] {
            let r = GuardedWriter::rename_folder(&dir, "Other", &[], std::slice::from_ref(&out));
            assert!(matches!(r, Err(CullError::InUse(_))));
        }
        // Its neighbours are free.
        let near = GuardedWriter::new_folder(&t.path().join("Shoots"), "Tadoba", &[]).unwrap();
        assert!(GuardedWriter::rename_folder(&near, "Tadoba 1", &[], &[out]).is_ok());
    }
}
