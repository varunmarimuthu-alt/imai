// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a photo on a card in parts: its headers first, then only what is asked for.
//!
//! A RAW is 20 to 60 MB, of which the time, the focus point and the place of every embedded
//! picture take a fraction of one, and the picture shown while culling a few more. Reading whole
//! files to put a card's photos in order kept the card busy for minutes; this reads what is
//! needed.
//!
//! The parsers work on a slice as long as the file. Here that slice is empty (zeros the system
//! gives without using memory) except for the parts read so far, and [`touched`] notes every
//! place a parser looks at. If it looked somewhere not read yet, that part is read and the
//! parsing starts again, until nothing is missing. What comes out is therefore what a whole read
//! gives, or, if a file sends the parsers all over the place, the file is read whole after all.

use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::inspect::{Inspection, inspect};
use crate::mmap::MAX_COPY;
use crate::{EmbeddedImage, RawError};

/// Read at first: the headers of most RAWs, maker notes included.
const HEAD: usize = 256 << 10;
/// What is read around a place looked at.
const BLOCK: usize = 64 << 10;
/// Files up to this size are read whole.
const SMALL: usize = 1 << 20;
/// Rounds of reading and parsing before the file is read whole.
const ROUNDS: usize = 12;

/// Places looked at while parsing a file of which only parts are there.
struct Watch {
    /// Where the slice starts in memory, and its length.
    base: usize,
    len: usize,
    /// Read already: sorted, apart from each other.
    have: Vec<Range<usize>>,
    /// Looked at, but not read.
    missing: Vec<Range<usize>>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Notes that a parser is about to look at `bytes`. Every read of a file's bytes in this crate
/// passes here; it does nothing unless a file is being read in parts.
pub(crate) fn touched(bytes: &[u8]) {
    WATCH.with_borrow_mut(|w| {
        let Some(w) = w else { return };
        let Some(start) = (bytes.as_ptr() as usize).checked_sub(w.base) else {
            return; // a copy of something, not the file
        };
        let end = start + bytes.len();
        if bytes.is_empty() || end > w.len {
            return;
        }
        if !w.have.iter().any(|h| h.start <= start && end <= h.end) {
            w.missing.push(start..end);
        }
    });
}

/// Whole blocks around the ranges, those that touch put together.
fn blocks(mut ranges: Vec<Range<usize>>, len: usize) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        let start = r.start / BLOCK * BLOCK;
        let end = r.end.div_ceil(BLOCK).saturating_mul(BLOCK).min(len);
        match out.last_mut() {
            Some(l) if l.end >= start => l.end = l.end.max(end),
            _ => out.push(start..end),
        }
    }
    out
}

/// Bytes read when they are first asked for.
type Held = OnceLock<Box<[u8]>>;

/// A file read in parts.
#[derive(Debug)]
pub(crate) struct Parts {
    path: PathBuf,
    /// The embedded pictures, each read when first asked for.
    images: Vec<(Range<usize>, Held)>,
    /// The whole file, read when the RAW data is asked for.
    whole: Held,
    /// One read at a time: two threads asking for the same picture share it.
    reading: Mutex<()>,
}

