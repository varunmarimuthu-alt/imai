// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Maker notes: the camera makers' own metadata inside EXIF.
//!
//! Only documented fields are read (layouts as published in the `ExifTool` tag tables, and
//! `LibRaw` for Nikon compression values). Anything unknown is left out rather than guessed,
//! and a note says why when a value the photographer would expect is missing.
//!
//! Focus points are returned in *sensor* (stored-image) coordinates as [`SensorFocus`]; the
//! caller maps them into the upright preview using the EXIF orientation.

use std::ops::Range;

use crate::bytes::Endian;
use crate::model::{ImageKind, Metadata};
use crate::tiff::{Entry, Ifd, Tiff};

/// A focus area in the stored (unrotated) image, in the camera's own frame of reference.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorFocus {
    /// Centre x in frame units.
    pub cx: f64,
    /// Centre y in frame units.
    pub cy: f64,
    /// Area width in frame units (0 for a point).
    pub w: f64,
    /// Area height in frame units.
    pub h: f64,
    /// Frame width the coordinates refer to.
    pub frame_w: f64,
    /// Frame height.
    pub frame_h: f64,
    /// Focus achieved, if recorded.
    pub in_focus: Option<bool>,
    /// The record it came from.
    pub source: String,
}

/// What a maker note adds.
#[derive(Debug, Default)]
pub struct MakerInfo {
    /// Focus in sensor coordinates.
    pub focus: Option<SensorFocus>,
    /// Extra embedded previews (absolute byte ranges) with where they came from.
    pub previews: Vec<(Range<usize>, &'static str, ImageKind)>,
    /// Nikon `NEFCompression` value.
    pub nef_compression: Option<u16>,
}

/// Reads the maker note in `entry` (the EXIF `MakerNote` tag) of TIFF `t`.
pub fn read(t: &Tiff<'_>, entry: &Entry, m: &mut Metadata) -> MakerInfo {
    let mut info = MakerInfo::default();
    let Some(raw) = t.value_bytes(entry) else {
        return info;
    };
    let at = entry.value_at;
    let make = m.make.as_deref().unwrap_or("").to_ascii_uppercase();
    if raw.starts_with(b"Nikon\0") {
        nikon(t, at, m, &mut info);
    } else if make.starts_with("CANON") {
        if let Some(ifd) = t.ifd_at(at) {
            canon(t, &ifd, m, &mut info);
        }
    } else if raw.starts_with(b"SONY DSC \0\0\0") || raw.starts_with(b"SONY CAM \0\0\0") {
        if let Some(ifd) = t.ifd_at(at + 12) {
            sony(t, &ifd, m, &mut info);
        }
    } else if make.starts_with("SONY") {
        if let Some(ifd) = t.ifd_at(at) {
            sony(t, &ifd, m, &mut info);
        }
    } else if raw.starts_with(b"FUJIFILM") {
        fujifilm(t, at, m);
    } else if raw.starts_with(b"OLYMPUS\0") || raw.starts_with(b"OM SYSTEM\0") {
        olympus(t, at, raw, &mut info);
    } else if raw.starts_with(b"AOC\0") || raw.starts_with(b"PENTAX \0") {
        pentax(t, at, raw, &mut info);
    } else if (make.starts_with("MINOLTA") || make.starts_with("KONICA MINOLTA"))
        && let Some(ifd) = t.ifd_at(at)
    {
        minolta(t, &ifd, &mut info);
    }
    info
}

// ---------------------------------------------------------------------------------------
// Nikon (type 3 maker note: "Nikon\0" + version + an embedded TIFF header at +10)
// ---------------------------------------------------------------------------------------

/// Nikon `NEFCompression` (tag 0x0093) names. 13 and 14 are the HE and HE* (ticoRAW) modes.
pub fn nef_compression_name(v: u16) -> Option<&'static str> {
    Some(match v {
        1 => "Lossy (type 1)",
        2 => "Uncompressed",
        3 => "Lossless",
        4 => "Lossy (type 2)",
        5 => "Striped packed 12-bit",
        6 => "Uncompressed (reduced to 12-bit)",
        7 => "Unpacked 12-bit",
        8 => "Small",
        9 => "Packed 12-bit",
        10 => "Packed 14-bit",
        13 => "High Efficiency",
        14 => "High Efficiency*",
        _ => return None,
    })
}

