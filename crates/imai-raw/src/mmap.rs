// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only memory mapping of RAW files.
//!
//! This is the only module in the workspace allowed to use `unsafe`. Each block states why it
//! is sound and what the caller can still observe.

#![allow(unsafe_code)]

use std::fs::File;
use std::path::{Path, PathBuf};

use memmap2::{Mmap, MmapOptions};

use crate::RawError;

/// A file mapped read-only into memory.
///
/// Empty files are not mapped (mapping zero bytes fails on some systems); they read as an
/// empty slice.
#[derive(Debug)]
pub struct MappedFile {
    path: PathBuf,
    map: Option<Mmap>,
}

impl MappedFile {
    /// Opens `path` for reading and maps it into memory.
    ///
    /// The file is opened with [`File::open`], which never creates, truncates or writes.
    ///
    /// # Errors
    /// Returns [`RawError::Io`] if the file cannot be opened, measured or mapped.
    pub fn open(path: &Path) -> Result<Self, RawError> {
        let io = |source| RawError::Io {
            path: path.to_path_buf(),
            source,
        };
        let file = File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        if len == 0 {
            return Ok(Self {
                path: path.to_path_buf(),
                map: None,
            });
        }
        // SAFETY: `Mmap::map` is unsafe because the mapped bytes can change if another process
        // writes to or truncates the file while it is mapped. The mapping itself is read-only
        // (Imai never writes through it), so Imai cannot corrupt the file. If the file shrinks
        // underneath us, reading past the new end raises SIGBUS (Unix) or an access violation
        // (Windows); Imai reads RAW files from folders and cards that it never modifies, and a
        // photographer replacing a file mid-cull is the accepted residual risk, recorded in
        // docs/audits/part-1.md. Later parts that parse untrusted bytes copy small headers out
        // first and bounds-check every offset against `len()`.
        let map = unsafe { MmapOptions::new().map(&file) }.map_err(io)?;
        Ok(Self {
            path: path.to_path_buf(),
            map: Some(map),
        })
    }

    /// The mapped bytes.
    pub fn bytes(&self) -> &[u8] {
        self.map.as_deref().unwrap_or(&[])
    }

    /// The length in bytes.
    pub fn len(&self) -> usize {
        self.bytes().len()
    }

    /// True for an empty file.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The path this file was opened from.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn maps_file_contents() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(b"II*\0 fake tiff header").unwrap();
        let m = MappedFile::open(f.path()).unwrap();
        assert_eq!(m.bytes(), b"II*\0 fake tiff header");
        assert_eq!(m.len(), 21);
        assert_eq!(m.path(), f.path());
    }

    #[test]
    fn empty_file_is_empty_slice() {
        let f = tempfile::NamedTempFile::new().unwrap();
        let m = MappedFile::open(f.path()).unwrap();
        assert!(m.is_empty());
    }

    #[test]
    fn missing_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = MappedFile::open(&dir.path().join("nope.nef")).unwrap_err();
        assert!(err.to_string().contains("nope.nef"));
    }

    #[test]
    fn mapping_does_not_modify_the_file() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&[7u8; 4096]).unwrap();
        let before_meta = std::fs::metadata(f.path()).unwrap();
        {
            let m = MappedFile::open(f.path()).unwrap();
            assert_eq!(
                m.bytes().iter().map(|&b| u64::from(b)).sum::<u64>(),
                7 * 4096
            );
        }
        assert_eq!(std::fs::read(f.path()).unwrap(), vec![7u8; 4096]);
        let after_meta = std::fs::metadata(f.path()).unwrap();
        assert_eq!(
            before_meta.modified().unwrap(),
            after_meta.modified().unwrap()
        );
    }
}
