// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The read-only RAW engine.
//!
//! Given a path, [`RawFile::open`] opens the file read-only (memory-mapped from a fixed disk,
//! copied into memory from a removable card) and reads, without decoding the raw data:
//! - the largest embedded JPEG preview and a small thumbnail;
//! - metadata: camera, lens, exposure, capture time with sub-seconds, orientation, GPS, burst
//!   hints, and the focus point (Nikon, Canon, Sony) in the upright preview's coordinates.
//!
//! Supported containers: NEF (including HE/HE*), CR2, CR3, ARW, RAF, DNG, ORF, RW2, PEF and
//! standalone camera JPEGs. Every offset read from a file is bounds-checked; malformed files
//! give errors, never panics.
//!
//! [`RawFile::decode_preview`] decodes the preview with zune-jpeg, applies the orientation and
//! fits it to a requested size. With the `full-decode` feature, `full::raw_histogram`
//! decodes the sensor data with rawler for a true RAW histogram.
//!
//! Unsafe code is denied in this crate except inside the [`mmap`] module, where every block
//! carries a `SAFETY:` comment.

#![deny(unsafe_code)]
// Parsers name offsets, widths and heights with single letters, as the format specs do.
#![allow(clippy::many_single_char_names)]

pub mod bmff;
pub mod bytes;
pub mod crw;
pub mod decode;
pub mod exif;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
#[cfg(feature = "full-decode")]
pub mod full;
pub mod histogram;
pub mod inspect;
pub mod jpeg;
pub mod makernote;
pub mod media;
pub mod mmap;
pub mod model;
pub mod mrw;
mod parts;
pub mod raf;
pub mod tiff;
pub mod x3f;

use std::path::{Path, PathBuf};

pub use decode::{RgbImage, StoredPreview};
pub use histogram::{Histogram, HistogramSource};
pub use inspect::{Inspection, inspect};
pub use mmap::MappedFile;
pub use model::{
    BurstHints, CaptureTime, EmbeddedImage, FocusArea, Format, Gps, ImageKind, Metadata,
    Orientation,
};

/// Errors from reading RAW files.
#[derive(Debug, thiserror::Error)]
pub enum RawError {
    /// The file could not be opened or mapped.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The file that failed.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The bytes are not a format Imai reads. Callers importing a folder count these files as
    /// skipped.
    #[error("not a supported RAW or JPEG file")]
    NotRecognised,
    /// The file has no displayable embedded JPEG.
    #[error("no embedded preview found")]
    NoPreview,
    /// Decoding an image failed.
    #[error("cannot decode image: {0}")]
    Decode(String),
    /// The operation is not supported for this file (e.g. full decode of Nikon HE*).
    #[error("not supported: {0}")]
    Unsupported(String),
}

/// How [`RawFile::open_with`] reads a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadMode {
    /// Copy from removable media, map from fixed disks (decided by [`media::is_removable`]).
    #[default]
    Auto,
    /// Memory-map the file: fastest, for fixed disks.
    Mapped,
    /// Read what is asked for into memory: for cards that may be pulled out, and are slow. The
    /// headers first, then each embedded picture when it is wanted; the whole file only for the
    /// RAW data, or if its headers cannot be told apart from the rest.
    Copied,
}

/// File extensions handed to rawler when Imai's own parsers do not recognise the file. Any
/// other file that the parsers reject (a video, a sidecar, a damaged file) is skipped without
/// being read further.
pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "ari", "arw", "bay", "cap", "cr2", "cr3", "crw", "dcr", "dcs", "dng", "drf", "eip",
    "erf", "fff", "gpr", "iiq", "k25", "kdc", "mdc", "mef", "mos", "mrw", "nef", "nrw", "orf",
    "ori", "pef", "ptx", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

/// True if `path` has one of the [`RAW_EXTENSIONS`] (any case).
#[must_use]
pub fn has_raw_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| RAW_EXTENSIONS.iter().any(|r| r.eq_ignore_ascii_case(e)))
}

/// An open file (read-only: mapped, copied, or read in parts) and what was read from it.
#[derive(Debug)]
pub struct RawFile {
    source: Source,
    inspection: Inspection,
}

