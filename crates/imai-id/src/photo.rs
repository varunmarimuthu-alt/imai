// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A photo for identification: its largest embedded JPEG (or, for a standalone JPEG such as a
//! pre-capture frame, the file itself), upright and at most 3000 pixels on its long side, with
//! the camera's focus point and GPS. Read-only: the file is opened by `imai-raw`, which never
//! writes.
//!
//! The pixels are made exactly as Imai 1.x and the pack build made them (Pillow's `draft`, a
//! bilinear thumbnail, then the orientation), so suggestions match what was checked.

use std::path::Path;

use imai_raw::RawFile;
use imai_raw::model::ImageKind;

use crate::IdError;
use crate::image::{Filter, Rgb, resize};

/// The long-side limit.
pub const MAX_EDGE: usize = 3000;

/// What identification reads from a photo.
#[derive(Debug, Clone)]
pub struct Photo {
    /// Upright pixels.
    pub pixels: Rgb,
    /// Focus point as fractions of the upright width and height.
    pub focus: Option<(f64, f64)>,
    /// Latitude, longitude.
    pub gps: Option<(f64, f64)>,
    /// Month it was taken, 1 to 12.
    pub month: Option<u32>,
}

fn raw_err(e: impl std::fmt::Display) -> IdError {
    IdError::Pack(format!("photo: {e}"))
}

/// An imai-raw error without the file's full path (logs never hold paths; see docs/LOGGING.md).
fn open_err(e: &imai_raw::RawError) -> IdError {
    match e {
        imai_raw::RawError::Io { source, .. } => raw_err(format!("cannot read the file: {source}")),
        other => raw_err(other),
    }
}

/// Pillow's `thumbnail` size: fits (`max`, `max`), keeping the aspect ratio, rounded the way
/// Pillow rounds. `None` if it already fits.
pub fn thumbnail_size(width: usize, height: usize, max: usize) -> Option<(usize, usize)> {
    if width <= max && height <= max {
        return None;
    }
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (aspect, bound) = (width as f64 / height as f64, max as f64);
    let round_aspect = |value: f64, key: &dyn Fn(f64) -> f64| -> f64 {
        let (down, up) = (value.floor(), value.ceil());
        // Python's min(…, key=…) keeps the first on ties.
        let pick = if key(up) < key(down) { up } else { down };
        pick.max(1.0)
    };
    // Pillow's thumbnail into a square box: the long side takes the bound.
    let (new_w, new_h) = if aspect >= 1.0 {
        let k = |v: f64| {
            if v == 0.0 {
                0.0
            } else {
                (aspect - bound / v).abs()
            }
        };
        (bound, round_aspect(bound / aspect, &k))
    } else {
        (
            round_aspect(bound * aspect, &|v| (aspect - v / bound).abs()),
            bound,
        )
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // positive pixel counts
    Some((new_w as usize, new_h as usize))
}

/// Loads a RAW's preview or a JPEG for identification.
///
/// # Errors
/// If the file cannot be read or has no displayable preview.
pub fn load(path: &Path) -> Result<Photo, IdError> {
    // Only what is needed is read, into memory: a card may be pulled out at any time, also out of
    // a reader that calls it a fixed drive, and a mapped file would end the program then.
    let raw = RawFile::open_with(path, imai_raw::ReadMode::Copied).map_err(|e| open_err(&e))?;
    let meta = raw.metadata().clone();
    let preview = raw.inspection().preview.clone();
    let bytes = raw.preview_bytes();
    #[allow(clippy::cast_possible_truncation)] // 3000
    let fit = (MAX_EDGE as u32, MAX_EDGE as u32);
    let img = match (preview, bytes) {
        (Some(p), Some(b)) if matches!(p.kind, ImageKind::Jpeg | ImageKind::JpegBadSoi) => {
            let mut fixed;
            let b = if p.kind == ImageKind::JpegBadSoi {
                fixed = b.to_vec();
                if let Some(f) = fixed.first_mut() {
                    *f = 0xFF;
                }
                &fixed[..]
            } else {
                b
            };
            let big = usize::try_from(p.width.max(p.height)).unwrap_or(usize::MAX) > MAX_EDGE;
            #[allow(clippy::cast_possible_truncation)] // 3000
            let draft = big.then_some((MAX_EDGE as u32, MAX_EDGE as u32));
            match imai_raw::decode::decode_jpeg_draft(b, draft) {
                Ok(stored) => fit_like_pillow(stored, meta.orientation)?,
                // A damaged preview: imai-raw tries the next largest embedded image.
                Err(_) => raw.decode_preview(Some(fit)).map_err(|e| open_err(&e))?,
            }
        }
        _ => raw.decode_preview(Some(fit)).map_err(|e| open_err(&e))?,
    };
    let pixels = Rgb::new(img.width as usize, img.height as usize, img.pixels)
        .ok_or_else(|| raw_err("bad decode"))?;
    Ok(Photo {
        pixels,
        focus: meta.focus.as_ref().map(|f| (f.x, f.y)),
        gps: meta.gps.map(|g| (g.latitude, g.longitude)),
        month: meta.captured.as_ref().map(|c| u32::from(c.month)),
    })
}

/// Pillow's bilinear thumbnail to [`MAX_EDGE`], then the orientation (Imai 1.x's order).
fn fit_like_pillow(
    stored: imai_raw::RgbImage,
    orientation: imai_raw::model::Orientation,
) -> Result<imai_raw::RgbImage, IdError> {
    let (w, h) = (stored.width as usize, stored.height as usize);
    let rgb = Rgb::new(w, h, stored.pixels).ok_or_else(|| raw_err("bad decode"))?;
    let rgb = match thumbnail_size(w, h, MAX_EDGE) {
        Some((tw, th)) => resize(&rgb, tw, th, Filter::Bilinear),
        None => rgb,
    };
    let as_raw = imai_raw::RgbImage {
        width: u32::try_from(rgb.width).map_err(raw_err)?,
        height: u32::try_from(rgb.height).map_err(raw_err)?,
        pixels: rgb.pixels,
    };
    Ok(imai_raw::decode::orient(as_raw, orientation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_round_like_pillow() {
        assert_eq!(thumbnail_size(8256, 5504, 3000), Some((3000, 2000)));
        assert_eq!(thumbnail_size(4500, 3050, 3000), Some((3000, 2033)));
        assert_eq!(thumbnail_size(3050, 4500, 3000), Some((2033, 3000)));
        assert_eq!(thumbnail_size(2000, 1000, 3000), None);
    }
}
