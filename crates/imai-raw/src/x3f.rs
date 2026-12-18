// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sigma X3F (Foveon): `FOVb` header; the last 4 bytes of the file give the offset of a
//! `SECd` directory of sections (offset, length, type). `IMAG`/`IMA2` sections (`SECi`)
//! with format 18 hold a JPEG preview after a 28-byte header; the `PROP` section (`SECp`)
//! holds UTF-16 name/value pairs such as `CAMMANUF`, `CAMMODEL` and `TIME`.
//! Layout as published in Sigma's X3F format description and implemented in dcraw.

use std::ops::Range;

use crate::bytes::{Bytes, Endian};

const MAX_SECTIONS: usize = 256;
const MAX_PROPS: usize = 1024;

/// What an X3F file holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct X3f {
    /// JPEG previews, absolute ranges.
    pub jpegs: Vec<Range<usize>>,
    /// Properties (name, value) from the PROP section.
    pub props: Vec<(String, String)>,
}

impl X3f {
    /// A property's value.
    pub fn prop(&self, name: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// True if `data` is an X3F file.
pub fn is_x3f(data: &[u8]) -> bool {
    data.starts_with(b"FOVb")
}

/// Parses an X3F file.
pub fn parse(data: &[u8]) -> Option<X3f> {
    if !is_x3f(data) || data.len() < 8 {
        return None;
    }
    let b = Bytes::new(data, Endian::Little);
    let dir = b.u32(data.len() - 4)? as usize;
    if !b.starts_with_at(dir, b"SECd") {
        return None;
    }
    let n = (b.u32(dir + 8)? as usize).min(MAX_SECTIONS);
    let mut out = X3f::default();
    for i in 0..n {
        let e = dir + 12 + i * 12;
        let (Some(off), Some(len), Some(kind)) = (b.u32(e), b.u32(e + 4), b.slice(e + 8, 4)) else {
            break;
        };
        let (off, len) = (off as usize, len as usize);
        let Some(end) = off.checked_add(len).filter(|&x| x <= data.len()) else {
            continue;
        };
        match kind {
            b"IMAG" | b"IMA2" if b.starts_with_at(off, b"SECi") && b.u32(off + 12) == Some(18) => {
                let start = off + 28;
                if start < end && crate::jpeg::is_jpeg(&data[start..end]) {
                    out.jpegs.push(start..end);
                }
            }
            b"PROP" if b.starts_with_at(off, b"SECp") => props(&b, off, end, &mut out),
            _ => {}
        }
    }
    Some(out)
}

fn props(b: &Bytes<'_>, off: usize, end: usize, out: &mut X3f) {
    let (Some(count), Some(format)) = (b.u32(off + 8), b.u32(off + 12)) else {
        return;
    };
    if format != 0 {
        return; // only UTF-16 is defined
    }
    let count = (count as usize).min(MAX_PROPS);
    let chars = off + 24 + count * 8;
    let utf16 = |char_off: usize| -> Option<String> {
        let mut at = chars.checked_add(char_off.checked_mul(2)?)?;
        let mut units = Vec::new();
        while at + 2 <= end && units.len() < 512 {
            let u = b.u16(at)?;
            if u == 0 {
                break;
            }
            units.push(u);
            at += 2;
        }
        Some(String::from_utf16_lossy(&units))
    };
    for i in 0..count {
        let e = off + 24 + i * 8;
        let (Some(n), Some(v)) = (b.u32(e), b.u32(e + 4)) else {
            return;
        };
        if let (Some(name), Some(value)) = (utf16(n as usize), utf16(v as usize)) {
            out.props.push((name, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_is_safe() {
        assert!(parse(b"FOVb").is_none());
        let mut f = b"FOVb".to_vec();
        f.resize(64, 0);
        f.extend_from_slice(b"SECd\0\0\0\0\xff\xff\xff\xff");
        f.extend_from_slice(&64u32.to_le_bytes());
        let x = parse(&f).unwrap();
        assert!(x.jpegs.is_empty() && x.props.is_empty());
    }
}
