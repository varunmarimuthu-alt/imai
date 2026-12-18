// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only access to RAW files.
//!
//! This crate only ever opens files for reading. Part 1 provides the memory-mapped reader;
//! later parts add the embedded JPEG, EXIF and maker-note parsing on top of it.
//!
//! `unsafe` is denied in this crate except inside the [`mmap`] module, where every block
//! carries a `SAFETY:` comment.

#![deny(unsafe_code)]

pub mod mmap;

pub use mmap::MappedFile;

/// Errors from reading RAW files.
#[derive(Debug, thiserror::Error)]
pub enum RawError {
    /// The file could not be opened or mapped.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The file that failed.
        path: std::path::PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
}