fn nikon(outer: &Tiff<'_>, at: usize, m: &mut Metadata, info: &mut MakerInfo) {
    let Some(t) = Tiff::parse(outer.data, at + 10) else {
        return;
    };
    let Some(ifd) = t.ifd(t.first_ifd) else {
        return;
    };
    let get = |tag| ifd.get(tag);

    if m.iso.is_none() {
        m.iso = get(0x0002).and_then(|e| t.uint(e, 1)).filter(|&v| v > 0);
    }
    if m.lens.is_none() {
        // 0x0084 Lens: min/max focal length, min/max aperture (rationals).
        if let Some(e) = get(0x0084) {
            let v: Vec<f64> = (0..4).filter_map(|i| t.real(e, i)).collect();
            if v.len() == 4 && v[0] > 0.0 {
                m.lens = Some(lens_text(v[0], v[1], v[2], v[3]));
            }
        }
    }
    if let Some(v) = get(0x0089).and_then(|e| t.uint(e, 0)) {
        // ShootingMode: bit 0 Continuous, bit 11 Pre-capture.
        m.burst.continuous = Some(v & 1 != 0);
        m.burst.pre_release_capture = Some(v & (1 << 11) != 0);
    }
    m.burst.shutter_count = m
        .burst
        .shutter_count
        .or_else(|| get(0x00A7).and_then(|e| t.uint(e, 0)));
    m.burst.image_count = m
        .burst
        .image_count
        .or_else(|| get(0x00A5).and_then(|e| t.uint(e, 0)));
    if m.serial.is_none() {
        m.serial = get(0x001D).and_then(|e| t.text(e));
    }
    // `NEFCompression`: tag 0x0093 on DSLRs and older Z bodies. Newer Z bodies (Z8, Z9 with
    // recent firmware) drop it and keep the same value as a little-endian int16u at byte 10
    // of tag 0x0051 (ExifTool's MakerNotes0x51 table).
    let compression = get(0x0093)
        .and_then(|e| t.uint(e, 0))
        .and_then(|v| u16::try_from(v).ok())
        .or_else(|| {
            let b = t.value_bytes(get(0x0051)?)?;
            crate::bytes::Bytes::new(b, Endian::Little).u16(10)
        });
    if let Some(c) = compression {
        info.nef_compression = Some(c);
        m.raw_compression = nef_compression_name(c).map(str::to_owned);
    }
    // 0x0011 PreviewIFD: offsets inside are relative to the maker note's TIFF header.
    if let Some(off) = get(0x0011).and_then(|e| t.uint(e, 0))
        && let Some(p) = t.ifd(off)
        && let Some(r) = jpeg_range(&t, &p, 0x0201, 0x0202)
    {
        info.previews.push((r, "Nikon PreviewIFD", ImageKind::Jpeg));
    }
    if let Some(e) = get(0x00B7) {
        match t.value_bytes(e) {
            Some(b) => nikon_af(b, t.endian(), m, info),
            None => m.notes.push("focus: Nikon AFInfo2 out of bounds".into()),
        }
    }
}

fn lens_text(fmin: f64, fmax: f64, amin: f64, amax: f64) -> String {
    let f = if (fmax - fmin).abs() < 0.5 {
        format!("{fmin:.0}mm")
    } else {
        format!("{fmin:.0}-{fmax:.0}mm")
    };
    let a = if (amax - amin).abs() < 0.05 {
        format!("f/{amin:.1}")
    } else {
        format!("f/{amin:.1}-{amax:.1}")
    };
    format!("{f} {a}")
}

/// Nikon Z `AFAreaMode` codes for Auto-area: 197 (`AFInfo2V0400` and `V0300`) and 199
/// (`V0300`), from `ExifTool`'s tables.
const NIKON_AUTO_AREA: [u8; 2] = [197, 199];