#[derive(Debug)]
enum Source {
    Whole(MappedFile),
    Parts(parts::Parts),
}

impl RawFile {
    /// Opens `path` read-only and inspects it, copying what is needed of it into memory if it is
    /// on a removable card ([`ReadMode::Auto`]).
    ///
    /// # Errors
    /// [`RawError::Io`] if it cannot be read, [`RawError::NotRecognised`] if it is not a
    /// supported format (count it as skipped).
    pub fn open(path: &Path) -> Result<Self, RawError> {
        Self::open_with(path, ReadMode::Auto)
    }

    /// Opens `path` read-only with the given [`ReadMode`]. Importers decide the mode once per
    /// folder with [`media::is_removable`] instead of letting every file ask.
    ///
    /// With the `full-decode` feature, a file the fast parsers do not recognise is passed to
    /// rawler only if it has a RAW extension ([`RAW_EXTENSIONS`]).
    ///
    /// # Errors
    /// As [`RawFile::open`].
    pub fn open_with(path: &Path, mode: ReadMode) -> Result<Self, RawError> {
        let copy = match mode {
            ReadMode::Auto => media::is_removable(path),
            ReadMode::Mapped => false,
            ReadMode::Copied => true,
        };
        // From a card: the headers now, each picture when it is asked for.
        if copy && let Some((parts, inspection)) = parts::Parts::open(path)? {
            return Ok(Self {
                source: Source::Parts(parts),
                inspection,
            });
        }
        let map = if copy {
            MappedFile::read(path)?
        } else {
            MappedFile::open(path)?
        };
        let inspection = match inspect(map.bytes()) {
            Ok(i) => i,
            // With full-decode, RAW files the fast parsers do not know go to rawler.
            #[cfg(feature = "full-decode")]
            Err(RawError::NotRecognised) if has_raw_extension(path) => {
                full::probe(path, map.is_copied().then(|| map.bytes()))?
            }
            Err(e) => return Err(e),
        };
        Ok(Self {
            source: Source::Whole(map),
            inspection,
        })
    }

    /// The whole file's bytes, if it is read into memory rather than mapped, for the RAW
    /// decoder, which would otherwise read the card itself. Not read for a file it refuses.
    #[cfg(feature = "full-decode")]
    pub(crate) fn held_bytes(&self) -> Result<Option<&[u8]>, RawError> {
        match &self.source {
            Source::Whole(m) => Ok(m.is_copied().then(|| m.bytes())),
            Source::Parts(p) => {
                full::check_supported(&self.inspection)?;
                p.whole().map(Some)
            }
        }
    }

    /// The stored bytes of one of the embedded images.
    fn stored(&self, j: &EmbeddedImage) -> Result<&[u8], RawError> {
        match &self.source {
            Source::Whole(m) => m.bytes().get(j.range.clone()).ok_or(RawError::NoPreview),
            Source::Parts(p) => p.image(j),
        }
    }

    /// True if the file is read into memory (removable media) rather than mapped.
    pub fn is_copied(&self) -> bool {
        match &self.source {
            Source::Whole(m) => m.is_copied(),
            Source::Parts(_) => true,
        }
    }

    /// Bytes of the file held in memory now.
    pub fn held(&self) -> usize {
        match &self.source {
            Source::Whole(m) if m.is_copied() => m.len(),
            Source::Whole(_) => 0,
            Source::Parts(p) => p.held(),
        }
    }

    /// The path it was opened from.
    pub fn path(&self) -> &Path {
        match &self.source {
            Source::Whole(m) => m.path(),
            Source::Parts(p) => p.path(),
        }
    }

    /// Everything read from the file.
    pub fn inspection(&self) -> &Inspection {
        &self.inspection
    }

    /// The metadata.
    pub fn metadata(&self) -> &Metadata {
        &self.inspection.metadata
    }

    /// The container format.
    pub fn format(&self) -> Format {
        self.inspection.format
    }

    /// The preview's bytes as stored (a JPEG, or raw RGB: see [`EmbeddedImage::kind`]).
    pub fn preview_bytes(&self) -> Option<&[u8]> {
        self.inspection
            .preview
            .as_ref()
            .and_then(|p| self.stored(p).ok())
    }

