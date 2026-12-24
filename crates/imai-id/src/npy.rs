// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `.npy` arrays in a pack: 2-D, little-endian float16 or float32, C order.

use crate::IdError;

/// A row-major matrix of `rows` × `cols` floats.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    /// Rows.
    pub rows: usize,
    /// Columns.
    pub cols: usize,
    /// `rows * cols` values.
    pub data: Vec<f32>,
}

impl Matrix {
    /// Row `i`.
    pub fn row(&self, i: usize) -> &[f32] {
        &self.data[i * self.cols..(i + 1) * self.cols]
    }

    /// Every row scaled to length 1 (rows of zeros stay zero).
    #[must_use]
    pub fn normalised(mut self) -> Self {
        for r in self.data.chunks_mut(self.cols.max(1)) {
            normalise(r);
        }
        self
    }
}

/// Scales `v` to length 1 in place (as numpy: divided by max(norm, 1e-12)).
pub fn normalise(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    for x in v {
        *x /= n;
    }
}

/// IEEE half to single precision.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1f);
    let frac = u32::from(h & 0x3ff);
    let bits = match (exp, frac) {
        (0, 0) => sign,
        (0, f) => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut f = f;
            while f & 0x400 == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((f & 0x3ff) << 13)
        }
        (0x1f, f) => sign | 0x7f80_0000 | (f << 13),
        (e, f) => sign | ((e + 127 - 15) << 23) | (f << 13),
    };
    f32::from_bits(bits)
}

/// Reads a 2-D float16 or float32 `.npy`.
///
/// # Errors
/// [`IdError::Pack`] if the header or data is not one this reads.
pub fn read(bytes: &[u8], name: &str) -> Result<Matrix, IdError> {
    let bad = |why: &str| IdError::Pack(format!("{name}: {why}"));
    if bytes.len() < 10 || &bytes[..6] != b"\x93NUMPY" {
        return Err(bad("not a .npy file"));
    }
    let (hlen, start) = match bytes[6] {
        1 => (usize::from(u16::from_le_bytes([bytes[8], bytes[9]])), 10),
        2 | 3 if bytes.len() >= 12 => (
            usize::try_from(u32::from_le_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11],
            ]))
            .map_err(|_| bad("header too large"))?,
            12,
        ),
        _ => return Err(bad("unknown .npy version")),
    };
    let header = bytes
        .get(start..start + hlen)
        .and_then(|h| std::str::from_utf8(h).ok())
        .ok_or_else(|| bad("bad header"))?;
    let descr = if header.contains("'<f2'") {
        2
    } else if header.contains("'<f4'") {
        4
    } else {
        return Err(bad("not little-endian float16 or float32"));
    };
    if header.contains("'fortran_order': True") {
        return Err(bad("Fortran order"));
    }
    let shape = header
        .split("'shape':")
        .nth(1)
        .and_then(|s| s.split(')').next())
        .ok_or_else(|| bad("no shape"))?;
    let dims: Vec<usize> = shape
        .trim()
        .trim_start_matches('(')
        .split(',')
        .filter_map(|d| d.trim().parse().ok())
        .collect();
    let [rows, cols] = dims[..] else {
        return Err(bad("not a 2-D array"));
    };
    let body = &bytes[start + hlen..];
    let n = rows.checked_mul(cols).ok_or_else(|| bad("too large"))?;
    if body.len() != n * descr {
        return Err(bad("data length does not match the shape"));
    }
    let data = if descr == 2 {
        body.as_chunks::<2>()
            .0
            .iter()
            .map(|b| f16_to_f32(u16::from_le_bytes(*b)))
            .collect()
    } else {
        body.as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    };
    Ok(Matrix { rows, cols, data })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)] // tests; exact values
mod tests {
    use super::*;

    fn npy(descr: &str, rows: usize, cols: usize, body: &[u8]) -> Vec<u8> {
        let mut h =
            format!("{{'descr': '{descr}', 'fortran_order': False, 'shape': ({rows}, {cols}), }}");
        while (10 + h.len() + 1) % 64 != 0 {
            h.push(' ');
        }
        h.push('\n');
        let mut out = b"\x93NUMPY\x01\x00".to_vec();
        out.extend_from_slice(&u16::try_from(h.len()).unwrap().to_le_bytes());
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn halves_convert_exactly() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert_eq!(f16_to_f32(0x0001), 5.960_464_5e-8);
        assert!(f16_to_f32(0x7c00).is_infinite());
    }

    #[test]
    fn reads_float16_and_float32() {
        let m = read(&npy("<f2", 2, 2, &[0, 0x3c, 0, 0xc0, 0, 0, 0, 0x3c]), "t").unwrap();
        assert_eq!(
            (m.rows, m.cols, m.data.clone()),
            (2, 2, vec![1.0, -2.0, 0.0, 1.0])
        );
        let body: Vec<u8> = [0.5f32, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let m = read(&npy("<f4", 1, 2, &body), "t").unwrap();
        assert_eq!(m.data, vec![0.5, 2.0]);
        assert!(read(&npy("<f8", 1, 1, &[0; 8]), "t").is_err());
        assert!(read(&npy("<f2", 2, 2, &[0; 6]), "t").is_err());
    }
}
