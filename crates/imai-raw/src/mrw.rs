// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Minolta MRW: `\0MRM`, a big-endian header length, then blocks (`\0PRD`, `\0TTW`, `\0WBG`,
//! `\0RIF`, `\0PAD`), each a 4-byte name and a big-endian length. `\0TTW` holds a TIFF with
//! the EXIF and the Minolta maker note (whose thumbnail is read by [`crate::makernote`]).
//! Layout as documented by `ExifTool` and dcraw.

use std::ops::Range;

use crate::bytes::{Bytes, Endian};

const MAX_BLOCKS: usize = 64;

/// True if `data` is an MRW file.
pub fn is_mrw(data: &[u8]) -> bool {
    data.starts_with(b"\0MRM")
}

/// The `\0TTW` block's data (a TIFF), as an absolute range.
pub fn ttw(data: &[u8]) -> Option<Range<usize>> {
    if !is_mrw(data) {
        return None;
    }
    let b = Bytes::new(data, Endian::Big);
    let end = 8usize.checked_add(b.u32(4)? as usize)?.min(data.len());
    let mut pos = 8;
    for _ in 0..MAX_BLOCKS {
        if pos + 8 > end {
            break;
        }
        let name = b.slice(pos, 4)?;
        let len = b.u32(pos + 4)? as usize;
        let body = pos + 8;
        let stop = body.checked_add(len)?;
        if stop > data.len() {
            return None;
        }
        if name == b"\0TTW" {
            return Some(body..stop);
        }
        pos = stop;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ttw_and_survives_garbage() {
        let mut f = b"\0MRM\0\0\0\x18\0PRD\0\0\0\x00\0TTW\0\0\0\x04II*\0".to_vec();
        f.extend_from_slice(&[0; 8]);
        assert_eq!(ttw(&f), Some(24..28));
        assert!(ttw(b"\0MRM\xff\xff\xff\xff\0TTW\xff\xff\xff\xff").is_none());
        assert!(ttw(b"").is_none());
    }
}