/// Names of Nikon Z `AFAreaMode` codes (`ExifTool`'s `AFInfo2V0300` / `V0400` tables).
fn nikon_z_area_name(v: u8) -> String {
    match v {
        192 => "Pinpoint".into(),
        193 => "Single".into(),
        194 => "Dynamic".into(),
        195 => "Wide (S)".into(),
        196 => "Wide (L)".into(),
        197 | 199 => "Auto".into(),
        204 => "Dynamic Area (S)".into(),
        205 => "Dynamic Area (M)".into(),
        206 => "Dynamic Area (L)".into(),
        207 => "3D-tracking".into(),
        208 => "Wide (C1/C2)".into(),
        _ => format!("mode {v}"),
    }
}

/// Names of Canon `AFInfo2` `AFAreaMode` codes (`ExifTool`'s Canon `AFInfo2` table).
fn canon_area_name(v: i64) -> String {
    match v {
        0 => "Off (Manual Focus)".into(),
        1 => "AF Point Expansion (surround)".into(),
        2 => "Single-point AF".into(),
        4 => "Auto".into(),
        5 => "Face Detect AF".into(),
        6 => "Face + Tracking".into(),
        7 => "Zone AF".into(),
        8 => "AF Point Expansion (4 point)".into(),
        9 => "Spot AF".into(),
        10 => "AF Point Expansion (8 point)".into(),
        11 => "Flexizone Multi (49 point)".into(),
        12 => "Flexizone Multi (9 point)".into(),
        13 => "Flexizone Single".into(),
        14 => "Large Zone AF".into(),
        16 => "Large Zone AF (vertical)".into(),
        17 => "Large Zone AF (horizontal)".into(),
        19 => "Flexible Zone AF 1".into(),
        20 => "Flexible Zone AF 2".into(),
        21 => "Flexible Zone AF 3".into(),
        22 => "Whole Area AF".into(),
        _ => format!("mode {v}"),
    }
}

/// Nikon `AFInfo2` (tag 0x00B7). Offsets per `ExifTool`'s AFInfo2V0100/0101/0300/0400 tables.
/// The area is "AFAreaX/YPosition: centre of AF area in `AFImage` coordinates" with
/// "AFAreaWidth/Height: size of AF area in `AFImage` pixels".
fn nikon_af(b: &[u8], endian: Endian, m: &mut Metadata, info: &mut MakerInfo) {
    let d = crate::bytes::Bytes::new(b, endian);
    let Some(ver) = d.slice(0, 4) else { return };
    let method = d.u8(4);
    if matches!(ver, b"0300" | b"0400") {
        m.af_area_mode = d.u8(5).map(nikon_z_area_name);
    }
    let u16f = |o: usize| d.u16(o).map(f64::from);
    // (image w, image h, x, y, w, h) offsets, whether coordinates are valid, focus result.
    let (layout, valid, in_focus): ([usize; 6], bool, Option<bool>) = match ver {
        b"0100" => (
            [16, 18, 20, 22, 24, 26],
            method == Some(1),
            d.u8(28).map(|v| v != 0),
        ),
        b"0101" => (
            [70, 72, 74, 76, 78, 80],
            method == Some(1),
            d.u8(82).map(|v| v != 0),
        ),
        b"0300" => ([42, 44, 46, 48, 50, 52], d.u8(7) == Some(1), None),
        b"0400" => (
            [62, 64, 66, 68, 70, 72],
            d.u8(7) == Some(1),
            d.u8(74).map(|v| v == 1),
        ),
        _ => {
            m.notes.push(format!(
                "focus: Nikon AFInfo2 version {} not decoded",
                String::from_utf8_lossy(ver)
            ));
            return;
        }
    };
    if !valid {
        m.notes.push(
            "focus: Nikon AF points without coordinates (phase-detect point grid not decoded)"
                .into(),
        );
        return;
    }
    // Owner's rule: when unsure, no box. In Auto-area AF (AFAreaMode 197 in the 0300/0400
    // records) the recorded area can sit beside a moving subject: seen on real Z 8 flight
    // frames, so it is not shown.
    if matches!(ver, b"0300" | b"0400") && d.u8(5).is_some_and(|v| NIKON_AUTO_AREA.contains(&v)) {
        m.notes
            .push("focus: Nikon Auto-area AF; the recorded area is not shown".into());
        return;
    }
    let vals: Option<Vec<f64>> = layout.iter().map(|&o| u16f(o)).collect();
    let Some(v) = vals else {
        m.notes.push("focus: Nikon AFInfo2 too short".into());
        return;
    };
    let (fw, fh, x, y, w, h) = (v[0], v[1], v[2], v[3], v[4], v[5]);
    if fw <= 0.0 || fh <= 0.0 || x > fw || y > fh {
        m.notes
            .push("focus: Nikon AFInfo2 coordinates out of range".into());
        return;
    }
    info.focus = Some(SensorFocus {
        cx: x,
        cy: y,
        w,
        h,
        frame_w: fw,
        frame_h: fh,
        in_focus,
        source: format!("Nikon AFInfo2 {}", String::from_utf8_lossy(ver)),
    });
}