impl Parts {
    /// Reads what the parsers need of `path`, and what they make of it. `None` if the file is
    /// better read whole: small, not known to them, or needing most of it.
    ///
    /// # Errors
    /// [`RawError::Io`] if the file cannot be read.
    pub(crate) fn open(path: &Path) -> Result<Option<(Self, Inspection)>, RawError> {
        let io = |source| RawError::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut file = File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        let Some(len) = usize::try_from(len).ok().filter(|_| len <= MAX_COPY) else {
            return Err(RawError::NotRecognised);
        };
        if len <= SMALL {
            return Ok(None);
        }
        let mut buf = vec![0u8; len];
        let mut have = Vec::new();
        let mut wanted = blocks(vec![0..HEAD; 1], len);
        for _ in 0..ROUNDS {
            for r in &wanted {
                file.seek(SeekFrom::Start(r.start as u64)).map_err(io)?;
                file.read_exact(&mut buf[r.clone()]).map_err(io)?;
            }
            have.append(&mut wanted);
            have = blocks(have, len);
            if have.iter().map(ExactSizeIterator::len).sum::<usize>() > len / 2 {
                return Ok(None);
            }
            WATCH.set(Some(Watch {
                base: buf.as_ptr() as usize,
                len,
                have: have.clone(),
                missing: Vec::new(),
            }));
            let watching = StopWatching;
            let found = inspect(&buf);
            let missing = WATCH.take().map(|w| w.missing).unwrap_or_default();
            drop(watching);
            if missing.is_empty() {
                return Ok(found.ok().map(|i| (Self::new(path, &i), i)));
            }
            wanted = blocks(missing, len);
        }
        Ok(None)
    }

    fn new(path: &Path, i: &Inspection) -> Self {
        Self {
            path: path.to_path_buf(),
            images: i
                .images
                .iter()
                .map(|j| (j.range.clone(), OnceLock::new()))
                .collect(),
            whole: OnceLock::new(),
            reading: Mutex::new(()),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// An embedded picture's bytes.
    ///
    /// # Errors
    /// [`RawError::Io`] if they cannot be read now; asked again, they are read again.
    pub(crate) fn image(&self, j: &EmbeddedImage) -> Result<&[u8], RawError> {
        let Some((range, at)) = self.images.iter().find(|(r, _)| *r == j.range) else {
            return Err(RawError::NoPreview);
        };
        if let Some(w) = self.whole.get() {
            return w.get(range.clone()).ok_or(RawError::NoPreview);
        }
        self.once(at, range.clone())
    }

    /// The whole file.
    ///
    /// # Errors
    /// As [`Self::image`].
    #[cfg(feature = "full-decode")]
    pub(crate) fn whole(&self) -> Result<&[u8], RawError> {
        self.once(&self.whole, 0..usize::MAX)
    }

    /// Bytes held in memory now.
    pub(crate) fn held(&self) -> usize {
        let whole = self.whole.get().map_or(0, |b| b.len());
        let images = self.images.iter().filter_map(|(_, b)| b.get());
        whole + images.map(|b| b.len()).sum::<usize>()
    }

    fn once<'a>(&self, at: &'a Held, range: Range<usize>) -> Result<&'a [u8], RawError> {
        if let Some(b) = at.get() {
            return Ok(b);
        }
        let _one = self
            .reading
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(b) = at.get() {
            return Ok(b);
        }
        let read = self.read(range).map_err(|source| RawError::Io {
            path: self.path.clone(),
            source,
        })?;
        Ok(at.get_or_init(|| read))
    }

    /// A range of the file, or all of it for `0..usize::MAX`.
    fn read(&self, range: Range<usize>) -> io::Result<Box<[u8]>> {
        let mut file = File::open(&self.path)?;
        let mut out = Vec::new();
        if range.end == usize::MAX {
            file.take(MAX_COPY).read_to_end(&mut out)?;
        } else {
            file.seek(SeekFrom::Start(range.start as u64))?;
            out.resize(range.len(), 0);
            file.read_exact(&mut out)?;
        }
        Ok(out.into_boxed_slice())
    }
}

/// Ends the watching even if a parser panics: the thread may go on to read other files.
struct StopWatching;

