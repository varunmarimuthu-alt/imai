// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Canon CR3: an ISO base media file (boxes).
//!
//! Layout used here (as documented for CR3 by the community, e.g. `ExifTool` and LibRaw):
//! - `ftyp` with brand `crx `;
//! - `moov` → Canon `uuid` box holding `CMT1` (TIFF IFD0), `CMT2` (EXIF IFD), `CMT3` (Canon
//!   maker note), `CMT4` (GPS), each a complete little TIFF, and `THMB` (small JPEG);
//! - `moov` → `trak` boxes; the first track's sample is the full-size JPEG
//!   (`stsz` gives its size, `co64`/`stco` its offset);
//! - a top-level preview `uuid` box holding `PRVW` (a 1620-pixel JPEG).
//!
//! JPEGs inside `THMB` and `PRVW` are found by looking for the SOI marker near the start of
//! the box rather than trusting a fixed layout.

use std::ops::Range;

use crate::bytes::{Bytes, Endian};

const CANON_UUID: [u8; 16] = [
    0x85, 0xC0, 0xB6, 0x87, 0x82, 0x0F, 0x11, 0xE0, 0x81, 0x11, 0xF4, 0xCE, 0x46, 0x2B, 0x6A, 0x48,
];
const PREVIEW_UUID: [u8; 16] = [
    0xEA, 0xF4, 0x2B, 0x5E, 0x1C, 0x98, 0x4B, 0x88, 0xB9, 0xFB, 0xB7, 0xDC, 0x40, 0x6E, 0x4D, 0x16,
];

/// Boxes visited before giving up.
const MAX_BOXES: usize = 4096;
/// How far into a THMB/PRVW box the JPEG may start.
const SOI_WINDOW: usize = 64;

/// What was found in a CR3 file. Ranges are absolute byte ranges in the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cr3 {
    /// `CMT1`…`CMT4` (IFD0, EXIF, Canon maker note, GPS), each a TIFF.
    pub cmt: [Option<Range<usize>>; 4],
    /// The `THMB` JPEG.
    pub thumbnail: Option<Range<usize>>,
    /// The `PRVW` JPEG.
    pub preview: Option<Range<usize>>,
    /// First sample of each track, in order (track 1 is the full-size JPEG).
    pub track_samples: Vec<Range<usize>>,
}

#[derive(Debug, Clone, Copy)]
struct BoxHdr {
    kind: [u8; 4],
    /// Payload start (after size, type and, for `uuid`, the 16-byte user type).
    body: usize,
    end: usize,
    uuid: Option<[u8; 16]>,
}

/// True if `data` looks like a CR3 (`ftyp` with brand `crx `).
pub fn is_cr3(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") && data.get(8..12) == Some(b"crx ")
}

/// Boxes directly inside `range`.
fn children(b: &Bytes<'_>, range: Range<usize>, budget: &mut usize) -> Vec<BoxHdr> {
    let mut out = Vec::new();
    let mut pos = range.start;
    while pos < range.end && *budget > 0 {
        *budget -= 1;
        let Some(size32) = b.u32(pos) else { break };
        let Some(kind) = b
            .slice(pos + 4, 4)
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
        else {
            break;
        };
        let (size, mut body) = match size32 {
            0 => (range.end - pos, pos + 8),
            1 => match b.u64(pos + 8).and_then(crate::bytes::to_usize) {
                Some(s) => (s, pos + 16),
                None => break,
            },
            s => (s as usize, pos + 8),
        };
        let Some(end) = pos.checked_add(size) else {
            break;
        };
        if size < 8 || end > range.end || body > end {
            break;
        }
        let mut uuid = None;
        if &kind == b"uuid" {
            let Some(u) = b.slice(body, 16).and_then(|s| <[u8; 16]>::try_from(s).ok()) else {
                break;
            };
            uuid = Some(u);
            body += 16;
            if body > end {
                break;
            }
        }
        out.push(BoxHdr {
            kind,
            body,
            end,
            uuid,
        });
        pos = end;
    }
    out
}

fn find(boxes: &[BoxHdr], kind: [u8; 4]) -> Option<&BoxHdr> {
    boxes.iter().find(|h| h.kind == kind)
}