// ---------------------------------------------------------------------------------------
// Canon (IFD at the start of the maker note; offsets relative to the file's TIFF header)
// ---------------------------------------------------------------------------------------

/// Reads a Canon maker-note IFD that has its own TIFF header (CR3 `CMT3`).
pub fn read_canon(t: &Tiff<'_>, ifd: &Ifd, m: &mut Metadata) -> MakerInfo {
    let mut info = MakerInfo::default();
    canon(t, ifd, m, &mut info);
    info
}

fn canon(t: &Tiff<'_>, ifd: &Ifd, m: &mut Metadata, info: &mut MakerInfo) {
    // 0x0001 CameraSettings, index 5 ContinuousDrive (0 = single).
    if let Some(v) = ifd.get(0x0001).and_then(|e| t.int(e, 5)) {
        m.burst.continuous = Some(v != 0);
    }
    if m.lens.is_none() {
        m.lens = ifd.get(0x0095).and_then(|e| t.text(e));
    }
    if let Some(e) = ifd.get(0x0026).or_else(|| ifd.get(0x003C)) {
        // The Y direction of AFInfo2 is documented for EOS bodies only. On PowerShot and
        // other compacts it is unverified, so no focus box is shown rather than a wrong one.
        let eos = m
            .model
            .as_deref()
            .is_some_and(|s| s.to_ascii_uppercase().contains("EOS"));
        if eos {
            canon_af2(t, e, m, info);
        } else {
            m.notes.push(
                "focus: Canon AF points not shown for non-EOS cameras (layout unverified)".into(),
            );
        }
    }
}

