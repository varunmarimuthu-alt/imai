// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads a whole file's bytes into an [`Inspection`]: format, embedded JPEGs and metadata.
//! Works on a byte slice so it can be fuzzed and tested without files.

use std::ops::Range;

use serde::Serialize;

use crate::RawError;
use crate::bytes::{Bytes, Endian};
use crate::exif;
use crate::jpeg;
use crate::makernote::{self, MakerInfo, SensorFocus};
use crate::model::{EmbeddedJpeg, FocusArea, Format, Metadata};
use crate::tiff::{Ifd, Magic, Tiff, tag};

/// Smallest long edge accepted as a thumbnail.
const THUMB_MIN_EDGE: u32 = 120;
/// `SubIFD` nesting followed.
const MAX_SUBIFD_DEPTH: u8 = 2;

/// Everything known about a file without decoding pixels.
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    /// Container type.
    pub format: Format,
    /// Metadata.
    pub metadata: Metadata,
    /// The largest displayable embedded JPEG (for a JPEG file, the file itself).
    pub preview: Option<EmbeddedJpeg>,
    /// A small embedded JPEG, if the file carries one separate from the preview.
    pub thumbnail: Option<EmbeddedJpeg>,
    /// Every displayable embedded JPEG found, largest first.
    pub jpegs: Vec<EmbeddedJpeg>,
    /// The focus area in pixels of the upright preview: centre x, centre y, width, height.
    pub focus_in_preview_px: Option<[f64; 4]>,
    /// Nikon `NEFCompression` value, used to refuse full decodes of HE/HE*.
    #[serde(skip)]
    pub nef_compression: Option<u16>,
}

#[derive(Default)]
struct Gather {
    meta: Metadata,
    candidates: Vec<(Range<usize>, &'static str)>,
    focus: Option<SensorFocus>,
    nef_compression: Option<u16>,
}

impl Gather {
    fn take_maker(&mut self, info: MakerInfo) {
        self.candidates.extend(info.previews);
        if self.focus.is_none() {
            self.focus = info.focus;
        }
        self.nef_compression = self.nef_compression.or(info.nef_compression);
    }
}

/// Inspects a whole file held in memory.
///
/// # Errors
/// [`RawError::NotRecognised`] if the bytes are not a supported container.
pub fn inspect(data: &[u8]) -> Result<Inspection, RawError> {
    let mut g = Gather::default();
    let format = if jpeg::is_jpeg(data) {
        standalone_jpeg(data, &mut g);
        Format::Jpeg
    } else if crate::raf::is_raf(data) {
        raf(data, &mut g);
        Format::Raf
    } else if crate::bmff::is_cr3(data) {
        cr3(data, &mut g);
        Format::Cr3
    } else if let Some(t) = Tiff::parse(Bytes::new(data, Endian::Little), 0) {
        tiff_file(&t, &mut g)
    } else {
        return Err(RawError::NotRecognised);
    };
    Ok(finish(data, format, g))
}

fn finish(data: &[u8], format: Format, mut g: Gather) -> Inspection {
    let mut jpegs: Vec<EmbeddedJpeg> = Vec::new();
    for (range, source) in g.candidates {
        if jpegs.iter().any(|j| j.range.start == range.start) {
            continue;
        }
        let Some(bytes) = data.get(range.clone()) else {
            continue;
        };
        let Some(info) = jpeg::info(bytes) else {
            continue;
        };
        if info.is_displayable() {
            jpegs.push(EmbeddedJpeg {
                range,
                width: info.width,
                height: info.height,
                source,
            });
        }
    }
    jpegs.sort_by(|a, b| {
        b.pixels()
            .cmp(&a.pixels())
            .then(a.range.start.cmp(&b.range.start))
    });
    let preview = jpegs.first().cloned();
    let thumbnail = jpegs
        .iter()
        .skip(1)
        .rev()
        .find(|j| j.width.max(j.height) >= THUMB_MIN_EDGE)
        .filter(|j| preview.as_ref().is_some_and(|p| j.pixels() < p.pixels()))
        .cloned();

    let o = g.meta.orientation;
    if let Some(f) = g.focus.take() {
        g.meta.focus = upright_focus(&f, o);
        if g.meta.focus.is_none() {
            g.meta
                .notes
                .push(format!("focus: {} out of range", f.source));
        }
    }
    let focus_in_preview_px = match (&g.meta.focus, &preview) {
        (Some(f), Some(p)) => {
            let (w, h) = p.upright_size(o);
            let (x, y, fw, fh) = f.to_pixels(w, h);
            Some([x, y, fw, fh])
        }
        _ => None,
    };
    if preview.is_none() {
        g.meta
            .notes
            .push("preview: no displayable embedded JPEG found".into());
    }
    Inspection {
        format,
        metadata: g.meta,
        preview,
        thumbnail,
        jpegs,
        focus_in_preview_px,
        nef_compression: g.nef_compression,
    }
}

/// Converts a sensor-coordinate focus area into fractions of the upright image.
pub fn upright_focus(f: &SensorFocus, o: crate::model::Orientation) -> Option<FocusArea> {
    if f.frame_w <= 0.0 || f.frame_h <= 0.0 {
        return None;
    }
    let (u, v) = (f.cx / f.frame_w, f.cy / f.frame_h);
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }
    let (x, y) = o.map_unit(u, v);
    let (w, h) = (f.w / f.frame_w, f.h / f.frame_h);
    let (w, h) = if o.swaps_axes() { (h, w) } else { (w, h) };
    Some(FocusArea {
        x,
        y,
        width: w.clamp(0.0, 1.0),
        height: h.clamp(0.0, 1.0),
        in_focus: f.in_focus,
        source: f.source.clone(),
    })
}

