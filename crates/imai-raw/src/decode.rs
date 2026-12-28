// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Decoding an embedded JPEG to upright RGB at a requested size.
//!
//! zune-jpeg decodes; when the target is much smaller than the JPEG it decodes at 1/2, 1/4
//! or 1/8 scale in the DCT domain (far faster than decoding full size and shrinking).
//! `fast_image_resize` then fits the result into the box, and the EXIF orientation is applied
//! last. Images are never enlarged.

use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images::Image};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::{DecoderOptions, JpegScale};

use crate::RawError;
use crate::model::{EmbeddedImage, ImageKind, Orientation};

/// Largest dimension accepted by the decoder (guards memory on hostile headers).
const MAX_DIM: usize = 32_768;

/// An 8-bit RGB image, rows top to bottom, no padding.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 3` bytes.
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for RgbImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RgbImage({}x{})", self.width, self.height)
    }
}

/// Decodes an embedded image of any kind (`bytes` are its range in the file), fits it inside
/// `fit` (upright width, height) if given, and applies `orientation`.
///
/// # Errors
/// [`RawError::Decode`] if it cannot be decoded.
pub fn decode_image(
    bytes: &[u8],
    image: &EmbeddedImage,
    orientation: Orientation,
    fit: Option<(u32, u32)>,
) -> Result<RgbImage, RawError> {
    match image.kind {
        ImageKind::Jpeg => decode_jpeg(bytes, orientation, fit),
        ImageKind::JpegBadSoi => {
            let mut fixed = bytes.to_vec();
            if let Some(first) = fixed.first_mut() {
                *first = 0xFF;
            }
            decode_jpeg(&fixed, orientation, fit)
        }
        ImageKind::Rgb8 => {
            let len = (image.width as usize)
                .checked_mul(image.height as usize)
                .and_then(|p| p.checked_mul(3))
                .filter(|&l| l <= bytes.len())
                .ok_or_else(|| RawError::Decode("RGB preview shorter than its size".into()))?;
            let stored = RgbImage {
                width: image.width,
                height: image.height,
                pixels: bytes[..len].to_vec(),
            };
            let fit = fit.map(|(w, h)| {
                if orientation.swaps_axes() {
                    (h, w)
                } else {
                    (w, h)
                }
            });
            let sized = match fit {
                Some((tw, th)) => resize_to_fit(stored, tw, th)?,
                None => stored,
            };
            Ok(orient(sized, orientation))
        }
    }
}

/// Decodes `jpeg`, fits it inside `fit` (upright width, height) if given, and applies
/// `orientation`.
///
/// # Errors
/// [`RawError::Decode`] if the JPEG cannot be decoded.
pub fn decode_jpeg(
    jpeg: &[u8],
    orientation: Orientation,
    fit: Option<(u32, u32)>,
) -> Result<RgbImage, RawError> {
    let info = crate::jpeg::info(jpeg).ok_or_else(|| RawError::Decode("not a JPEG".into()))?;
    if info.pixels() > crate::jpeg::MAX_PIXELS {
        return Err(RawError::Decode(format!(
            "JPEG too large ({} × {})",
            info.width, info.height
        )));
    }
    if !info.is_displayable() {
        return Err(RawError::Decode(format!(
            "unsupported JPEG type (SOF 0x{:02X})",
            info.sof
        )));
    }
    // Target in stored orientation.
    let fit = fit.map(|(w, h)| {
        if orientation.swaps_axes() {
            (h, w)
        } else {
            (w, h)
        }
    });
    let scale = fit.and_then(|(tw, th)| dct_scale(info.width, info.height, tw, th));

    let stored = decode_raw(jpeg, scale)?;
    let sized = match fit {
        Some((tw, th)) => resize_to_fit(stored, tw, th)?,
        None => stored,
    };
    Ok(orient(sized, orientation))
}

/// Decodes `jpeg` in its stored orientation, scaled down by the largest DCT factor (½, ¼ or ⅛)
/// that keeps it at least `min` (width, height), as Pillow's `draft` does. No resizing: the
/// caller resizes, so identification sees the same pixels it was built and checked with.
///
/// # Errors
/// [`RawError::Decode`] if the JPEG cannot be decoded.
pub fn decode_jpeg_draft(jpeg: &[u8], min: Option<(u32, u32)>) -> Result<RgbImage, RawError> {
    let info = crate::jpeg::info(jpeg).ok_or_else(|| RawError::Decode("not a JPEG".into()))?;
    if info.pixels() > crate::jpeg::MAX_PIXELS {
        return Err(RawError::Decode(format!(
            "JPEG too large ({} × {})",
            info.width, info.height
        )));
    }
    if !info.is_displayable() {
        return Err(RawError::Decode(format!(
            "unsupported JPEG type (SOF 0x{:02X})",
            info.sof
        )));
    }
    let scale = min.and_then(|(tw, th)| dct_scale(info.width, info.height, tw.max(1), th.max(1)));
    decode_raw(jpeg, scale)
}