/// Canon `AFInfo2` (0x0026, or `AFInfo3` 0x003C with the same layout). int16 words:
/// 0 size, 1 area mode, 2 N points, 3 valid points, 4–5 Canon image size, 6–7 AF image size,
/// then N widths, N heights, N x positions, N y positions (signed, relative to the centre),
/// then the in-focus bitmask and the selected bitmask (16 points per word).
fn canon_af2(t: &Tiff<'_>, e: &Entry, m: &mut Metadata, info: &mut MakerInfo) {
    let w = |i: u32| t.int(e, i);
    // Cameras store the record as unsigned SHORTs (TIFF type 3), but the positions are
    // signed 16-bit values (ExifTool reads them as int16s): reinterpret the bits.
    let signed = |i: u32| match e.typ {
        3 | 8 => t
            .uint(e, i)
            .and_then(|v| u16::try_from(v).ok())
            .map(|v| i64::from(v.cast_signed())),
        _ => t.int(e, i),
    };
    // AFAreaMode (word 1): in modes where the camera picks the points itself (4 Auto,
    // 6 Face + Tracking, 22 Whole Area AF) the box is not trusted, so none is shown.
    m.af_area_mode = w(1).map(canon_area_name);
    if let Some(mode @ (4 | 6 | 22)) = w(1) {
        m.notes.push(format!(
            "focus: Canon automatic AF area (AFAreaMode {mode}); not shown"
        ));
        return;
    }
    let (Some(n), Some(fw), Some(fh)) = (w(2), w(6), w(7)) else {
        return;
    };
    let Ok(n) = u32::try_from(n) else { return };
    if n == 0 || n > 1024 || fw <= 0 || fh <= 0 {
        m.notes
            .push("focus: Canon AFInfo2 has no usable points".into());
        return;
    }
    let words = n.div_ceil(16);
    let bit = |base: u32, i: u32| w(base + i / 16).is_some_and(|v| v & (1 << (i % 16)) != 0);
    let in_focus_base = 8 + 4 * n;
    let selected_base = in_focus_base + words;
    let mut chosen: Vec<u32> = (0..n).filter(|&i| bit(in_focus_base, i)).collect();
    let mut achieved = Some(true);
    if chosen.is_empty() {
        chosen = (0..n).filter(|&i| bit(selected_base, i)).collect();
        achieved = None;
    }
    if chosen.is_empty() {
        m.notes
            .push("focus: Canon AFInfo2 lists no point in focus or selected".into());
        return;
    }
    #[allow(clippy::cast_precision_loss)] // small integers
    let (fw, fh) = (fw as f64, fh as f64);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for i in chosen {
        let (Some(aw), Some(ah), Some(ax), Some(ay)) = (
            w(8 + i),
            w(8 + n + i),
            signed(8 + 2 * n + i),
            signed(8 + 3 * n + i),
        ) else {
            return;
        };
        #[allow(clippy::cast_precision_loss)]
        let (aw, ah, ax, ay) = (aw as f64, ah as f64, ax as f64, ay as f64);
        // Centre-relative; Y is positive upward on EOS bodies (ExifTool's AFInfo note).
        let cx = fw / 2.0 + ax;
        let cy = fh / 2.0 - ay;
        x0 = x0.min(cx - aw / 2.0);
        x1 = x1.max(cx + aw / 2.0);
        y0 = y0.min(cy - ah / 2.0);
        y1 = y1.max(cy + ah / 2.0);
    }
    if !(x0.is_finite() && y0.is_finite()) || x1 < 0.0 || y1 < 0.0 || x0 > fw || y0 > fh {
        m.notes
            .push("focus: Canon AFInfo2 coordinates out of range".into());
        return;
    }
    info.focus = Some(SensorFocus {
        cx: f64::midpoint(x0, x1),
        cy: f64::midpoint(y0, y1),
        w: x1 - x0,
        h: y1 - y0,
        frame_w: fw,
        frame_h: fh,
        in_focus: achieved,
        source: "Canon AFInfo2".into(),
    });
}

// ---------------------------------------------------------------------------------------
// Sony
// ---------------------------------------------------------------------------------------

fn sony(t: &Tiff<'_>, ifd: &Ifd, m: &mut Metadata, info: &mut MakerInfo) {
    // 0xB049 ReleaseMode: 2 = Continuous. 0xB04A SequenceNumber: 0 single, 65535 n/a.
    if let Some(v) = ifd
        .get(0xB049)
        .and_then(|e| t.uint(e, 0))
        .filter(|&v| v != 65535)
    {
        m.burst.continuous = Some(v == 2);
    }
    if let Some(v) = ifd
        .get(0xB04A)
        .and_then(|e| t.uint(e, 0))
        .filter(|&v| v != 65535)
    {
        m.burst.sequence_number = Some(v);
    }
    // 0x2027 FocusLocation (and the newer 0x204A FocusLocation2): sensor width, height,
    // focus x, y, not rotated. 0x2037 FocusFrameSize: frame centred on FocusLocation.
    // AFAreaModeSetting 0x201C: 0 = Wide on every Sony family, where the camera chooses the
    // point itself. Owner's rule: when unsure, no box.
    // Only Wide (0) has the same meaning on every Sony family; other codes differ.
    let sony_mode = ifd.get(0x201C).and_then(|e| t.uint(e, 0));
    m.af_area_mode = sony_mode.map(|v| match v {
        0 => "Wide".to_owned(),
        _ => format!("mode {v}"),
    });
    if sony_mode == Some(0) {
        m.notes
            .push("focus: Sony Wide AF area; the recorded point is not shown".into());
        return;
    }
    let loc = [0x204A, 0x2027].into_iter().find_map(|tg| {
        let e = ifd.get(tg)?;
        let v: Option<Vec<u32>> = (0..4).map(|i| t.uint(e, i)).collect();
        v.filter(|v| v[0] > 0 && v[1] > 0 && (v[2] > 0 || v[3] > 0) && v[2] <= v[0] && v[3] <= v[1])
            .map(|v| (v, tg))
    });
    if let Some((v, tg)) = loc {
        // FocusFrameSize is width, height, valid. Without a non-zero validity flag the size
        // is not trusted: the point is still reported, but with no box around it.
        let frame = ifd.get(0x2037).and_then(|e| {
            let valid = t.uint(e, 2).is_some_and(|v| v != 0);
            valid.then_some((t.uint(e, 0)?, t.uint(e, 1)?))
        });
        if frame.is_none() {
            m.notes
                .push("focus: Sony focus frame size not marked valid; point only".into());
        }
        let (w, h) = frame.map_or((0.0, 0.0), |(a, b)| (f64::from(a), f64::from(b)));
        info.focus = Some(SensorFocus {
            cx: f64::from(v[2]),
            cy: f64::from(v[3]),
            w,
            h,
            frame_w: f64::from(v[0]),
            frame_h: f64::from(v[1]),
            in_focus: None,
            source: if tg == 0x204A {
                "Sony FocusLocation2".into()
            } else {
                "Sony FocusLocation".into()
            },
        });
    } else if ifd.get(0x2027).is_some() {
        m.notes
            .push("focus: Sony FocusLocation empty (manual focus or not recorded)".into());
    }
}

