// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Standard EXIF: IFD0, the EXIF IFD and the GPS IFD.
//!
//! Values already set are kept, so the first (most authoritative) source wins when the same
//! file carries EXIF in more than one place (RW2 and RAF repeat it in their embedded JPEG).

use crate::model::{CaptureTime, Gps, Metadata, Orientation};
use crate::tiff::{Ifd, Tiff, tag};

/// Fills the IFD0 fields: make, model, orientation.
pub fn read_ifd0(t: &Tiff<'_>, ifd: &Ifd, m: &mut Metadata) {
    if m.make.is_none() {
        m.make = ifd.get(tag::MAKE).and_then(|e| t.text(e));
    }
    if m.model.is_none() {
        m.model = ifd.get(tag::MODEL).and_then(|e| t.text(e));
    }
    if m.orientation == Orientation::default()
        && let Some(o) = ifd.get(tag::ORIENTATION).and_then(|e| t.uint(e, 0))
    {
        m.orientation = Orientation::from_exif(o);
    }
}

/// Fills the EXIF IFD fields.
pub fn read_exif_ifd(t: &Tiff<'_>, ifd: &Ifd, m: &mut Metadata) {
    let real = |tg| ifd.get(tg).and_then(|e| t.real(e, 0));
    let text = |tg| ifd.get(tg).and_then(|e| t.text(e));
    m.shutter_s = m
        .shutter_s
        .or_else(|| real(tag::EXPOSURE_TIME).filter(|v| *v > 0.0));
    m.aperture = m
        .aperture
        .or_else(|| real(tag::F_NUMBER).filter(|v| *v > 0.0));
    m.focal_length_mm = m
        .focal_length_mm
        .or_else(|| real(tag::FOCAL_LENGTH).filter(|v| *v > 0.0));
    m.focal_length_35mm = m
        .focal_length_35mm
        .or_else(|| real(tag::FOCAL_LENGTH_35MM).filter(|v| *v > 0.0));
    m.exposure_compensation_ev = m
        .exposure_compensation_ev
        .or_else(|| real(tag::EXPOSURE_BIAS));
    if m.iso.is_none() {
        m.iso = ifd
            .get(tag::ISO)
            .and_then(|e| t.uint(e, 0))
            .filter(|&v| v > 0);
    }
    m.lens = m.lens.take().or_else(|| text(tag::LENS_MODEL));
    m.lens_make = m.lens_make.take().or_else(|| text(tag::LENS_MAKE));
    m.serial = m.serial.take().or_else(|| text(tag::BODY_SERIAL));
    if m.captured.is_none() {
        m.captured = text(tag::DATE_TIME_ORIGINAL).as_deref().and_then(|dt| {
            parse_time(
                dt,
                text(tag::SUB_SEC_TIME_ORIGINAL).as_deref(),
                text(tag::OFFSET_TIME_ORIGINAL).as_deref(),
            )
        });
    }
}

/// Fills GPS from the GPS IFD.
pub fn read_gps_ifd(t: &Tiff<'_>, ifd: &Ifd, m: &mut Metadata) {
    if m.gps.is_some() {
        return;
    }
    let dms = |tg: u16| {
        let e = ifd.get(tg)?;
        Some(
            t.real(e, 0)?
                + t.real(e, 1).unwrap_or(0.0) / 60.0
                + t.real(e, 2).unwrap_or(0.0) / 3600.0,
        )
    };
    let refc = |tg: u16| {
        ifd.get(tg)
            .and_then(|e| t.text(e))
            .and_then(|s| s.chars().next())
    };
    let (Some(lat), Some(lon)) = (dms(2), dms(4)) else {
        return;
    };
    let lat = if refc(1) == Some('S') { -lat } else { lat };
    let lon = if refc(3) == Some('W') { -lon } else { lon };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return;
    }
    let alt = ifd.get(6).and_then(|e| t.real(e, 0)).map(|a| {
        if ifd.get(5).and_then(|e| t.uint(e, 0)) == Some(1) {
            -a
        } else {
            a
        }
    });
    m.gps = Some(Gps {
        latitude: lat,
        longitude: lon,
        altitude_m: alt,
    });
}

/// Parses "YYYY:MM:DD HH:MM:SS" plus optional sub-second digits and "+HH:MM" offset.
pub fn parse_time(dt: &str, subsec: Option<&str>, offset: Option<&str>) -> Option<CaptureTime> {
    let b = dt.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let s = dt.get(r)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())
            .flatten()
    };
    let year = u16::try_from(num(0..4)?).ok()?;
    let month = u8::try_from(num(5..7)?).ok()?;
    let day = u8::try_from(num(8..10)?).ok()?;
    let hour = u8::try_from(num(11..13)?).ok()?;
    let minute = u8::try_from(num(14..16)?).ok()?;
    let second = u8::try_from(num(17..19)?).ok()?;
    if year == 0
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let nanos = subsec
        .map(|s| {
            s.trim()
                .bytes()
                .take_while(u8::is_ascii_digit)
                .take(9)
                .collect::<Vec<u8>>()
        })
        .filter(|d| !d.is_empty())
        .map_or(0, |d| {
            let mut v = 0u32;
            for (i, c) in d.iter().chain(std::iter::repeat(&b'0')).take(9).enumerate() {
                let _ = i;
                v = v * 10 + u32::from(c - b'0');
            }
            v
        });
    let utc_offset_minutes = offset.and_then(|o| {
        let o = o.trim();
        let sign = match o.as_bytes().first()? {
            b'+' => 1i16,
            b'-' => -1,
            _ => return None,
        };
        let h: i16 = o.get(1..3)?.parse().ok()?;
        let mm: i16 = o.get(4..6)?.parse().ok()?;
        (h <= 14 && mm < 60).then_some(sign * (h * 60 + mm))
    });
    Some(CaptureTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        nanos,
        utc_offset_minutes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_with_subsec_and_offset() {
        let t = parse_time("2024:05:01 06:12:33", Some("456"), Some("+05:30")).unwrap();
        assert_eq!(t.nanos, 456_000_000);
        assert_eq!(t.utc_offset_minutes, Some(330));
        assert_eq!(t.to_string(), "2024-05-01T06:12:33.456+05:30");
        let t = parse_time("2024:05:01 06:12:33", Some(" 07 "), Some("-01:00")).unwrap();
        assert_eq!(t.nanos, 70_000_000);
        assert_eq!(t.to_string(), "2024-05-01T06:12:33.07-01:00");
    }

    #[test]
    fn bad_times_are_none() {
        assert!(parse_time("0000:00:00 00:00:00", None, None).is_none());
        assert!(parse_time("2024:13:01 00:00:00", None, None).is_none());
        assert!(parse_time("2024:05:01", None, None).is_none());
        assert!(parse_time("2024:05:01 06:1x:33", None, None).is_none());
        assert!(parse_time("２０２４:05:01 06:12:33", None, None).is_none());
    }
}