/// Fits a stored-orientation image inside `fit` (upright width, height) and turns it upright.
///
/// # Errors
/// [`RawError::Decode`] if resizing fails.
pub fn fit_and_orient(
    stored: RgbImage,
    orientation: Orientation,
    fit: Option<(u32, u32)>,
) -> Result<RgbImage, RawError> {
    let fit = fit.map(|(w, h)| {
        if orientation.swaps_axes() {
            (h, w)
        } else {
            (w, h)
        }
    });
    let sized = match fit {
        Some((tw, th)) => resize_to_fit(stored, tw, th)?,
        None => stored,
    };
    Ok(orient(sized, orientation))
}

/// The strongest DCT reduction that still leaves the image at least as big as the target.
fn dct_scale(w: u32, h: u32, tw: u32, th: u32) -> Option<JpegScale> {
    let factor = |f: u32| w / f >= tw && h / f >= th;
    if factor(8) {
        Some(JpegScale::Eighth)
    } else if factor(4) {
        Some(JpegScale::Quarter)
    } else if factor(2) {
        Some(JpegScale::Half)
    } else {
        None
    }
}

fn decode_raw(jpeg: &[u8], scale: Option<JpegScale>) -> Result<RgbImage, RawError> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(MAX_DIM)
        .set_max_height(MAX_DIM)
        .jpeg_set_scale(scale);
    // zune-jpeg is careful, but a decoder bug on a hostile file must not take Imai down:
    // any panic inside it becomes an error.
    let result = std::panic::catch_unwind(|| -> Result<RgbImage, String> {
        let mut d = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
        d.decode_headers().map_err(|e| e.to_string())?;
        let size = d.output_buffer_size().ok_or("no output size")?;
        let info = d.info().ok_or("no image info")?;
        let (w, h) = scaled_dims(u32::from(info.width), u32::from(info.height), scale);
        let expected = (w as usize)
            .checked_mul(h as usize)
            .and_then(|p| p.checked_mul(3))
            .ok_or("too large")?;
        if size != expected {
            return Err(format!("unexpected output size {size} for {w}x{h}"));
        }
        // zune-jpeg's own header reading decides the size; check it again before allocating.
        if u64::try_from(size).map_or(true, |s| s > crate::jpeg::MAX_PIXELS * 3) {
            return Err(format!("JPEG too large ({w} × {h})"));
        }
        let mut pixels = vec![0u8; size];
        d.decode_into(&mut pixels).map_err(|e| e.to_string())?;
        Ok(RgbImage {
            width: w,
            height: h,
            pixels,
        })
    });
    match result {
        Ok(Ok(img)) => Ok(img),
        Ok(Err(e)) => Err(RawError::Decode(e)),
        Err(_) => Err(RawError::Decode("decoder panicked".into())),
    }
}

/// Output size for a DCT scale (rounded up, as the decoder does).
fn scaled_dims(w: u32, h: u32, scale: Option<JpegScale>) -> (u32, u32) {
    let d = match scale {
        Some(JpegScale::Half) => 2,
        Some(JpegScale::Quarter) => 4,
        Some(JpegScale::Eighth) => 8,
        _ => 1,
    };
    (w.div_ceil(d), h.div_ceil(d))
}

/// Fits `img` inside `tw` × `th`, keeping its aspect ratio; never enlarges.
fn resize_to_fit(img: RgbImage, tw: u32, th: u32) -> Result<RgbImage, RawError> {
    if tw == 0 || th == 0 {
        return Err(RawError::Decode("target size is zero".into()));
    }
    if img.width <= tw && img.height <= th {
        return Ok(img);
    }
    let s = (f64::from(tw) / f64::from(img.width)).min(f64::from(th) / f64::from(img.height));
    // Rounded and clamped to 1..=original, so the casts cannot overflow.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (w, h) = (
        ((f64::from(img.width) * s).round() as u32).clamp(1, img.width),
        ((f64::from(img.height) * s).round() as u32).clamp(1, img.height),
    );
    let src = Image::from_vec_u8(img.width, img.height, img.pixels, PixelType::U8x3)
        .map_err(|e| RawError::Decode(e.to_string()))?;
    let mut dst = Image::new(w, h, PixelType::U8x3);
    Resizer::new()
        .resize(
            &src,
            &mut dst,
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom)),
        )
        .map_err(|e| RawError::Decode(e.to_string()))?;
    Ok(RgbImage {
        width: w,
        height: h,
        pixels: dst.into_vec(),
    })
}

