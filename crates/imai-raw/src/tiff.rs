// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! TIFF structures: the header and image file directories (IFDs).
//!
//! NEF, CR2, ARW, DNG, PEF, ORF and RW2 are TIFF files (ORF and RW2 with their own magic
//! numbers), and EXIF and most maker notes use the same IFD layout. Offsets inside a TIFF are
//! relative to its header, which is not always the start of the file (EXIF inside a JPEG,
//! Nikon maker notes), so [`Tiff`] keeps the header position as `base`.
//!
//! Limits keep hostile files cheap: at most [`MAX_ENTRIES`] entries per IFD, and the IFD chain
//! is cut at [`MAX_CHAIN`] links or at the first repeated offset.

use crate::bytes::{Bytes, Endian};

/// Largest IFD accepted. Real ones have a few hundred entries at most.
pub const MAX_ENTRIES: usize = 1024;
/// Longest IFD chain followed.
pub const MAX_CHAIN: usize = 16;

/// Magic numbers accepted after the byte-order mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Magic {
    /// 42: standard TIFF (NEF, CR2, ARW, DNG, PEF, EXIF).
    Tiff,
    /// 0x55: Panasonic RW2.
    Rw2,
    /// "RO" / "OR": Olympus ORF.
    Orf,
    /// "RS" / "SR": older Olympus ORF.
    OrfS,
}

/// A TIFF structure inside `data`, with its header at `base`.
#[derive(Debug, Clone, Copy)]
pub struct Tiff<'a> {
    /// All bytes the offsets may point into (usually the whole file).
    pub data: Bytes<'a>,
    /// Where the TIFF header starts; IFD offsets are relative to this.
    pub base: usize,
    /// The magic number found.
    pub magic: Magic,
    /// Offset (relative to `base`) of IFD0.
    pub first_ifd: u32,
}

/// One IFD entry. `value_at` is an absolute index into [`Tiff::data`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Tag number.
    pub tag: u16,
    /// TIFF field type (1 = BYTE … 13 = IFD).
    pub typ: u16,
    /// Number of values.
    pub count: u32,
    /// Absolute position of the value bytes.
    pub value_at: usize,
    /// The raw 4-byte value/offset field (an offset when the value does not fit inline).
    pub raw: u32,
}

/// An image file directory.
#[derive(Debug, Clone, Default)]
pub struct Ifd {
    /// Its entries, in file order.
    pub entries: Vec<Entry>,
    /// Offset of the next IFD (relative to the TIFF base), if any.
    pub next: Option<u32>,
}

/// Size in bytes of one value of TIFF type `typ`, or `None` for unknown types.
pub fn type_size(typ: u16) -> Option<usize> {
    Some(match typ {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    })
}

impl<'a> Tiff<'a> {
    /// Parses a TIFF header at `base` inside `data`.
    pub fn parse(data: Bytes<'a>, base: usize) -> Option<Self> {
        let endian = match data.slice(base, 2)? {
            b"II" => Endian::Little,
            b"MM" => Endian::Big,
            _ => return None,
        };
        let data = data.with_endian(endian);
        let magic = match data.u16(base.checked_add(2)?)? {
            42 => Magic::Tiff,
            0x55 => Magic::Rw2,
            0x4F52 | 0x524F => Magic::Orf,
            0x5352 | 0x5253 => Magic::OrfS,
            _ => return None,
        };
        let first_ifd = data.u32(base.checked_add(4)?)?;
        Some(Self {
            data,
            base,
            magic,
            first_ifd,
        })
    }

    /// A TIFF view that shares this one's bytes and order but has its header at `base`
    /// (maker notes whose offsets are relative to somewhere else).
    #[must_use]
    pub fn rebased(&self, base: usize) -> Self {
        Self { base, ..*self }
    }

    /// The byte order.
    pub fn endian(&self) -> Endian {
        self.data.endian()
    }

    /// Absolute position of a TIFF-relative offset.
    pub fn abs(&self, offset: u32) -> Option<usize> {
        self.base.checked_add(usize::try_from(offset).ok()?)
    }

    /// Reads the IFD at TIFF-relative `offset`.
    pub fn ifd(&self, offset: u32) -> Option<Ifd> {
        self.ifd_at(self.abs(offset)?)
    }

