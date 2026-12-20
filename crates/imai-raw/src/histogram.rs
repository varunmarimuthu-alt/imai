// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! One histogram call for every file: from the raw data where it can be decoded, otherwise from
//! the embedded JPEG, saying so.
//!
//! The RAW histogram shows what the sensor recorded, before any picture settings; it is the
//! honest test for blown highlights. Where the raw data cannot be decoded (Nikon HE and HE*,
//! whose codec is licensed and has no open decoder; a damaged file; a camera rawler does not
//! know yet; or a build without the `full-decode` feature), the histogram is taken from the
//! camera's embedded JPEG instead, and [`Histogram::source`] says so, with the reason.

use serde::Serialize;

use crate::decode::RgbImage;
use crate::{RawError, RawFile};

/// Bins per channel.
pub const BINS: usize = 256;

/// The longest side of the preview a JPEG histogram is taken from: plenty for 256 bins, and
/// quick to decode.
pub const JPEG_HISTOGRAM_SIZE: u32 = 1024;

/// Where a [`Histogram`] came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistogramSource {
    /// The raw sensor data.
    Raw,
    /// The embedded JPEG, because the raw data could not be decoded.
    EmbeddedJpeg {
        /// Why the raw data was not used, for the user.
        reason: String,
    },
}

/// Red, green and blue counts in [`BINS`] bins each.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Histogram {
    /// Raw data or embedded JPEG.
    pub source: HistogramSource,
    /// Red counts.
    pub red: Vec<u64>,
    /// Green counts.
    pub green: Vec<u64>,
    /// Blue counts.
    pub blue: Vec<u64>,
    /// Fraction of values clipped (at the white level for raw, 255 for a JPEG), per channel.
    pub clipped: [f64; 3],
}

impl Histogram {
    /// True when it came from the raw data.
    pub fn is_raw(&self) -> bool {
        self.source == HistogramSource::Raw
    }
}

/// The histogram of an 8-bit RGB image.
#[must_use]
pub fn of_rgb(img: &RgbImage, source: HistogramSource) -> Histogram {
    let mut h = [vec![0u64; BINS], vec![0u64; BINS], vec![0u64; BINS]];
    for px in img.pixels.as_chunks::<3>().0 {
        for (c, &v) in px.iter().enumerate() {
            h[c][usize::from(v)] += 1;
        }
    }
    #[allow(clippy::cast_precision_loss)] // pixel counts far below 2^53
    let frac = |c: &Vec<u64>| {
        let total: u64 = c.iter().sum();
        if total == 0 {
            0.0
        } else {
            c[BINS - 1] as f64 / total as f64
        }
    };
    let clipped = [frac(&h[0]), frac(&h[1]), frac(&h[2])];
    let [red, green, blue] = h;
    Histogram {
        source,
        red,
        green,
        blue,
        clipped,
    }
}

impl RawFile {
    /// The file's histogram: from the raw data when it decodes, otherwise from the embedded
    /// JPEG ([`HistogramSource::EmbeddedJpeg`] carries the reason). Slow for raw data (a full
    /// decode): call it on a worker thread.
    ///
    /// # Errors
    /// Only if neither the raw data nor any embedded image can be decoded.
    pub fn histogram(&self) -> Result<Histogram, RawError> {
        #[cfg(feature = "full-decode")]
        let reason =
            match crate::full::raw_histogram(self.path(), self.held_bytes(), self.inspection()) {
                Ok(r) => {
                    return Ok(Histogram {
                        source: HistogramSource::Raw,
                        red: r.red,
                        green: r.green,
                        blue: r.blue,
                        clipped: r.clipped,
                    });
                }
                Err(RawError::Unsupported(why)) => why,
                Err(e) => format!("the raw data could not be decoded ({e})"),
            };
        #[cfg(not(feature = "full-decode"))]
        let reason = "this build reads embedded previews only".to_owned();
        let fit = (JPEG_HISTOGRAM_SIZE, JPEG_HISTOGRAM_SIZE);
        let img = self.decode_preview(Some(fit))?;
        Ok(of_rgb(&img, HistogramSource::EmbeddedJpeg { reason }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_histogram_counts_and_clipping() {
        let img = RgbImage {
            width: 2,
            height: 1,
            pixels: vec![255, 0, 10, 255, 128, 10],
        };
        let h = of_rgb(&img, HistogramSource::Raw);
        assert_eq!(
            (h.red[255], h.green[0], h.green[128], h.blue[10]),
            (2, 1, 1, 2)
        );
        assert!((h.clipped[0] - 1.0).abs() < 1e-9);
        assert!(h.clipped[1].abs() < 1e-9);
    }
}
