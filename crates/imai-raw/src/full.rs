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

/// rawler's view of a file: its bytes if Imai already holds them (a card file read once), so
/// rawler does not read the card again; otherwise the path.
fn source(path: &Path, bytes: Option<&[u8]>) -> Result<rawler::rawsource::RawSource, RawError> {
    match bytes {
        Some(b) => Ok(rawler::rawsource::RawSource::new_from_slice(b).with_path(path)),
        None => rawler::rawsource::RawSource::new(path).map_err(|source| RawError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Decodes the raw data of `path` (from `bytes` if given) and measures its histogram.
///
/// # Errors
/// [`RawError::Unsupported`] if rawler does not support the file, [`RawError::Decode`] if it
/// fails.
pub fn raw_histogram(
    path: &Path,
    bytes: Option<&[u8]>,
    inspection: &Inspection,
) -> Result<RawHistogram, RawError> {
    check_supported(inspection)?;
    let src = source(path, bytes)?;
    let params = rawler::decoders::RawDecodeParams::default();
    let img = match std::panic::catch_unwind(|| rawler::decode(&src, &params)) {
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
    // One lookup per photosite instead of a division: bin and clipped flag for every value.
    let range = white - black;
    let lut: Vec<(u8, bool)> = (0..=u16::MAX)
        .map(|v| {
            let v = f64::from(v);
            // Clamped to 0..=BINS-1 before the cast.
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let bin = (((v - black) / range) * BINS as f64).clamp(0.0, (BINS - 1) as f64) as u8;
            (bin, v >= white)
        })
        .collect();
    let mut add = |ch: usize, v: u16| {
        let (bin, clip) = lut[usize::from(v)];
        hist[ch][usize::from(bin)] += 1;
        totals[ch] += 1;
        clipped[ch] += u64::from(clip);
    };
    match &img.photometric {
        rawler::rawimage::RawPhotometricInterpretation::Cfa(cfg) if img.cpp == 1 => {
            let width = img.width.max(1);
            // rawler's CFA pattern repeats every 48 photosites at most.
            let ch_of = |c: usize| match c {
                0 => 0,
                2 => 2,
                _ => 1,
            };
            for (row, line) in data.chunks(width).enumerate() {
                let colours: [usize; 48] =
                    std::array::from_fn(|col| ch_of(cfg.cfa.color_at(row, col)));
                for (col, &v) in line.iter().enumerate() {
                    add(colours[col % 48], v);
                }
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

// ---------------------------------------------------------------------------------------
// Fallback for formats or files the fast parsers cannot serve
// ---------------------------------------------------------------------------------------

use crate::decode::RgbImage;
use crate::model::{Metadata, Orientation};

fn rat(r: rawler::formats::tiff::Rational) -> Option<f64> {
    (r.d != 0)
        .then(|| f64::from(r.n) / f64::from(r.d))
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn srat(r: rawler::formats::tiff::SRational) -> Option<f64> {
    (r.d != 0)
        .then(|| f64::from(r.n) / f64::from(r.d))
        .filter(|v| v.is_finite())
}

fn guarded<T>(f: impl FnOnce() -> Result<T, RawError>) -> Result<T, RawError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(RawError::Decode("raw decoder panicked".into())))
}

/// Identifies a file the fast parsers do not recognise with rawler, and reads its metadata.
/// The result has no embedded preview; [`developed_preview`] makes one.
///
/// # Errors
/// [`RawError::NotRecognised`] if rawler does not know it either.
pub fn probe(path: &Path, bytes: Option<&[u8]>) -> Result<Inspection, RawError> {
    guarded(|| {
        let src = source(path, bytes)?;
        let dec = rawler::get_decoder(&src).map_err(|_| RawError::NotRecognised)?;
        let md = dec
            .raw_metadata(&src, &rawler::decoders::RawDecodeParams::default())
            .map_err(|e| RawError::Decode(e.to_string()))?;
        let e = &md.exif;
        let captured = e.date_time_original.as_deref().and_then(|dt| {
            crate::exif::parse_time(
                dt,
                e.sub_sec_time_original.as_deref(),
                e.offset_time_original.as_deref(),
            )
        });
        let metadata = Metadata {
            make: Some(md.make.clone()).filter(|s| !s.is_empty()),
            model: Some(md.model.clone()).filter(|s| !s.is_empty()),
            lens: md
                .lens
                .as_ref()
                .map(|l| l.lens_model.clone())
                .filter(|s| !s.is_empty()),
            focal_length_mm: e.focal_length.and_then(rat),
            aperture: e.fnumber.and_then(rat),
            shutter_s: e.exposure_time.and_then(rat),
            iso: e
                .iso_speed_ratings
                .map(u32::from)
                .or(e.iso_speed)
                .filter(|&v| v > 0),
            exposure_compensation_ev: e.exposure_bias.and_then(srat),
            captured,
            orientation: e.orientation.map_or(Orientation::NORMAL, |o| {
                Orientation::from_exif(u32::from(o))
            }),
            notes: vec!["identified by rawler; the preview is developed from the raw data".into()],
            ..Metadata::default()
        };
        Ok(Inspection {
            format: Format::OtherRaw,
            metadata,
            preview: None,
            thumbnail: None,
            images: Vec::new(),
            focus_in_preview_px: None,
            nef_compression: None,
        })
    })
}

/// A preview for a file with no usable embedded image: rawler's own preview or full image if
/// it has one, otherwise the raw data developed (demosaiced, colour-converted). Slow: run on a
/// worker thread.
///
/// # Errors
/// [`RawError::Unsupported`] or [`RawError::Decode`].
pub fn developed_preview(
    path: &Path,
    bytes: Option<&[u8]>,
    inspection: &Inspection,
    fit: Option<(u32, u32)>,
) -> Result<RgbImage, RawError> {
    check_supported(inspection)?;
    let dynamic = guarded(|| {
        let src = source(path, bytes)?;
        let dec = rawler::get_decoder(&src).map_err(|e| RawError::Unsupported(e.to_string()))?;
        let params = rawler::decoders::RawDecodeParams::default();
        if let Ok(Some(img)) = dec
            .preview_image(&src, &params)
            .or_else(|_| dec.full_image(&src, &params))
        {
            return Ok(img);
        }
        let raw = dec.raw_image(&src, &params, false).map_err(|e| match e {
            rawler::RawlerError::Unsupported { what, model, .. } => {
                RawError::Unsupported(format!("{model}: {what}"))
            }
            rawler::RawlerError::DecoderFailed(m) => RawError::Decode(m),
        })?;
        rawler::imgop::develop::RawDevelop::default()
            .develop_intermediate(&raw)
            .map_err(|e| RawError::Decode(e.to_string()))?
            .to_dynamic_image()
            .ok_or_else(|| RawError::Decode("developed image could not be converted".into()))
    })?;
    let rgb = dynamic.to_rgb8();
    let img = RgbImage {
        width: rgb.width(),
        height: rgb.height(),
        pixels: rgb.into_raw(),
    };
    crate::decode::fit_and_orient(img, inspection.metadata.orientation, fit)
}

/// The frame rendered from the raw data alone (demosaiced, colour-converted, default tone),
/// never from an embedded image: what the sensor recorded, to check what the camera's JPEG
/// shows. Upright and fitted inside `fit`. Slow: run on a worker thread.
///
/// # Errors
/// [`RawError::Unsupported`] (e.g. Nikon High Efficiency NEFs) or [`RawError::Decode`].
pub fn developed_raw(
    path: &Path,
    bytes: Option<&[u8]>,
    inspection: &Inspection,
    fit: Option<(u32, u32)>,
) -> Result<RgbImage, RawError> {
    check_supported(inspection)?;
    let dynamic = guarded(|| {
        let src = source(path, bytes)?;
        let dec = rawler::get_decoder(&src).map_err(|e| RawError::Unsupported(e.to_string()))?;
        let params = rawler::decoders::RawDecodeParams::default();
        let raw = dec.raw_image(&src, &params, false).map_err(|e| match e {
            rawler::RawlerError::Unsupported { what, model, .. } => {
                RawError::Unsupported(format!("{model}: {what}"))
            }
            rawler::RawlerError::DecoderFailed(m) => RawError::Decode(m),
        })?;
        rawler::imgop::develop::RawDevelop::default()
            .develop_intermediate(&raw)
            .map_err(|e| RawError::Decode(e.to_string()))?
            .to_dynamic_image()
            .ok_or_else(|| RawError::Decode("developed image could not be converted".into()))
    })?;
    let rgb = dynamic.to_rgb8();
    let img = RgbImage {
        width: rgb.width(),
        height: rgb.height(),
        pixels: rgb.into_raw(),
    };
    crate::decode::fit_and_orient(img, inspection.metadata.orientation, fit)
}