/// A whole preview as the camera stored it. Turning 45 megapixels upright takes longer than
/// decoding them, so only the parts that are shown are turned.
#[derive(Debug)]
pub struct StoredPreview {
    img: RgbImage,
    orientation: Orientation,
}

impl StoredPreview {
    /// `img` is upright once `orientation` is applied.
    pub fn new(img: RgbImage, orientation: Orientation) -> Self {
        Self { img, orientation }
    }

    /// Its upright width and height.
    pub fn size(&self) -> (u32, u32) {
        if self.orientation.swaps_axes() {
            (self.img.height, self.img.width)
        } else {
            (self.img.width, self.img.height)
        }
    }

    /// The upright part from `min` to `max` (x, y in upright pixels; brought within the photo, at
    /// least one pixel), scaled down to fit inside `most` when it is clearly bigger.
    ///
    /// # Errors
    /// [`RawError::Decode`] if resizing fails.
    pub fn part(
        &self,
        min: (u32, u32),
        max: (u32, u32),
        most: (u32, u32),
    ) -> Result<RgbImage, RawError> {
        let (w, h) = self.size();
        let bad = || RawError::Decode("empty preview".into());
        if w == 0 || h == 0 {
            return Err(bad());
        }
        let (x0, y0) = (min.0.min(w - 1), min.1.min(h - 1));
        let (x1, y1) = (max.0.clamp(x0 + 1, w), max.1.clamp(y0 + 1, h));
        // The same corners as stored: the inverse of what `orient` does.
        let (sw, sh) = (self.img.width, self.img.height);
        let (left, top, right, bottom) = match self.orientation.value() {
            2 => (sw - x1, y0, sw - x0, y1),
            3 => (sw - x1, sh - y1, sw - x0, sh - y0),
            4 => (x0, sh - y1, x1, sh - y0),
            5 => (y0, x0, y1, x1),
            6 => (y0, sh - x1, y1, sh - x0),
            7 => (sw - y1, sh - x1, sw - y0, sh - x0),
            8 => (sw - y1, x0, sw - y0, x1),
            _ => (x0, y0, x1, y1),
        };
        let line = sw as usize * 3;
        let mut pixels = Vec::with_capacity((right - left) as usize * (bottom - top) as usize * 3);
        for row in self
            .img
            .pixels
            .chunks_exact(line)
            .take(bottom as usize)
            .skip(top as usize)
        {
            pixels.extend_from_slice(
                row.get(left as usize * 3..right as usize * 3)
                    .ok_or_else(bad)?,
            );
        }
        let cut = RgbImage {
            width: right - left,
            height: bottom - top,
            pixels,
        };
        // A few pixels more than there is room for are not worth softening the rest.
        let near = |have: u32, room: u32| have <= room.saturating_add(room / 50);
        let fit = (!near(x1 - x0, most.0) || !near(y1 - y0, most.1)).then_some(most);
        fit_and_orient(cut, self.orientation, fit)
    }
}

