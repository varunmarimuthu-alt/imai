// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! JPEG header walking: frame size and type, and the EXIF block, without decoding pixels.
//!
//! Used to size embedded previews (so the largest can be chosen) and to read standalone
//! camera JPEGs. Only the markers before the first scan are read.

use crate::bytes::{Bytes, Endian};

/// Most markers walked before giving up.
const MAX_MARKERS: usize = 512;

/// Largest frame treated as a preview, in pixels (250 MP; the largest sensors are ~200 MP).
/// Decoding allocates width × height × 3 bytes from the header alone, so a bigger claim in a
/// tiny file must be refused before any allocation.
pub const MAX_PIXELS: u64 = 250_000_000;

/// What the JPEG headers say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegInfo {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The SOF marker (0xC0 baseline, 0xC1 extended, 0xC2 progressive, 0xC3 lossless, …).
    pub sof: u8,
    /// Colour components (1 grey, 3 YCbCr).
    pub components: u8,
    /// Absolute position (in the bytes passed in) of the EXIF TIFF header, if there is one.
    pub exif_at: Option<usize>,
    /// Length of the EXIF block from `exif_at`.
    pub exif_len: usize,
}

impl JpegInfo {
    /// True if a normal decoder (baseline, extended or progressive Huffman) can show it.
    /// Lossless (SOF3, used for raw data in DNG and CR2) and arithmetic-coded frames are not
    /// previews, and neither are frames over [`MAX_PIXELS`].
    pub fn is_displayable(&self) -> bool {
        matches!(self.sof, 0xC0..=0xC2)
            && matches!(self.components, 1 | 3)
            && (1..=MAX_PIXELS).contains(&self.pixels())
    }

    /// Width × height.
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// True if `data` starts with a JPEG start-of-image marker.
pub fn is_jpeg(data: &[u8]) -> bool {
    crate::parts::touched(&data[..data.len().min(3)]);
    data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF
}

/// Reads the JPEG headers of `data`, which must start with SOI.
pub fn info(data: &[u8]) -> Option<JpegInfo> {
    if !is_jpeg(data) {
        return None;
    }
    let b = Bytes::new(data, Endian::Big);
    let mut pos = 2usize;
    let mut out = JpegInfo {
        width: 0,
        height: 0,
        sof: 0,
        components: 0,
        exif_at: None,
        exif_len: 0,
    };
    let mut have_sof = false;
    for _ in 0..MAX_MARKERS {
        // Skip fill bytes.
        while b.u8(pos)? == 0xFF && b.u8(pos + 1)? == 0xFF {
            pos += 1;
        }
        if b.u8(pos)? != 0xFF {
            return None;
        }
        let m = b.u8(pos + 1)?;
        match m {
            0x01 | 0xD0..=0xD7 => {
                pos += 2;
                continue;
            }
            0xD9 | 0xDA => break,
            _ => {}
        }
        let len = usize::from(b.u16(pos + 2)?);
        if len < 2 {
            return None;
        }
        let body = pos + 4;
        match m {
            0xC0..=0xCF if !matches!(m, 0xC4 | 0xC8 | 0xCC) && !have_sof => {
                out.sof = m;
                out.height = u32::from(b.u16(body + 1)?);
                out.width = u32::from(b.u16(body + 3)?);
                out.components = b.u8(body + 5)?;
                have_sof = true;
            }
            0xE1 if out.exif_at.is_none() && b.starts_with_at(body, b"Exif\0\0") => {
                out.exif_at = Some(body + 6);
                out.exif_len = len.saturating_sub(8);
            }
            _ => {}
        }
        pos = pos.checked_add(2)?.checked_add(len)?;
        if have_sof && out.exif_at.is_some() {
            break;
        }
    }
    have_sof.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny(sof: u8, w: u16, h: u16, exif: bool) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        if exif {
            v.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x10]);
            v.extend_from_slice(b"Exif\0\0II*\0\x08\0\0\0");
        }
        v.extend_from_slice(&[0xFF, sof, 0x00, 0x11, 8]);
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        v.extend_from_slice(&[0xFF, 0xD9]);
        v
    }

    #[test]
    fn reads_size_type_and_exif() {
        let j = tiny(0xC0, 640, 427, true);
        let i = info(&j).unwrap();
        assert_eq!(
            (i.width, i.height, i.sof, i.components),
            (640, 427, 0xC0, 3)
        );
        assert_eq!(i.exif_at, Some(12));
        assert!(i.is_displayable());
    }

    #[test]
    fn lossless_is_not_a_preview() {
        assert!(
            !info(&tiny(0xC3, 6000, 4000, false))
                .unwrap()
                .is_displayable()
        );
    }

    #[test]
    fn garbage_is_none() {
        assert!(info(b"").is_none());
        assert!(info(&[0xFF, 0xD8, 0xFF]).is_none());
        assert!(info(&[0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x01]).is_none());
        let mut j = tiny(0xC0, 10, 10, false);
        j.truncate(9);
        assert!(info(&j).is_none());
    }
}