    /// The thumbnail's bytes as stored, if the file has one.
    pub fn thumbnail_bytes(&self) -> Option<&[u8]> {
        self.inspection
            .thumbnail
            .as_ref()
            .and_then(|p| self.stored(p).ok())
    }

    /// Renders the frame from its raw data alone, upright, fitted inside `fit`: what the
    /// sensor recorded rather than the camera's JPEG. Slow; run on a worker thread.
    ///
    /// # Errors
    /// [`RawError::Unsupported`] or [`RawError::Decode`].
    #[cfg(feature = "full-decode")]
    pub fn develop_raw(&self, fit: Option<(u32, u32)>) -> Result<RgbImage, RawError> {
        full::developed_raw(self.path(), self.held_bytes()?, &self.inspection, fit)
    }

    /// Decodes the preview, upright, fitted inside `fit` (width, height) if given. If the
    /// preview's data is damaged (its headers read but its body does not decode), the next
    /// largest embedded image is used instead.
    ///
    /// # Errors
    /// [`RawError::NoPreview`] or [`RawError::Decode`] (the preview's own error).
    pub fn decode_preview(&self, fit: Option<(u32, u32)>) -> Result<RgbImage, RawError> {
        if self.inspection.preview.is_none() {
            // No embedded image: with full-decode, develop one from the raw data.
            #[cfg(feature = "full-decode")]
            return full::developed_preview(self.path(), self.held_bytes()?, &self.inspection, fit);
            #[cfg(not(feature = "full-decode"))]
            return Err(RawError::NoPreview);
        }
        let o = self.inspection.metadata.orientation;
        let mut first_err = None;
        // `images` is sorted largest first and starts with the preview.
        for j in &self.inspection.images {
            let decoded = self
                .stored(j)
                .and_then(|bytes| decode::decode_image(bytes, j, o, fit));
            match decoded {
                Ok(img) => return Ok(img),
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        Err(first_err.unwrap_or(RawError::NoPreview))
    }

    /// Decodes the preview at its own size, as stored, to cut upright parts out of it. The next
    /// largest embedded image takes the place of a damaged one, as in [`Self::decode_preview`].
    ///
    /// # Errors
    /// As [`Self::decode_preview`].
    pub fn stored_preview(&self) -> Result<StoredPreview, RawError> {
        let orientation = self.inspection.metadata.orientation;
        for j in &self.inspection.images {
            if let Ok(bytes) = self.stored(j)
                && let Ok(img) = decode::decode_image(bytes, j, Orientation::from_exif(1), None)
            {
                return Ok(StoredPreview::new(img, orientation));
            }
        }
        // Developed from the raw data if there is no picture inside (upright already), or the
        // reason why nothing can be shown.
        self.decode_preview(None)
            .map(|img| StoredPreview::new(img, Orientation::from_exif(1)))
    }

    /// Decodes a thumbnail fitted inside `fit`, from the smallest embedded JPEG that is at
    /// least that big (so a 320-pixel thumbnail of a NEF comes from its 640-pixel maker-note
    /// preview, not its 45-megapixel one). Falls back to the preview.
    ///
    /// # Errors
    /// [`RawError::NoPreview`] or [`RawError::Decode`].
    pub fn decode_thumbnail(&self, fit: (u32, u32)) -> Result<RgbImage, RawError> {
        let o = self.inspection.metadata.orientation;
        // `jpegs` is sorted largest first, so walk it backwards.
        for j in self.inspection.images.iter().rev() {
            let (w, h) = j.upright_size(o);
            if w < fit.0 && h < fit.1 {
                continue;
            }
            if let Ok(bytes) = self.stored(j)
                && let Ok(img) = decode::decode_image(bytes, j, o, Some(fit))
            {
                return Ok(img);
            }
        }
        self.decode_preview(Some(fit))
    }

    /// True RAW histogram (feature `full-decode`). Slow: run on a worker thread.
    ///
    /// # Errors
    /// [`RawError::Unsupported`] or [`RawError::Decode`].
    #[cfg(feature = "full-decode")]
    pub fn raw_histogram(&self) -> Result<full::RawHistogram, RawError> {
        full::raw_histogram(self.path(), self.held_bytes()?, &self.inspection)
    }
}