// ---------------------------------------------------------------------------------------
// Fujifilm ("FUJIFILM" + LE u32 IFD offset; offsets relative to the maker note; always LE)
// ---------------------------------------------------------------------------------------

fn fujifilm(outer: &Tiff<'_>, at: usize, m: &mut Metadata) {
    let d = outer.data.with_endian(Endian::Little);
    let Some(off) = d.u32(at + 8) else { return };
    let t = Tiff {
        data: d,
        base: at,
        magic: crate::tiff::Magic::Tiff,
        first_ifd: off,
    };
    let Some(ifd) = t.ifd(off) else { return };
    // 0x1101 SequenceNumber; 0x1103 DriveSettings low byte: 0 = single frame.
    if let Some(v) = ifd.get(0x1101).and_then(|e| t.uint(e, 0)) {
        m.burst.sequence_number = Some(v);
    }
    if let Some(v) = ifd.get(0x1103).and_then(|e| t.uint(e, 0)) {
        m.burst.continuous = Some(v & 0xFF != 0);
    }
    if m.serial.is_none() {
        m.serial = ifd.get(0x0010).and_then(|e| t.text(e));
    }
}

// ---------------------------------------------------------------------------------------
// Olympus / OM System: preview JPEG in the CameraSettings sub-IFD (0x2020)
// ---------------------------------------------------------------------------------------

fn olympus(outer: &Tiff<'_>, at: usize, raw: &[u8], info: &mut MakerInfo) {
    // New style: "OLYMPUS\0" + "II"/"MM" + 0x0003, IFD at +12, offsets relative to the note.
    // OM System: "OM SYSTEM\0\0\0" + "II" + 0x0004, IFD at +16.
    let (bom_at, ifd_at) = if raw.starts_with(b"OM SYSTEM\0") {
        (12, 16)
    } else {
        (8, 12)
    };
    let endian = match raw.get(bom_at..bom_at + 2) {
        Some(b"II") => Endian::Little,
        Some(b"MM") => Endian::Big,
        _ => return,
    };
    let t = Tiff {
        data: outer.data.with_endian(endian),
        base: at,
        magic: crate::tiff::Magic::Tiff,
        first_ifd: 0,
    };
    let Some(ifd) = t.ifd_at(at + ifd_at) else {
        return;
    };
    let Some(cs) = ifd
        .get(0x2020)
        .and_then(|e| t.uint(e, 0))
        .and_then(|off| t.ifd(off))
    else {
        return;
    };
    if cs.get(0x0100).and_then(|e| t.uint(e, 0)) == Some(0) {
        return; // PreviewImageValid = No
    }
    if let Some(r) = jpeg_range(&t, &cs, 0x0101, 0x0102) {
        info.previews
            .push((r, "Olympus CameraSettings preview", ImageKind::Jpeg));
    }
}

// ---------------------------------------------------------------------------------------
// Pentax: 0x0003 PreviewImageLength, 0x0004 PreviewImageStart
// ---------------------------------------------------------------------------------------

