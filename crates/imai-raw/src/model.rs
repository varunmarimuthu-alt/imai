// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The public description of a file: format, previews and metadata.

use std::fmt;
use std::ops::Range;

use serde::Serialize;

/// The container type, decided from the file's bytes (never its extension).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Format {
    /// Nikon NEF (including HE/HE*).
    Nef,
    /// Canon CR2.
    Cr2,
    /// Canon CR3.
    Cr3,
    /// Sony ARW.
    Arw,
    /// Fujifilm RAF.
    Raf,
    /// Adobe DNG.
    Dng,
    /// OM System / Olympus ORF.
    Orf,
    /// Panasonic RW2.
    Rw2,
    /// Pentax / Ricoh PEF.
    Pef,
    /// A standalone JPEG.
    Jpeg,
    /// Nikon NRW (Coolpix).
    Nrw,
    /// Canon CRW (CIFF, before 2004).
    Crw,
    /// Samsung SRW.
    Srw,
    /// Leica RWL (Panasonic-style).
    Rwl,
    /// Phase One IIQ.
    Iiq,
    /// Leaf MOS.
    Mos,
    /// Mamiya MEF.
    Mef,
    /// Hasselblad 3FR / FFF.
    Fff,
    /// Epson ERF.
    Erf,
    /// Kodak DCR / KDC.
    Kdc,
    /// Minolta MRW.
    Mrw,
    /// Sigma X3F.
    X3f,
    /// Another TIFF-based raw; previews and EXIF are still read.
    OtherTiff,
    /// A raw format only the optional rawler decoder recognises (feature `full-decode`).
    OtherRaw,
}

/// How an embedded preview image is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageKind {
    /// A JPEG stream.
    Jpeg,
    /// A JPEG whose first byte the camera wrote wrongly (Minolta MRW thumbnails start
    /// `00 D8 FF` instead of `FF D8 FF`); it is corrected in a copy before decoding.
    JpegBadSoi,
    /// Uncompressed 8-bit RGB, rows top to bottom (older raws' only preview).
    Rgb8,
}

/// An embedded preview image: where it is, how it is stored and how big it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbeddedImage {
    /// Byte range in the file.
    pub range: Range<usize>,
    /// Storage.
    pub kind: ImageKind,
    /// Stored width (before orientation).
    pub width: u32,
    /// Stored height (before orientation).
    pub height: u32,
    /// Where it was found, for diagnostics (e.g. `"SubIFD0 JPEGInterchangeFormat"`).
    pub source: &'static str,
}

impl EmbeddedImage {
    /// Width × height.
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Size after applying `orientation`.
    pub fn upright_size(&self, orientation: Orientation) -> (u32, u32) {
        if orientation.swaps_axes() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

/// EXIF orientation (1–8). 1 is upright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct Orientation(u8);

impl Orientation {
    /// Upright.
    pub const NORMAL: Self = Self(1);

    /// From the EXIF value; anything outside 1–8 is treated as upright.
    pub fn from_exif(v: u32) -> Self {
        match u8::try_from(v) {
            Ok(v @ 1..=8) => Self(v),
            _ => Self::NORMAL,
        }
    }

    /// The EXIF value.
    pub fn value(self) -> u8 {
        if self.0 == 0 { 1 } else { self.0 }
    }

    /// True for 5–8, where width and height trade places.
    pub fn swaps_axes(self) -> bool {
        self.value() >= 5
    }

    /// Maps a point given as fractions (0–1) of the stored image into fractions of the
    /// upright image.
    pub fn map_unit(self, u: f64, v: f64) -> (f64, f64) {
        match self.value() {
            2 => (1.0 - u, v),
            3 => (1.0 - u, 1.0 - v),
            4 => (u, 1.0 - v),
            5 => (v, u),
            6 => (1.0 - v, u),
            7 => (1.0 - v, 1.0 - u),
            8 => (v, 1.0 - u),
            _ => (u, v),
        }
    }
}

/// When the shutter fired, as the camera recorded it (local time, plus the UTC offset when
/// the camera wrote one). Serialised with its fields plus `text`, the ISO 8601 form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CaptureTime {
    /// Year.
    pub year: u16,
    /// Month 1–12.
    pub month: u8,
    /// Day 1–31.
    pub day: u8,
    /// Hour 0–23.
    pub hour: u8,
    /// Minute 0–59.
    pub minute: u8,
    /// Second 0–60.
    pub second: u8,
    /// Fraction of the second in nanoseconds (from `SubSecTimeOriginal`).
    pub nanos: u32,
    /// UTC offset in minutes (from `OffsetTimeOriginal`), if recorded.
    pub utc_offset_minutes: Option<i16>,
}

impl Serialize for CaptureTime {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut st = s.serialize_struct("CaptureTime", 9)?;
        st.serialize_field("text", &self.to_string())?;
        st.serialize_field("year", &self.year)?;
        st.serialize_field("month", &self.month)?;
        st.serialize_field("day", &self.day)?;
        st.serialize_field("hour", &self.hour)?;
        st.serialize_field("minute", &self.minute)?;
        st.serialize_field("second", &self.second)?;
        st.serialize_field("nanos", &self.nanos)?;
        st.serialize_field("utc_offset_minutes", &self.utc_offset_minutes)?;
        st.end()
    }
}