impl Drop for StopWatching {
    fn drop(&mut self) {
        WATCH.set(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn blocks_are_whole_sorted_and_joined() {
        let len = 10 * BLOCK + 7;
        let got = blocks(
            vec![
                3 * BLOCK + 5..3 * BLOCK + 9,
                1..2,
                BLOCK..BLOCK + 1,
                len - 2..len,
            ],
            len,
        );
        assert_eq!(got, [0..2 * BLOCK, 3 * BLOCK..4 * BLOCK, 10 * BLOCK..len]);
    }

    /// Every kind of file, made as big as a real one, says the same read in parts as whole.
    #[test]
    fn parts_say_what_the_whole_file_says() {
        let dir = tempfile::tempdir().unwrap();
        let mut in_parts = 0;
        for (_, name, mut bytes) in fixtures::all().into_iter().chain(fixtures::extra()) {
            // Sigma's directory is found from the end of the file, so it cannot be made longer
            // this way; it is small and read whole.
            if !bytes.starts_with(b"FOVb") {
                bytes.resize(24 << 20, 0xA5);
            }
            let p = dir.path().join(name);
            std::fs::write(&p, &bytes).unwrap();
            let whole = inspect(&bytes).unwrap();
            let Some((parts, i)) = Parts::open(&p).unwrap() else {
                continue;
            };
            in_parts += 1;
            assert_eq!(format!("{whole:?}"), format!("{i:?}"), "{name}");
            assert_eq!(parts.held(), 0, "{name}: nothing kept until asked for");
            for j in &i.images {
                assert_eq!(parts.image(j).unwrap(), &bytes[j.range.clone()], "{name}");
            }
        }
        assert!(in_parts >= 9, "only {in_parts} kinds were read in parts");
    }

    /// Headers and pictures far apart, as in real files: what is in between is not read.
    #[test]
    fn far_places_are_fetched_and_nothing_else() {
        let far = 20 << 20;
        let mut bytes = fixtures::nef(6, 0);
        let whole = inspect(&bytes).unwrap();
        // The largest picture's bytes moved far away, and every pointer to it with them.
        let j = whole.preview.clone().unwrap();
        let to_u32 = |v: usize| u32::try_from(v).unwrap();
        let (from, to) = (to_u32(j.range.start), to_u32(far));
        // The value of a JPEGInterchangeFormat entry: tag, type, count, then this.
        let at: Vec<usize> = (8..bytes.len() - 4)
            .filter(|&i| {
                let tag = [bytes[i - 8], bytes[i - 7]];
                (tag == [1, 2] || tag == [2, 1])
                    && (bytes[i..i + 4] == from.to_le_bytes()
                        || bytes[i..i + 4] == from.to_be_bytes())
            })
            .collect();
        assert_eq!(at.len(), 1, "one pointer to the preview");
        let new = if bytes[at[0]..at[0] + 4] == from.to_le_bytes() {
            to.to_le_bytes()
        } else {
            to.to_be_bytes()
        };
        let picture = bytes[j.range.clone()].to_vec();
        bytes[at[0]..at[0] + 4].copy_from_slice(&new);
        bytes.resize(far, 0x5A);
        bytes.extend_from_slice(&picture);
        bytes.resize(30 << 20, 0x5A);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("FAR.NEF");
        std::fs::write(&p, &bytes).unwrap();
        let (parts, i) = Parts::open(&p).unwrap().unwrap();
        assert_eq!(format!("{i:?}"), format!("{:?}", inspect(&bytes).unwrap()));
        let found = i.preview.unwrap();
        assert_eq!(found.range.start, far);
        assert_eq!(parts.image(&found).unwrap(), picture);
        assert_eq!(parts.held(), picture.len());
    }

    /// A read that fails is not remembered as the photo's: the card may come back.
    #[test]
    fn a_failed_read_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("A.NEF");
        let mut bytes = fixtures::nef(1, 0);
        bytes.resize(4 << 20, 0);
        std::fs::write(&p, &bytes).unwrap();
        let (parts, i) = Parts::open(&p).unwrap().unwrap();
        let j = i.preview.unwrap();
        std::fs::remove_file(&p).unwrap();
        assert!(matches!(parts.image(&j), Err(RawError::Io { .. })));
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(parts.image(&j).unwrap(), &bytes[j.range.clone()]);
    }
}