// ---------------------------------------------------------------------------------------

fn tiff_file(t: &Tiff<'_>, g: &mut Gather) -> Format {
    let data = t.data.data();
    let chain = t.chain();
    let Some(ifd0) = chain.first() else {
        g.meta.notes.push("tiff: no readable IFD0".into());
        return Format::OtherTiff;
    };
    for (i, ifd) in chain.iter().enumerate() {
        collect_jpegs(t, ifd, if i == 0 { "IFD0" } else { "IFD1+" }, g);
        subifds(t, ifd, 0, g);
    }
    read_metadata(t, ifd0, g);

    let make = g.meta.make.as_deref().unwrap_or("").to_ascii_uppercase();
    let format = match t.magic {
        Magic::Rw2 => Format::Rw2,
        Magic::Orf | Magic::OrfS => Format::Orf,
        Magic::Tiff if data.get(8..10) == Some(b"CR") => Format::Cr2,
        Magic::Tiff if ifd0.get(tag::DNG_VERSION).is_some() => Format::Dng,
        Magic::Tiff if make.starts_with("NIKON") => Format::Nef,
        Magic::Tiff if make.starts_with("SONY") => Format::Arw,
        Magic::Tiff if make.starts_with("PENTAX") || make.starts_with("RICOH") => Format::Pef,
        Magic::Tiff => Format::OtherTiff,
    };

    if format == Format::Rw2 {
        // Panasonic keeps a full JPEG (with complete EXIF) in IFD0 tag 0x002E.
        if let Some(e) = ifd0.get(tag::RW2_JPG_FROM_RAW) {
            let start = e.value_at;
            if let Some(end) = start
                .checked_add(e.count as usize)
                .filter(|&end| end <= data.len())
            {
                g.candidates.push((start..end, "RW2 JpgFromRaw"));
                embedded_exif(data, start..end, g);
            }
        }
    }
    format
}

/// Reads IFD0, the EXIF IFD (with maker note) and the GPS IFD of a TIFF.
fn read_metadata(t: &Tiff<'_>, ifd0: &Ifd, g: &mut Gather) {
    exif::read_ifd0(t, ifd0, &mut g.meta);
    if let Some(exif) = ifd0
        .get(tag::EXIF_IFD)
        .and_then(|e| t.uint(e, 0))
        .and_then(|o| t.ifd(o))
    {
        exif::read_exif_ifd(t, &exif, &mut g.meta);
        if let Some(mn) = exif.get(tag::MAKER_NOTE) {
            let info = makernote::read(t, mn, &mut g.meta);
            g.take_maker(info);
        }
    }
    if let Some(gps) = ifd0
        .get(tag::GPS_IFD)
        .and_then(|e| t.uint(e, 0))
        .and_then(|o| t.ifd(o))
    {
        exif::read_gps_ifd(t, &gps, &mut g.meta);
    }
}

fn subifds(t: &Tiff<'_>, ifd: &Ifd, depth: u8, g: &mut Gather) {
    if depth >= MAX_SUBIFD_DEPTH {
        return;
    }
    let Some(e) = ifd.get(tag::SUB_IFDS) else {
        return;
    };
    for i in 0..e.count.min(16) {
        if let Some(sub) = t.uint(e, i).and_then(|o| t.ifd(o)) {
            collect_jpegs(t, &sub, "SubIFD", g);
            subifds(t, &sub, depth + 1, g);
        }
    }
}