/// Applies an EXIF orientation by moving pixels.
pub fn orient(img: RgbImage, o: Orientation) -> RgbImage {
    let v = o.value();
    if v == 1 {
        return img;
    }
    let (w, h) = (img.width as usize, img.height as usize);
    // `RgbImage` has public fields: an inconsistent one is returned unrotated, not indexed.
    if w.checked_mul(h).and_then(|p| p.checked_mul(3)) != Some(img.pixels.len()) {
        return img;
    }
    let (nw, nh) = if o.swaps_axes() { (h, w) } else { (w, h) };
    let mut out = vec![0u8; img.pixels.len()];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match v {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                _ => (y, w - 1 - x), // 8
            };
            let s = (y * w + x) * 3;
            let d = (ny * nw + nx) * 3;
            out[d..d + 3].copy_from_slice(&img.pixels[s..s + 3]);
        }
    }
    // nw/nh come from u32 width/height, so they fit.
    #[allow(clippy::cast_possible_truncation)]
    RgbImage {
        width: nw as u32,
        height: nh as u32,
        pixels: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> RgbImage {
        let pixels = (0..w * h)
            .flat_map(|i| [u8::try_from(i % 251).unwrap(), 0, 0])
            .collect();
        RgbImage {
            width: w,
            height: h,
            pixels,
        }
    }

    #[test]
    fn a_part_is_the_same_as_cut_from_the_upright_photo() {
        let (w, h) = (7u32, 5u32);
        let pixels = (0..w * h * 3).map(|v| u8::try_from(v).unwrap()).collect();
        let img = RgbImage {
            width: w,
            height: h,
            pixels,
        };
        for value in 1..=8 {
            let o = Orientation::from_exif(value);
            let upright = orient(img.clone(), o);
            let p = StoredPreview::new(img.clone(), o);
            assert_eq!(p.size(), (upright.width, upright.height));
            let part = p.part((1, 2), (4, 5), (99, 99)).unwrap();
            assert_eq!((part.width, part.height), (3, 3), "orientation {value}");
            for y in 0..3usize {
                for x in 0..3usize {
                    let a = (y * 3 + x) * 3;
                    let b = ((y + 2) * upright.width as usize + x + 1) * 3;
                    assert_eq!(part.pixels[a..a + 3], upright.pixels[b..b + 3], "{value}");
                }
            }
            // Outside the photo, or upside down: something, not the end of Imai.
            assert!(p.part((90, 90), (0, 0), (99, 99)).is_ok());
        }
    }

    #[test]
    fn a_big_part_is_scaled_to_the_room_there_is() {
        let img = RgbImage {
            width: 400,
            height: 300,
            pixels: vec![9; 400 * 300 * 3],
        };
        let p = StoredPreview::new(img, Orientation::from_exif(6));
        let all = p.part((0, 0), p.size(), (150, 150)).unwrap();
        assert_eq!((all.width, all.height), (113, 150));
        let near = p.part((0, 0), (151, 151), (150, 150)).unwrap();
        assert_eq!((near.width, near.height), (151, 151));
    }

    #[test]
    fn orientation_moves_the_top_left_pixel() {
        // Stored pixel (0,0) has value 0; pixel (1,0) value 1; pixel (0,1) value 3 (w = 3).
        let i = img(3, 2);
        let at = |im: &RgbImage, x: usize, y: usize| im.pixels[(y * im.width as usize + x) * 3];
        let r6 = orient(i.clone(), Orientation::from_exif(6));
        assert_eq!((r6.width, r6.height), (2, 3));
        // Rotating 90° clockwise puts stored (0,0) at the top right.
        assert_eq!(at(&r6, 1, 0), 0);
        let r8 = orient(i.clone(), Orientation::from_exif(8));
        assert_eq!(at(&r8, 0, 2), 0);
        let r3 = orient(i.clone(), Orientation::from_exif(3));
        assert_eq!(at(&r3, 2, 1), 0);
        assert_eq!(orient(i.clone(), Orientation::NORMAL), i);
    }

    #[test]
    fn pixel_and_unit_mappings_agree() {
        // The focus mapping (Orientation::map_unit) and the pixel rotation must agree.
        let (w, h) = (4u32, 2u32);
        for o in 1..=8 {
            let o = Orientation::from_exif(o);
            let mut i = img(w, h);
            i.pixels.iter_mut().for_each(|p| *p = 0);
            i.pixels[((w as usize) + 3) * 3] = 255; // stored pixel (3, 1)
            let r = orient(i, o);
            let pos = r.pixels.chunks(3).position(|p| p[0] == 255).unwrap();
            let (rx, ry) = (pos % r.width as usize, pos / r.width as usize);
            let (u, v) = o.map_unit((3.0 + 0.5) / f64::from(w), (1.0 + 0.5) / f64::from(h));
            let (ex, ey) = (u * f64::from(r.width) - 0.5, v * f64::from(r.height) - 0.5);
            let (rx, ry) = (
                f64::from(u32::try_from(rx).unwrap()),
                f64::from(u32::try_from(ry).unwrap()),
            );
            assert!(
                (ex - rx).abs() < 1e-9 && (ey - ry).abs() < 1e-9,
                "orientation {o:?}"
            );
        }
    }

    #[test]
    fn dct_scale_choice() {
        assert_eq!(dct_scale(8256, 5504, 1024, 683), Some(JpegScale::Eighth));
        assert_eq!(dct_scale(8256, 5504, 1920, 1280), Some(JpegScale::Quarter));
        assert_eq!(dct_scale(8256, 5504, 4000, 2700), Some(JpegScale::Half));
        assert_eq!(dct_scale(8256, 5504, 8000, 5000), None);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(decode_jpeg(b"not a jpeg", Orientation::NORMAL, None).is_err());
        assert!(
            decode_jpeg(
                &[
                    0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0, 8, 0, 8, 3, 1, 0x11, 0, 2, 0x11, 0, 3,
                    0x11, 0
                ],
                Orientation::NORMAL,
                None
            )
            .is_err()
        );
    }
}