    /// Reads an IFD at an absolute position in `data` (some maker notes store their IFD at a
    /// fixed place rather than through an offset).
    pub fn ifd_at(&self, at: usize) -> Option<Ifd> {
        let d = &self.data;
        let n = usize::from(d.u16(at)?);
        if n == 0 || n > MAX_ENTRIES {
            return None;
        }
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let e = at.checked_add(2)?.checked_add(i.checked_mul(12)?)?;
            let tag = d.u16(e)?;
            let typ = d.u16(e + 2)?;
            let count = d.u32(e + 4)?;
            let raw = d.u32(e + 8)?;
            let Some(size) = type_size(typ) else { continue };
            // A single entry whose size or offset does not fit (possible on 32-bit targets)
            // is skipped; it must not cost the rest of the IFD.
            let Some(total) = usize::try_from(count)
                .ok()
                .and_then(|c| size.checked_mul(c))
            else {
                continue;
            };
            let value_at = if total <= 4 {
                e + 8
            } else {
                let Some(at) = self.abs(raw) else { continue };
                at
            };
            entries.push(Entry {
                tag,
                typ,
                count,
                value_at,
                raw,
            });
        }
        let next_at = at.checked_add(2)?.checked_add(n.checked_mul(12)?)?;
        let next = d.u32(next_at).filter(|&o| o != 0);
        Some(Ifd { entries, next })
    }

    /// IFD0 and the IFDs chained after it, stopping at loops or after [`MAX_CHAIN`].
    pub fn chain(&self) -> Vec<Ifd> {
        self.chain_from(self.first_ifd)
    }

    /// The IFD chain starting at TIFF-relative `offset`.
    pub fn chain_from(&self, offset: u32) -> Vec<Ifd> {
        let mut out = Vec::new();
        let mut seen = Vec::new();
        let mut next = Some(offset);
        while let Some(off) = next {
            if out.len() >= MAX_CHAIN || seen.contains(&off) {
                break;
            }
            seen.push(off);
            let Some(ifd) = self.ifd(off) else { break };
            next = ifd.next;
            out.push(ifd);
        }
        out
    }

    /// The whole value of an entry as bytes.
    pub fn value_bytes(&self, e: &Entry) -> Option<&'a [u8]> {
        let size = type_size(e.typ)?;
        let len = size.checked_mul(usize::try_from(e.count).ok()?)?;
        self.data.slice(e.value_at, len)
    }

    /// Element `i` of an integer entry (BYTE, SHORT, LONG, signed variants, IFD) as `u32`.
    /// Signed values are returned bit-cast; use [`Tiff::int`] for signed reads.
    pub fn uint(&self, e: &Entry, i: u32) -> Option<u32> {
        if i >= e.count {
            return None;
        }
        let i = usize::try_from(i).ok()?;
        let d = &self.data;
        match e.typ {
            1 | 6 | 7 => d.u8(e.value_at.checked_add(i)?).map(u32::from),
            3 | 8 => d
                .u16(e.value_at.checked_add(i.checked_mul(2)?)?)
                .map(u32::from),
            4 | 9 | 13 => d.u32(e.value_at.checked_add(i.checked_mul(4)?)?),
            _ => None,
        }
    }

    /// Element `i` of an integer entry as a signed value.
    pub fn int(&self, e: &Entry, i: u32) -> Option<i64> {
        if i >= e.count {
            return None;
        }
        let i = usize::try_from(i).ok()?;
        let d = &self.data;
        match e.typ {
            1 | 7 => d.u8(e.value_at.checked_add(i)?).map(i64::from),
            6 => d
                .u8(e.value_at.checked_add(i)?)
                .map(|b| i64::from(b.cast_signed())),
            3 => d
                .u16(e.value_at.checked_add(i.checked_mul(2)?)?)
                .map(i64::from),
            8 => d
                .i16(e.value_at.checked_add(i.checked_mul(2)?)?)
                .map(i64::from),
            4 | 13 => d
                .u32(e.value_at.checked_add(i.checked_mul(4)?)?)
                .map(i64::from),
            9 => d
                .i32(e.value_at.checked_add(i.checked_mul(4)?)?)
                .map(i64::from),
            _ => None,
        }
    }

    /// Element `i` of a RATIONAL or SRATIONAL entry, or of an integer entry, as `f64`.
    /// A zero denominator gives `None`.
    pub fn real(&self, e: &Entry, i: u32) -> Option<f64> {
        match e.typ {
            5 | 10 => {
                if i >= e.count {
                    return None;
                }
                let at = e
                    .value_at
                    .checked_add(usize::try_from(i).ok()?.checked_mul(8)?)?;
                let (n, d) = if e.typ == 5 {
                    (
                        f64::from(self.data.u32(at)?),
                        f64::from(self.data.u32(at + 4)?),
                    )
                } else {
                    (
                        f64::from(self.data.i32(at)?),
                        f64::from(self.data.i32(at + 4)?),
                    )
                };
                if d == 0.0 { None } else { Some(n / d) }
            }
            11 => {
                let at = e
                    .value_at
                    .checked_add(usize::try_from(i).ok()?.checked_mul(4)?)?;
                (i < e.count).then_some(())?;
                Some(f64::from(f32::from_bits(self.data.u32(at)?)))
            }
            12 => {
                let at = e
                    .value_at
                    .checked_add(usize::try_from(i).ok()?.checked_mul(8)?)?;
                (i < e.count).then_some(())?;
                Some(f64::from_bits(self.data.u64(at)?))
            }
            #[allow(clippy::cast_precision_loss)] // TIFF integers fit f64 exactly up to 2^53
            _ => self.int(e, i).map(|v| v as f64),
        }
        .filter(|v| v.is_finite())
    }

    /// An ASCII (or UNDEFINED) entry as text: cut at the first NUL, trimmed, invalid UTF-8
    /// replaced. Empty text gives `None`.
    pub fn text(&self, e: &Entry) -> Option<String> {
        if !matches!(e.typ, 1 | 2 | 7) {
            return None;
        }
        let raw = self.value_bytes(e)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let s = String::from_utf8_lossy(&raw[..end]).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }
}

