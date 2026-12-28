// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounds-checked reads from a byte slice.
//!
//! Every parser in this crate reads through these helpers. Each returns `None` when the read
//! would leave the slice (including on integer overflow of `offset + len`), so malformed files
//! become errors, never panics.

use crate::parts::touched;

/// Byte order of a TIFF-like structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    /// Intel, "II".
    Little,
    /// Motorola, "MM".
    Big,
}

/// A slice with bounds-checked, endian-aware reads.
#[derive(Debug, Clone, Copy)]
pub struct Bytes<'a> {
    data: &'a [u8],
    endian: Endian,
}

impl<'a> Bytes<'a> {
    /// Wraps `data`, reading multi-byte values in `endian` order.
    pub fn new(data: &'a [u8], endian: Endian) -> Self {
        Self { data, endian }
    }

    /// The whole slice.
    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// The byte order.
    pub fn endian(&self) -> Endian {
        self.endian
    }

    /// The same bytes read in another order.
    #[must_use]
    pub fn with_endian(&self, endian: Endian) -> Self {
        Self {
            data: self.data,
            endian,
        }
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// True if empty.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// `len` bytes at `offset`, or `None` if they do not fit.
    pub fn slice(&self, offset: usize, len: usize) -> Option<&'a [u8]> {
        let end = offset.checked_add(len)?;
        let s = self.data.get(offset..end)?;
        touched(s);
        Some(s)
    }

    /// A sub-view from `offset` to the end.
    pub fn from(&self, offset: usize) -> Option<Bytes<'a>> {
        self.data.get(offset..).map(|d| Bytes {
            data: d,
            endian: self.endian,
        })
    }

    /// A sub-view of `len` bytes at `offset`.
    pub fn sub(&self, offset: usize, len: usize) -> Option<Bytes<'a>> {
        // Not looked at yet: what is read through the view is.
        let end = offset.checked_add(len)?;
        self.data.get(offset..end).map(|d| Bytes {
            data: d,
            endian: self.endian,
        })
    }

    /// One byte.
    pub fn u8(&self, offset: usize) -> Option<u8> {
        self.slice(offset, 1).map(|s| s[0])
    }

    /// A 16-bit unsigned value.
    pub fn u16(&self, offset: usize) -> Option<u16> {
        let b: [u8; 2] = self.slice(offset, 2)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => u16::from_le_bytes(b),
            Endian::Big => u16::from_be_bytes(b),
        })
    }

    /// A 16-bit signed value.
    pub fn i16(&self, offset: usize) -> Option<i16> {
        let b: [u8; 2] = self.slice(offset, 2)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => i16::from_le_bytes(b),
            Endian::Big => i16::from_be_bytes(b),
        })
    }

    /// A 32-bit unsigned value.
    pub fn u32(&self, offset: usize) -> Option<u32> {
        let b: [u8; 4] = self.slice(offset, 4)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => u32::from_le_bytes(b),
            Endian::Big => u32::from_be_bytes(b),
        })
    }

    /// A 32-bit signed value.
    pub fn i32(&self, offset: usize) -> Option<i32> {
        let b: [u8; 4] = self.slice(offset, 4)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => i32::from_le_bytes(b),
            Endian::Big => i32::from_be_bytes(b),
        })
    }

    /// A 64-bit unsigned value.
    pub fn u64(&self, offset: usize) -> Option<u64> {
        let b: [u8; 8] = self.slice(offset, 8)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => u64::from_le_bytes(b),
            Endian::Big => u64::from_be_bytes(b),
        })
    }

    /// True if the bytes at `offset` equal `pattern`.
    pub fn starts_with_at(&self, offset: usize, pattern: &[u8]) -> bool {
        self.slice(offset, pattern.len()) == Some(pattern)
    }
}

/// Converts a file offset or length read from the file into `usize`.
pub fn to_usize(v: u64) -> Option<usize> {
    usize::try_from(v).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_orders() {
        let d = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0];
        let le = Bytes::new(&d, Endian::Little);
        let be = Bytes::new(&d, Endian::Big);
        assert_eq!(le.u16(0), Some(0x3412));
        assert_eq!(be.u16(0), Some(0x1234));
        assert_eq!(be.u32(4), Some(0x9abc_def0));
        assert_eq!(be.u64(0), Some(0x1234_5678_9abc_def0));
        assert_eq!(be.i16(4), Some(i16::from_be_bytes([0x9a, 0xbc])));
    }

    #[test]
    fn out_of_bounds_is_none() {
        let d = [1u8, 2, 3];
        let b = Bytes::new(&d, Endian::Big);
        assert_eq!(b.u32(0), None);
        assert_eq!(b.u16(2), None);
        assert_eq!(b.slice(usize::MAX, 2), None);
        assert_eq!(b.slice(1, usize::MAX), None);
        assert!(b.from(4).is_none());
        assert!(b.from(3).is_some_and(|x| x.is_empty()));
    }
}
