// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fujifilm RAF: a fixed big-endian header pointing at an embedded JPEG (which carries the
//! EXIF and the Fujifilm maker note) and at the raw data.
//!
//! Header: 16-byte magic `FUJIFILMCCD-RAW `, 4-byte format version, 8-byte camera ID,
//! 32-byte camera name, 4-byte directory version, then (at byte 84) JPEG offset and length,
//! CFA header offset and length, CFA offset and length, all big-endian `u32`.

use std::ops::Range;

use crate::bytes::{Bytes, Endian};

const MAGIC: &[u8] = b"FUJIFILMCCD-RAW ";
const JPEG_DIR: usize = 84;

/// What the RAF header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raf {
    /// Camera name from the header (e.g. "X-T5").
    pub camera: Option<String>,
    /// The embedded JPEG.
    pub jpeg: Option<Range<usize>>,
}

/// True if `data` starts with the RAF magic.
pub fn is_raf(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

/// Parses the RAF header.
pub fn parse(data: &[u8]) -> Option<Raf> {
    if !is_raf(data) {
        return None;
    }
    let b = Bytes::new(data, Endian::Big);
    let name = b.slice(28, 32)?;
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let camera =
        Some(String::from_utf8_lossy(&name[..end]).trim().to_owned()).filter(|s| !s.is_empty());
    let off = b.u32(JPEG_DIR)? as usize;
    let len = b.u32(JPEG_DIR + 4)? as usize;
    let jpeg = off
        .checked_add(len)
        .filter(|&e| len > 0 && e <= data.len())
        .map(|e| off..e)
        .filter(|r| crate::jpeg::is_jpeg(&data[r.clone()]));
    Some(Raf { camera, jpeg })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_offsets_give_no_jpeg() {
        let mut f = MAGIC.to_vec();
        f.resize(100, 0);
        f[28..32].copy_from_slice(b"X-T5");
        f[84..88].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
        f[88..92].copy_from_slice(&100u32.to_be_bytes());
        let r = parse(&f).unwrap();
        assert_eq!(r.camera.as_deref(), Some("X-T5"));
        assert!(r.jpeg.is_none());
        assert!(parse(&f[..50]).is_none());
    }
}
