// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Optional full RAW decode (feature `full-decode`, using rawler, LGPL-2.1), used only for a
//! true RAW histogram measured on the sensor data rather than on the camera's JPEG.
//!
//! This is slow (hundreds of milliseconds for a 45 MP file) and must run on a worker thread.
//! Formats rawler cannot decode, such as Nikon HE/HE* (ticoRAW), return
//! [`RawError::Unsupported`] with the reason.

use std::path::Path;

use serde::Serialize;

use crate::RawError;
use crate::inspect::Inspection;
use crate::model::Format;

/// Histogram bins per channel.
pub const BINS: usize = 256;

/// A histogram of the sensor data, black level subtracted, scaled to [`BINS`] bins between
/// black and white level.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RawHistogram {
    /// Red photosite counts.
    pub red: Vec<u64>,
    /// Green photosite counts (both greens of a Bayer pattern).
    pub green: Vec<u64>,
    /// Blue photosite counts.
    pub blue: Vec<u64>,
    /// Black level used.
    pub black_level: f64,
    /// White (saturation) level used.
    pub white_level: f64,
    /// Fraction of photosites at or above the white level, per channel (R, G, B).
    pub clipped: [f64; 3],
}

/// Whether a full decode can be attempted, from what [`crate::inspect`] found. `Err` says why
/// not.
///
/// # Errors
/// [`RawError::Unsupported`] for formats rawler cannot decode.
pub fn check_supported(i: &Inspection) -> Result<(), RawError> {
    if i.format == Format::Jpeg {
        return Err(RawError::Unsupported("a JPEG has no raw data".into()));
    }
    if let Some(c @ (13 | 14)) = i.nef_compression {
        let name = crate::makernote::nef_compression_name(c).unwrap_or("High Efficiency");
        return Err(RawError::Unsupported(format!(
            "Nikon {name} (ticoRAW) NEFs cannot be decoded; the embedded JPEG is used instead"
        )));
    }
    Ok(())
}

/// Decodes the raw data of `path` and measures its histogram.
///
/// # Errors
/// [`RawError::Unsupported`] if rawler does not support the file, [`RawError::Decode`] if it
/// fails.
pub fn raw_histogram(path: &Path, inspection: &Inspection) -> Result<RawHistogram, RawError> {
    check_supported(inspection)?;
    let img = match std::panic::catch_unwind(|| rawler::decode_file(path)) {
        Ok(Ok(img)) => img,
        Ok(Err(rawler::RawlerError::Unsupported { what, model, .. })) => {
            return Err(RawError::Unsupported(format!("{model}: {what}")));
        }
        Ok(Err(e)) => return Err(RawError::Decode(e.to_string())),
        Err(_) => return Err(RawError::Decode("raw decoder panicked".into())),
    };
    let rawler::RawImageData::Integer(data) = &img.data else {
        return Err(RawError::Unsupported("floating-point raw data".into()));
    };
    let white = f64::from(
        img.whitelevel
            .0
            .first()
            .copied()
            .unwrap_or(u32::from(u16::MAX)),
    );
    let black = img
        .blacklevel
        .levels
        .first()
        .map_or(0.0, |r| f64::from(r.as_f32()));
    if white <= black {
        return Err(RawError::Decode("white level not above black level".into()));
    }
    let mut hist = [vec![0u64; BINS], vec![0u64; BINS], vec![0u64; BINS]];
    let mut clipped = [0u64; 3];
    let mut totals = [0u64; 3];
    let range = white - black;
    let mut add = |ch: usize, v: u16| {
        let v = f64::from(v);
        // Clamped to 0..=BINS-1 before the cast.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let bin = (((v - black) / range) * BINS as f64).clamp(0.0, (BINS - 1) as f64) as usize;
        hist[ch][bin] += 1;
        totals[ch] += 1;
        if v >= white {
            clipped[ch] += 1;
        }
    };
    match &img.photometric {
        rawler::rawimage::RawPhotometricInterpretation::Cfa(cfg) if img.cpp == 1 => {
            for (i, &v) in data.iter().enumerate() {
                let (row, col) = (i / img.width.max(1), i % img.width.max(1));
                let ch = match cfg.cfa.color_at(row, col) {
                    0 => 0,
                    2 => 2,
                    _ => 1,
                };
                add(ch, v);
            }
        }
        _ if img.cpp >= 3 => {
            for px in data.chunks_exact(img.cpp) {
                add(0, px[0]);
                add(1, px[1]);
                add(2, px[2]);
            }
        }
        _ => {
            return Err(RawError::Unsupported(
                "monochrome or unusual sensor layout".into(),
            ));
        }
    }
    #[allow(clippy::cast_precision_loss)] // counts far below 2^53
    let frac = |i: usize| {
        if totals[i] == 0 {
            0.0
        } else {
            clipped[i] as f64 / totals[i] as f64
        }
    };
    let [red, green, blue] = hist;
    Ok(RawHistogram {
        red,
        green,
        blue,
        black_level: black,
        white_level: white,
        clipped: [frac(0), frac(1), frac(2)],
    })
}
