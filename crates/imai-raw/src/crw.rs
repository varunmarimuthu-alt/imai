// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Canon CRW: the CIFF container (Canon raws before 2004).
//!
//! Layout (Canon's CIFF specification, as documented by `ExifTool` and dcraw):
//! - byte order (`II`/`MM`), header length (`u32`), `HEAPCCDR`;
//! - the root heap runs from the header to the end of the file. A heap's last 4 bytes give
//!   the offset (from the heap start) of its directory: a `u16` count, then 10-byte entries of
//!   tag, size and offset;
//! - tag bits 14–15 say where the value is (`0x0000` in the heap, `0x4000` inside the entry);
//!   bits 11–13 give the type, where `0x2800`/`0x3000` mean a sub-heap.
//!
//! Read here: `0x2007` `JpgFromRaw` (and `0x2008` thumbnail), `0x080A` make and model,
//! `0x180E` capture time, `0x1810` rotation.

use std::ops::Range;

use crate::bytes::{Bytes, Endian};

const MAX_DEPTH: u8 = 4;
const MAX_ENTRIES: usize = 512;
/// Directory entries read across all heaps. Without a global budget, sub-heaps that point
/// back at their parent make the walk exponential (512 entries at each of 5 levels).
const MAX_TOTAL_ENTRIES: usize = 4096;

/// What the CIFF heaps hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Crw {
    /// Embedded JPEGs (full-size `JpgFromRaw`, small thumbnail), absolute ranges.
    pub jpegs: Vec<Range<usize>>,
    /// Camera maker.
    pub make: Option<String>,
    /// Camera model.
    pub model: Option<String>,
    /// Seconds since 1970, camera local time.
    pub unix_time: Option<u32>,
    /// Rotation in degrees clockwise (0, 90, 180, 270).
    pub rotation: Option<i32>,
}

/// True if `data` is a CIFF file.
pub fn is_crw(data: &[u8]) -> bool {
    matches!(data.get(0..2), Some(b"II" | b"MM")) && data.get(6..14) == Some(b"HEAPCCDR")
}

/// Parses a CRW file.
pub fn parse(data: &[u8]) -> Option<Crw> {
    if !is_crw(data) {
        return None;
    }
    let endian = if &data[0..2] == b"II" {
        Endian::Little
    } else {
        Endian::Big
    };
    let b = Bytes::new(data, endian);
    let hlen = b.u32(2)? as usize;
    if hlen < 14 || hlen > data.len() {
        return None;
    }
    let mut out = Crw::default();
    let mut budget = MAX_TOTAL_ENTRIES;
    heap(&b, hlen, data.len(), 0, &mut budget, &mut out);
    Some(out)
}

fn heap(b: &Bytes<'_>, start: usize, end: usize, depth: u8, budget: &mut usize, out: &mut Crw) {
    if depth > MAX_DEPTH || end < start + 4 || end > b.len() {
        return;
    }
    let Some(dir) = b.u32(end - 4).and_then(|o| start.checked_add(o as usize)) else {
        return;
    };
    let Some(n) = b.u16(dir).map(usize::from) else {
        return;
    };
    if n > MAX_ENTRIES {
        return;
    }
    for i in 0..n {
        let Some(left) = budget.checked_sub(1) else {
            return;
        };
        *budget = left;
        let e = dir + 2 + i * 10;
        let (Some(tag), Some(size), Some(off)) = (b.u16(e), b.u32(e + 2), b.u32(e + 6)) else {
            return;
        };
        let (size, off) = (size as usize, off as usize);
        let in_entry = tag & 0xC000 == 0x4000;
        let value = if in_entry {
            e + 2..e + 10
        } else {
            let Some(s) = start.checked_add(off) else {
                continue;
            };
            let Some(t) = s.checked_add(size) else {
                continue;
            };
            if t > end {
                continue;
            }
            s..t
        };
        let id = tag & 0x3FFF;
        if !in_entry && matches!(tag & 0x3800, 0x2800 | 0x3000) {
            heap(b, value.start, value.end, depth + 1, budget, out);
            continue;
        }
        match id {
            0x2007 | 0x2008 => {
                if b.slice(value.start, 3) == Some(&[0xFF, 0xD8, 0xFF]) {
                    out.jpegs.push(value);
                }
            }
            0x080A => {
                let Some(raw) = b.slice(value.start, value.len()) else {
                    continue;
                };
                let mut parts = raw
                    .split(|&c| c == 0)
                    .map(|p| String::from_utf8_lossy(p).trim().to_owned());
                out.make = parts.next().filter(|s| !s.is_empty());
                out.model = parts.next().filter(|s| !s.is_empty());
            }
            0x180E => out.unix_time = b.u32(value.start).filter(|&t| t > 0),
            0x1810 => out.rotation = b.i32(value.start + 12),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_is_safe() {
        assert!(parse(b"").is_none());
        let mut f = b"II\x1a\0\0\0HEAPCCDR".to_vec();
        f.resize(40, 0xFF);
        let c = parse(&f).unwrap();
        assert_eq!(c.jpegs, []);
    }
}