impl fmt::Display for CaptureTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )?;
        if self.nanos > 0 {
            let s = format!("{:09}", self.nanos);
            write!(f, ".{}", s.trim_end_matches('0'))?;
        }
        if let Some(m) = self.utc_offset_minutes {
            let sign = if m < 0 { '-' } else { '+' };
            let m = m.unsigned_abs();
            write!(f, "{sign}{:02}:{:02}", m / 60, m % 60)?;
        }
        Ok(())
    }
}

/// GPS position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Gps {
    /// Degrees, north positive.
    pub latitude: f64,
    /// Degrees, east positive.
    pub longitude: f64,
    /// Metres above sea level, if recorded.
    pub altitude_m: Option<f64>,
}

/// Hints for grouping bursts. All optional: each camera records a different subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct BurstHints {
    /// The camera was in a continuous (burst) drive mode.
    pub continuous: Option<bool>,
    /// Position within the burst (Sony `SequenceNumber`, Fujifilm `SequenceNumber`).
    pub sequence_number: Option<u32>,
    /// Shutter actuations so far (Nikon `ShutterCount`).
    pub shutter_count: Option<u32>,
    /// Images taken so far (Nikon `ImageCount`).
    pub image_count: Option<u32>,
    /// Shot in pre-release capture mode (Nikon `ShootingMode` bit 11). `None` means the file
    /// does not say, not "no". See the PR / docs for per-camera reliability.
    pub pre_release_capture: Option<bool>,
}

/// The focus point or area, in the upright preview.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FocusArea {
    /// Centre, as a fraction (0–1) of the upright image width.
    pub x: f64,
    /// Centre, as a fraction (0–1) of the upright image height.
    pub y: f64,
    /// Width as a fraction of the upright width (0 if only a point is known).
    pub width: f64,
    /// Height as a fraction of the upright height (0 if only a point is known).
    pub height: f64,
    /// Whether the camera reported focus as achieved, when it says.
    pub in_focus: Option<bool>,
    /// Which record it came from (e.g. `"Nikon AFInfo2 0400"`).
    pub source: String,
}

impl FocusArea {
    /// The area in pixels of an upright image `w` × `h`: (centre x, centre y, width, height).
    pub fn to_pixels(&self, w: u32, h: u32) -> (f64, f64, f64, f64) {
        let (w, h) = (f64::from(w), f64::from(h));
        (self.x * w, self.y * h, self.width * w, self.height * h)
    }
}

/// Everything read from a file's metadata. Missing values are `None`; nothing is guessed.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Metadata {
    /// Camera maker as written (e.g. "NIKON CORPORATION").
    pub make: Option<String>,
    /// Camera model (e.g. "NIKON Z 8").
    pub model: Option<String>,
    /// Camera serial number.
    pub serial: Option<String>,
    /// Lens model.
    pub lens: Option<String>,
    /// Lens maker.
    pub lens_make: Option<String>,
    /// Focal length in mm.
    pub focal_length_mm: Option<f64>,
    /// 35 mm-equivalent focal length.
    pub focal_length_35mm: Option<f64>,
    /// f-number.
    pub aperture: Option<f64>,
    /// Exposure time in seconds.
    pub shutter_s: Option<f64>,
    /// ISO sensitivity.
    pub iso: Option<u32>,
    /// Exposure compensation in EV.
    pub exposure_compensation_ev: Option<f64>,
    /// Capture time with sub-seconds.
    pub captured: Option<CaptureTime>,
    /// Orientation (1 = upright).
    pub orientation: Orientation,
    /// GPS position.
    pub gps: Option<Gps>,
    /// Burst and sequence hints.
    pub burst: BurstHints,
    /// Focus point/area in the upright preview.
    pub focus: Option<FocusArea>,
    /// Raw compression as the maker names it (e.g. Nikon "High Efficiency*").
    pub raw_compression: Option<String>,
    /// AF-area mode as the maker names it (e.g. "Single", "3D-tracking", "Auto"), for the
    /// session scorecard. Unknown codes read "mode N".
    pub af_area_mode: Option<String>,
    /// Why some value could not be given (e.g. "focus: Nikon AF points without coordinates").
    pub notes: Vec<String>,
}

impl CaptureTime {
    /// From seconds since 1970-01-01 as the camera's local time (CRW, X3F), with no UTC offset.
    pub fn from_unix_local(secs: i64) -> Option<Self> {
        if !(0..=4_102_444_800).contains(&secs) {
            return None; // before 1970 or after 2100: not a real capture time
        }
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        // Civil-from-days (Howard Hinnant's algorithm, public domain).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Some(Self {
            year: u16::try_from(year).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(day).ok()?,
            hour: u8::try_from(rem / 3600).ok()?,
            minute: u8::try_from(rem % 3600 / 60).ok()?,
            second: u8::try_from(rem % 60).ok()?,
            nanos: 0,
            utc_offset_minutes: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_time_to_civil() {
        assert_eq!(
            CaptureTime::from_unix_local(0).unwrap().to_string(),
            "1970-01-01T00:00:00"
        );
        assert_eq!(
            CaptureTime::from_unix_local(951_782_400)
                .unwrap()
                .to_string(),
            "2000-02-29T00:00:00"
        );
        assert_eq!(
            CaptureTime::from_unix_local(1_773_470_467)
                .unwrap()
                .to_string(),
            "2026-03-14T06:41:07"
        );
        assert!(CaptureTime::from_unix_local(-1).is_none());
    }
}