/// Locates a JPEG near the start of `range`: the SOI must be within [`SOI_WINDOW`] bytes.
fn jpeg_in(b: &Bytes<'_>, range: Range<usize>) -> Option<Range<usize>> {
    let window = b.slice(range.start, (range.end - range.start).min(SOI_WINDOW))?;
    let soi = window.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
    Some(range.start + soi..range.end)
}

/// Parses a CR3 file. Returns `None` if it is not one.
pub fn parse(data: &[u8]) -> Option<Cr3> {
    if !is_cr3(data) {
        return None;
    }
    let b = Bytes::new(data, Endian::Big);
    let mut budget = MAX_BOXES;
    let top = children(&b, 0..data.len(), &mut budget);
    let mut out = Cr3::default();

    if let Some(moov) = find(&top, *b"moov") {
        let moov_kids = children(&b, moov.body..moov.end, &mut budget);
        if let Some(canon) = moov_kids.iter().find(|h| h.uuid == Some(CANON_UUID)) {
            for h in children(&b, canon.body..canon.end, &mut budget) {
                match &h.kind {
                    b"CMT1" => out.cmt[0] = Some(h.body..h.end),
                    b"CMT2" => out.cmt[1] = Some(h.body..h.end),
                    b"CMT3" => out.cmt[2] = Some(h.body..h.end),
                    b"CMT4" => out.cmt[3] = Some(h.body..h.end),
                    b"THMB" => out.thumbnail = jpeg_in(&b, h.body..h.end),
                    _ => {}
                }
            }
        }
        for trak in moov_kids.iter().filter(|h| &h.kind == b"trak") {
            if let Some(r) = first_sample(&b, trak, &mut budget) {
                out.track_samples.push(r);
            }
        }
    }
    if let Some(prv) = top.iter().find(|h| h.uuid == Some(PREVIEW_UUID)) {
        // The PRVW box follows 8 bytes of header inside the uuid box.
        let inner = children(&b, (prv.body + 8).min(prv.end)..prv.end, &mut budget);
        if let Some(p) = find(&inner, *b"PRVW") {
            out.preview = jpeg_in(&b, p.body..p.end);
        }
    }
    Some(out)
}

/// The byte range of a track's first sample (`stsz` + `co64`/`stco`).
fn first_sample(b: &Bytes<'_>, trak: &BoxHdr, budget: &mut usize) -> Option<Range<usize>> {
    let mdia = *find(&children(b, trak.body..trak.end, budget), *b"mdia")?;
    let minf = *find(&children(b, mdia.body..mdia.end, budget), *b"minf")?;
    let stbl_kids = {
        let stbl = *find(&children(b, minf.body..minf.end, budget), *b"stbl")?;
        children(b, stbl.body..stbl.end, budget)
    };
    let stsz = find(&stbl_kids, *b"stsz")?;
    // Full box: version/flags, sample_size, sample_count, then sizes if sample_size == 0.
    let fixed = b.u32(stsz.body + 4)?;
    let size = if fixed != 0 {
        fixed
    } else {
        b.u32(stsz.body + 12)?
    };
    let offset = if let Some(co64) = find(&stbl_kids, *b"co64") {
        (b.u32(co64.body + 4)? > 0).then_some(())?;
        crate::bytes::to_usize(b.u64(co64.body + 8)?)?
    } else {
        let stco = find(&stbl_kids, *b"stco")?;
        (b.u32(stco.body + 4)? > 0).then_some(())?;
        b.u32(stco.body + 8)? as usize
    };
    let end = offset.checked_add(size as usize)?;
    (end <= b.len() && size > 0).then_some(offset..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_cr3_and_garbage() {
        assert!(parse(b"").is_none());
        assert!(parse(b"\0\0\0\x18ftypisom").is_none());
        // A CR3 header with a box claiming to be enormous.
        let mut f = b"\0\0\0\x18ftypcrx \0\0\0\x01crx isom".to_vec();
        f.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
        f.extend_from_slice(b"moov");
        let c = parse(&f).unwrap();
        assert_eq!(c, Cr3::default());
    }
}