impl Ifd {
    /// The first entry with `tag`.
    pub fn get(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.tag == tag)
    }
}

/// Common tag numbers.
#[allow(missing_docs)]
pub mod tag {
    pub const NEW_SUBFILE_TYPE: u16 = 0x00FE;
    pub const IMAGE_WIDTH: u16 = 0x0100;
    pub const IMAGE_LENGTH: u16 = 0x0101;
    pub const COMPRESSION: u16 = 0x0103;
    pub const MAKE: u16 = 0x010F;
    pub const MODEL: u16 = 0x0110;
    pub const STRIP_OFFSETS: u16 = 0x0111;
    pub const ORIENTATION: u16 = 0x0112;
    pub const STRIP_BYTE_COUNTS: u16 = 0x0117;
    pub const DATE_TIME: u16 = 0x0132;
    pub const SUB_IFDS: u16 = 0x014A;
    pub const JPEG_OFFSET: u16 = 0x0201;
    pub const JPEG_LENGTH: u16 = 0x0202;
    pub const EXIF_IFD: u16 = 0x8769;
    pub const GPS_IFD: u16 = 0x8825;
    pub const EXPOSURE_TIME: u16 = 0x829A;
    pub const F_NUMBER: u16 = 0x829D;
    pub const ISO: u16 = 0x8827;
    pub const DATE_TIME_ORIGINAL: u16 = 0x9003;
    pub const OFFSET_TIME_ORIGINAL: u16 = 0x9011;
    pub const EXPOSURE_BIAS: u16 = 0x9204;
    pub const FOCAL_LENGTH: u16 = 0x920A;
    pub const MAKER_NOTE: u16 = 0x927C;
    pub const SUB_SEC_TIME_ORIGINAL: u16 = 0x9291;
    pub const FOCAL_LENGTH_35MM: u16 = 0xA405;
    pub const BODY_SERIAL: u16 = 0xA431;
    pub const LENS_MAKE: u16 = 0xA433;
    pub const LENS_MODEL: u16 = 0xA434;
    pub const DNG_VERSION: u16 = 0xC612;
    /// Panasonic RW2: embedded full JPEG (with its own EXIF).
    pub const RW2_JPG_FROM_RAW: u16 = 0x002E;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le_tiff(entries: &[(u16, u16, u32, u32)], next: u32) -> Vec<u8> {
        let mut v = b"II*\0".to_vec();
        v.extend_from_slice(&8u32.to_le_bytes());
        v.extend_from_slice(&u16::try_from(entries.len()).unwrap().to_le_bytes());
        for &(t, ty, c, val) in entries {
            v.extend_from_slice(&t.to_le_bytes());
            v.extend_from_slice(&ty.to_le_bytes());
            v.extend_from_slice(&c.to_le_bytes());
            v.extend_from_slice(&val.to_le_bytes());
        }
        v.extend_from_slice(&next.to_le_bytes());
        v
    }

    #[test]
    fn reads_inline_and_offset_values() {
        // Two entries: values start after 8 + 2 + 2 × 12 + 4 = 38 bytes.
        let mut f = le_tiff(&[(0x0112, 3, 1, 6), (0x010F, 2, 6, 38)], 0);
        f.extend_from_slice(b"NIKON\0");
        let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
        let ifd = t.ifd(t.first_ifd).unwrap();
        assert_eq!(t.uint(ifd.get(0x0112).unwrap(), 0), Some(6));
        assert_eq!(t.text(ifd.get(0x010F).unwrap()).as_deref(), Some("NIKON"));
    }

    #[test]
    fn loops_and_garbage_are_safe() {
        // IFD0's next pointer points back at itself.
        let f = le_tiff(&[(0x0112, 3, 1, 1)], 8);
        let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
        assert_eq!(t.chain().len(), 1);
        // A value offset far outside the file is dropped, not followed.
        let f = le_tiff(&[(0x010F, 2, 100, 0xFFFF_FFF0)], 0);
        let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
        let ifd = t.ifd(t.first_ifd).unwrap();
        assert!(ifd.get(0x010F).is_none_or(|e| t.text(e).is_none()));
        assert!(Tiff::parse(Bytes::new(b"II*", Endian::Little), 0).is_none());
    }

    #[test]
    fn rationals_and_zero_denominator() {
        let mut f = le_tiff(&[(0x829A, 5, 1, 38), (0x829D, 5, 1, 46)], 0);
        f.extend_from_slice(&1u32.to_le_bytes());
        f.extend_from_slice(&2000u32.to_le_bytes());
        f.extend_from_slice(&56u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
        let ifd = t.ifd(t.first_ifd).unwrap();
        assert_eq!(t.real(ifd.get(0x829A).unwrap(), 0), Some(0.0005));
        assert_eq!(t.real(ifd.get(0x829D).unwrap(), 0), None);
    }
}