fn pentax(outer: &Tiff<'_>, at: usize, raw: &[u8], info: &mut MakerInfo) {
    // "AOC\0" + byte order, IFD at +6, offsets relative to the file's TIFF header.
    // "PENTAX \0" + byte order, IFD at +10, offsets relative to the maker note.
    let (bom_at, ifd_at, base) = if raw.starts_with(b"PENTAX \0") {
        (8, 10, at)
    } else {
        (4, 6, outer.base)
    };
    let endian = match raw.get(bom_at..bom_at + 2) {
        Some(b"II") => Endian::Little,
        Some(b"MM") => Endian::Big,
        _ => outer.endian(),
    };
    let t = Tiff {
        data: outer.data.with_endian(endian),
        base,
        magic: crate::tiff::Magic::Tiff,
        first_ifd: 0,
    };
    let Some(ifd) = t.ifd_at(at + ifd_at) else {
        return;
    };
    if let Some(r) = jpeg_range(&t, &ifd, 0x0004, 0x0003) {
        info.previews
            .push((r, "Pentax PreviewImage", ImageKind::Jpeg));
    }
}

// ---------------------------------------------------------------------------------------
// Minolta: 0x0081 ThumbnailImage, or 0x0088 ThumbnailOffset + 0x0089 ThumbnailLength.
// Cameras write the JPEG's first byte as 0x00 instead of 0xFF (ExifTool notes this).
// ---------------------------------------------------------------------------------------

fn minolta(t: &Tiff<'_>, ifd: &Ifd, info: &mut MakerInfo) {
    let range = ifd
        .get(0x0081)
        .and_then(|e| Some(e.value_at..e.value_at.checked_add(e.count as usize)?))
        .filter(|r| r.end <= t.data.len() && r.len() > 3)
        .or_else(|| jpeg_range(t, ifd, 0x0088, 0x0089));
    let Some(r) = range else { return };
    let kind = match t.data.slice(r.start, 3) {
        Some([0xFF, 0xD8, 0xFF]) => ImageKind::Jpeg,
        Some([_, 0xD8, 0xFF]) => ImageKind::JpegBadSoi,
        _ => return,
    };
    info.previews.push((r, "Minolta thumbnail", kind));
}