/// JPEG candidates in one IFD: JPEGInterchangeFormat/Length, or a single JPEG strip.
fn collect_jpegs(t: &Tiff<'_>, ifd: &Ifd, label: &'static str, g: &mut Gather) {
    if let Some(r) = makernote::jpeg_range(t, ifd, tag::JPEG_OFFSET, tag::JPEG_LENGTH) {
        g.candidates.push((r, label));
    }
    let compression = ifd.get(tag::COMPRESSION).and_then(|e| t.uint(e, 0));
    if matches!(compression, Some(6 | 7 | 99 | 34892))
        && let (Some(o), Some(l)) = (ifd.get(tag::STRIP_OFFSETS), ifd.get(tag::STRIP_BYTE_COUNTS))
        && o.count == 1
        && l.count == 1
        && let (Some(off), Some(len)) = (t.uint(o, 0).and_then(|v| t.abs(v)), t.uint(l, 0))
        && let Some(end) = off.checked_add(len as usize).filter(|&e| e <= t.data.len())
    {
        g.candidates.push((off..end, label));
    }
}

/// Metadata from the EXIF block of a JPEG embedded at `range` (RW2, RAF).
fn embedded_exif(data: &[u8], range: Range<usize>, g: &mut Gather) {
    let Some(bytes) = data.get(range.clone()) else {
        return;
    };
    let Some(info) = jpeg::info(bytes) else {
        return;
    };
    let Some(exif_at) = info.exif_at else { return };
    let Some(t) = Tiff::parse(Bytes::new(data, Endian::Little), range.start + exif_at) else {
        return;
    };
    let chain = t.chain();
    if let Some(ifd0) = chain.first() {
        read_metadata(&t, ifd0, g);
    }
}

fn standalone_jpeg(data: &[u8], g: &mut Gather) {
    g.candidates.push((0..data.len(), "JPEG image"));
    let Some(info) = jpeg::info(data) else { return };
    let Some(exif_at) = info.exif_at else {
        g.meta.notes.push("jpeg: no EXIF".into());
        return;
    };
    let Some(t) = Tiff::parse(Bytes::new(data, Endian::Little), exif_at) else {
        return;
    };
    let chain = t.chain();
    if let Some(ifd0) = chain.first() {
        read_metadata(&t, ifd0, g);
    }
    if let Some(ifd1) = chain.get(1) {
        collect_jpegs(&t, ifd1, "EXIF thumbnail", g);
    }
}

fn raf(data: &[u8], g: &mut Gather) {
    let Some(r) = crate::raf::parse(data) else {
        return;
    };
    if let Some(range) = r.jpeg {
        g.candidates.push((range.clone(), "RAF JPEG"));
        embedded_exif(data, range.clone(), g);
        // The EXIF thumbnail inside the RAF's JPEG: offsets are relative to that EXIF.
        if let Some(info) = data.get(range.clone()).and_then(jpeg::info)
            && let Some(t) = info
                .exif_at
                .and_then(|a| Tiff::parse(Bytes::new(data, Endian::Little), range.start + a))
            && let Some(ifd1) = t.chain().get(1)
        {
            collect_jpegs(&t, ifd1, "RAF EXIF thumbnail", g);
        }
    } else {
        g.meta.notes.push("raf: no embedded JPEG".into());
    }
    if g.meta.model.is_none() {
        g.meta.model = r.camera;
    }
    if g.meta.make.is_none() {
        g.meta.make = Some("FUJIFILM".into());
    }
}

fn cr3(data: &[u8], g: &mut Gather) {
    let Some(c) = crate::bmff::parse(data) else {
        return;
    };
    let tiff_at = |i: usize| {
        let r = c.cmt[i].clone()?;
        let t = Tiff::parse(Bytes::new(data, Endian::Little), r.start)?;
        let ifd = t.ifd(t.first_ifd)?;
        Some((t, ifd))
    };
    if let Some((t, ifd)) = tiff_at(0) {
        exif::read_ifd0(&t, &ifd, &mut g.meta);
    }
    if let Some((t, ifd)) = tiff_at(1) {
        exif::read_exif_ifd(&t, &ifd, &mut g.meta);
    }
    if let Some((t, ifd)) = tiff_at(2) {
        let info = makernote::read_canon(&t, &ifd, &mut g.meta);
        g.take_maker(info);
    }
    if let Some((t, ifd)) = tiff_at(3) {
        exif::read_gps_ifd(&t, &ifd, &mut g.meta);
    }
    for r in c.track_samples {
        g.candidates.push((r, "CR3 track"));
    }
    if let Some(r) = c.preview {
        g.candidates.push((r, "CR3 PRVW"));
    }
    if let Some(r) = c.thumbnail {
        g.candidates.push((r, "CR3 THMB"));
    }
}
