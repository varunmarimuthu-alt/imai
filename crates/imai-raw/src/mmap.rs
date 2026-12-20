// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only access to RAW files: memory-mapped from fixed disks, or copied into memory from
//! removable cards (see [`crate::ReadMode`]).
//!
//! This is the only module in the workspace allowed to use `unsafe`. Each block states why it
//! is sound and what the caller can still observe.

#![allow(unsafe_code)]

use std::fs::File;
use std::path::{Path, PathBuf};

use memmap2::{Mmap, MmapOptions};

use crate::RawError;

/// The largest file [`MappedFile::read`] copies into memory. No RAW comes close (a 150 MP
/// IIQ is about 300 MB); anything bigger is a video or not a photo.
pub const MAX_COPY: u64 = 1 << 30;

/// A file's bytes, read-only: mapped into memory, or copied into it.
///
/// Empty files are not mapped (mapping zero bytes fails on some systems); they read as an
/// empty slice.
#[derive(Debug)]
pub struct MappedFile {
    path: PathBuf,
    data: Data,
}

#[derive(Debug)]
enum Data {
    Empty,
    Mapped(Mmap),
    Copied(Vec<u8>),
    Shared(std::sync::Arc<[u8]>),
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
                data: Data::Empty,
            });
        }
        // SAFETY: `Mmap::map` is unsafe because the returned `&[u8]` promises that the bytes
        // do not change while borrowed, and Imai cannot enforce that for a file other programs
        // can open. What holds and what does not:
        // - The mapping is read-only (PROT_READ / PAGE_READONLY) from a read-only handle, so
        //   nothing in Imai can change the file through it.
        // - If another program writes the file in place while it is mapped, the bytes change
        //   under a live `&[u8]`. That is undefined behaviour in Rust's model, not merely
        //   "different bytes": code that checks a length and reads it again may see two values.
        // - If the file is truncated (Unix; Windows refuses to truncate a mapped file) or the
        //   card or share is removed (both systems), touching a lost page kills Imai with
        //   SIGBUS or EXCEPTION_IN_PAGE_ERROR.
        // Imai accepts this because cameras and Imai never rewrite a RAW in place, and tools
        // that replace files write a new file and rename it, which leaves this mapping intact.
        // The parsers bound the damage: every offset is checked against the slice's length
        // and nothing relies on two reads of the same bytes agreeing. Files on removable
        // media are not mapped at all: `RawFile::open` copies them with `MappedFile::read`.
        let map = unsafe { MmapOptions::new().map(&file) }.map_err(io)?;
        Ok(Self {
            path: path.to_path_buf(),
            data: Data::Mapped(map),
        })
    }

    /// Opens `path` for reading and copies the whole file into memory, so later reads never
    /// touch the disk. Used for removable cards: pulling the card out mid-read gives an error
    /// here instead of crashing Imai later.
    ///
    /// # Errors
    /// [`RawError::Io`] if the file cannot be read; [`RawError::NotRecognised`] if it is larger
    /// than [`MAX_COPY`] (no photo is), without reading it.
    pub fn read(path: &Path) -> Result<Self, RawError> {
        use std::io::Read;
        let io = |source| RawError::Io {
            path: path.to_path_buf(),
            source,
        };
        let file = File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        if len > MAX_COPY {
            return Err(RawError::NotRecognised);
        }
        let mut buf = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        // `take` guards against a file that grows while it is read.
        file.take(MAX_COPY).read_to_end(&mut buf).map_err(io)?;
        let data = if buf.is_empty() {
            Data::Empty
        } else {
            Data::Copied(buf)
        };
        Ok(Self {
            path: path.to_path_buf(),
            data,
        })
    }

    /// Reads `path` into a shared buffer, for callers that read a card file once and hand the
    /// same bytes to several readers (metadata, previews, histogram).
    ///
    /// # Errors
    /// As [`MappedFile::read`].
    pub fn read_shared(path: &Path) -> Result<std::sync::Arc<[u8]>, RawError> {
        let f = Self::read(path)?;
        Ok(match f.data {
            Data::Copied(v) => std::sync::Arc::from(v),
            _ => std::sync::Arc::from(Vec::new()),
        })
    }

    /// A file whose bytes were already read into memory (see [`MappedFile::read_shared`]).
    pub fn from_shared(path: &Path, bytes: std::sync::Arc<[u8]>) -> Self {
        let data = if bytes.is_empty() {
            Data::Empty
        } else {
            Data::Shared(bytes)
        };
        Self {
            path: path.to_path_buf(),
            data,
        }
    }

    /// True if the bytes were copied into memory rather than mapped.
    pub fn is_copied(&self) -> bool {
        matches!(self.data, Data::Copied(_) | Data::Shared(_))
    }

    /// The file's bytes.
    ///
    /// When mapped, they come straight from the file: if another program changes or truncates
    /// it, these bytes change or reading them crashes Imai (see the `SAFETY` note in
    /// [`MappedFile::open`]). Parsers bounds-check every read against this slice's length.
    pub fn bytes(&self) -> &[u8] {
        match &self.data {
            Data::Empty => &[],
            Data::Mapped(m) => m,
            Data::Copied(v) => v,
            Data::Shared(a) => a,
        }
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
    fn read_copies_the_same_bytes() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(b"II*\0 fake tiff header").unwrap();
        let m = MappedFile::read(f.path()).unwrap();
        assert!(m.is_copied());
        assert_eq!(m.bytes(), b"II*\0 fake tiff header");
        assert!(!MappedFile::open(f.path()).unwrap().is_copied());
        let e = tempfile::NamedTempFile::new().unwrap();
        assert!(MappedFile::read(e.path()).unwrap().is_empty());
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