/// An absolute byte range from an (offset tag, length tag) pair, if it fits in the data.
pub fn jpeg_range(t: &Tiff<'_>, ifd: &Ifd, off_tag: u16, len_tag: u16) -> Option<Range<usize>> {
    let off = t.abs(ifd.get(off_tag).and_then(|e| t.uint(e, 0))?)?;
    let len = ifd.get(len_tag).and_then(|e| t.uint(e, 0))? as usize;
    let end = off.checked_add(len)?;
    (len > 0 && end <= t.data.len()).then_some(off..end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::Bytes;
    use crate::fixtures::{Spec, Val, tiff};

    /// Canon writes `AFInfo2` as TIFF type 3 (unsigned); a point left of and below the
    /// centre is stored as 0xFCxx and must still land in the left half, lower half.
    #[test]
    fn canon_af_positions_are_signed_in_unsigned_records() {
        let (fw, fh) = (6000i16, 4000i16);
        let mut v: Vec<i16> = vec![0, 1, 1, 1, fw, fh, fw, fh];
        v.extend([200, 200, -1500, -1000, 1, 1]); // w, h, x, y, in focus, selected
        let rec: Vec<u16> = v.into_iter().map(i16::cast_unsigned).collect();
        for endian in [Endian::Little, Endian::Big] {
            let f = tiff(
                endian,
                42,
                &[Spec::default().with(0x0026, Val::Short(rec.clone()))],
            );
            let f = &f;
            let t = Tiff::parse(Bytes::new(f, Endian::Little), 0).unwrap();
            let ifd = t.ifd(t.first_ifd).unwrap();
            let mut m = Metadata {
                model: Some("Canon EOS R5".into()),
                ..Metadata::default()
            };
            let focus = read_canon(&t, &ifd, &mut m).focus.unwrap();
            assert_eq!((focus.cx, focus.cy), (1500.0, 3000.0), "{endian:?}");
            // The same record from a PowerShot is not trusted: no focus box.
            let mut m = Metadata {
                model: Some("Canon PowerShot G7 X".into()),
                ..Metadata::default()
            };
            assert!(read_canon(&t, &ifd, &mut m).focus.is_none(), "{endian:?}");
            assert!(m.notes.iter().any(|n| n.contains("non-EOS")));
        }
    }

    /// Sony's focus frame size counts only when its validity flag is set.
    #[test]
    fn sony_frame_size_needs_its_validity_flag() {
        for (frame, want) in [
            (vec![300, 300, 1], (300.0, 300.0)),
            (vec![300, 300, 0], (0.0, 0.0)),
            (vec![300, 300], (0.0, 0.0)),
        ] {
            let f = tiff(
                Endian::Little,
                42,
                &[Spec::default()
                    .with(0x2027, Val::Short(vec![8640, 5760, 6480, 1440]))
                    .with(0x2037, Val::Short(frame.clone()))],
            );
            let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
            let ifd = t.ifd(t.first_ifd).unwrap();
            let mut m = Metadata::default();
            let mut info = MakerInfo::default();
            sony(&t, &ifd, &mut m, &mut info);
            let focus = info.focus.unwrap();
            assert_eq!((focus.cx, focus.cy), (6480.0, 1440.0), "{frame:?}");
            assert_eq!((focus.w, focus.h), want, "{frame:?}");
        }
    }

    /// Owner's rule: when unsure, no box. Auto-area modes hide the focus box on all brands.
    #[test]
    fn auto_area_modes_show_no_focus_box() {
        // Nikon AFInfo2 0400: single-point shows, Auto-area (197) does not.
        for (mode, shown, name) in [
            (193u8, true, "Single"),
            (207, true, "3D-tracking"),
            (197, false, "Auto"),
            (210, true, "mode 210"),
        ] {
            let mut b = crate::fixtures::nikon_afinfo2_0400(Endian::Big);
            b[5] = mode;
            let (mut m, mut info) = (Metadata::default(), MakerInfo::default());
            nikon_af(&b, Endian::Big, &mut m, &mut info);
            assert_eq!(info.focus.is_some(), shown, "Nikon mode {mode}");
            assert_eq!(m.af_area_mode.as_deref(), Some(name));
        }

        // Canon AFInfo2 word 1: 4 Auto, 6 Face + Tracking, 22 Whole Area AF are hidden.
        for (mode, shown) in [(2i16, true), (4, false), (6, false), (22, false)] {
            let v: Vec<i16> = vec![0, mode, 1, 1, 6000, 4000, 6000, 4000, 200, 200, 0, 0, 1, 1];
            let rec: Vec<u16> = v.into_iter().map(i16::cast_unsigned).collect();
            let f = tiff(
                Endian::Little,
                42,
                &[Spec::default().with(0x0026, Val::Short(rec))],
            );
            let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
            let ifd = t.ifd(t.first_ifd).unwrap();
            let mut m = Metadata {
                model: Some("Canon EOS R7".into()),
                ..Metadata::default()
            };
            assert_eq!(
                read_canon(&t, &ifd, &mut m).focus.is_some(),
                shown,
                "Canon mode {mode}"
            );
        }

        // Sony AFAreaModeSetting 0x201C: 0 Wide is hidden; 3 Flexible Spot is shown.
        for (mode, shown) in [(None, true), (Some(3u16), true), (Some(0), false)] {
            let mut spec = Spec::default()
                .with(0x2027, Val::Short(vec![8640, 5760, 6480, 1440]))
                .with(0x2037, Val::Short(vec![300, 300, 1]));
            if let Some(v) = mode {
                spec = spec.with(0x201C, Val::Byte(vec![u8::try_from(v).unwrap()]));
            }
            let f = tiff(Endian::Little, 42, &[spec]);
            let t = Tiff::parse(Bytes::new(&f, Endian::Little), 0).unwrap();
            let ifd = t.ifd(t.first_ifd).unwrap();
            let (mut m, mut info) = (Metadata::default(), MakerInfo::default());
            sony(&t, &ifd, &mut m, &mut info);
            assert_eq!(info.focus.is_some(), shown, "Sony mode {mode:?}");
        }
    }
}
