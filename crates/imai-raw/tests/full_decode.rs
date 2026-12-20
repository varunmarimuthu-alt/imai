// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The optional full decode refuses what it cannot do, cleanly (feature `full-decode`).

#![cfg(feature = "full-decode")]
#![allow(clippy::unwrap_used)]

use imai_raw::{RawError, RawFile, fixtures};

fn open(bytes: &[u8], name: &str) -> (tempfile::TempDir, RawFile) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join(name);
    std::fs::write(&p, bytes).unwrap();
    let f = RawFile::open(&p).unwrap();
    (dir, f)
}

#[test]
fn nikon_he_star_is_refused_with_a_reason() {
    let (_d, f) = open(&fixtures::nef(1, 14), "he.nef");
    match f.raw_histogram() {
        Err(RawError::Unsupported(why)) => assert!(why.contains("High Efficiency*"), "{why}"),
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

#[test]
fn jpegs_have_no_raw_data() {
    let (_d, f) = open(&fixtures::nikon_jpeg(false), "a.jpg");
    assert!(matches!(f.raw_histogram(), Err(RawError::Unsupported(_))));
}

#[test]
fn synthetic_files_without_sensor_data_fail_without_panicking() {
    for (_, name, bytes) in fixtures::all() {
        let (_d, f) = open(&bytes, name);
        // The fixtures carry no sensor data: any outcome but a panic is fine.
        let _ = f.raw_histogram();
    }
}

#[test]
fn files_without_an_embedded_preview_fall_back_to_rawler() {
    // A DNG whose only image is the raw strip: the fast path finds no preview, so
    // decode_preview asks rawler. The fixture has no real sensor data, so rawler fails, but
    // the failure must come from rawler (not "no preview"), and must not panic.
    let mut bytes = fixtures::dng(1);
    // Turn the IFD0 preview strip into garbage so it is not displayable.
    let i = imai_raw::inspect(&bytes).unwrap();
    let p = i.preview.unwrap();
    bytes[p.range.start] = 0;
    let (_d, f) = open(&bytes, "nopreview.dng");
    assert!(f.inspection().preview.is_none());
    let r = f.decode_preview(Some((64, 64)));
    assert!(
        !matches!(r, Err(RawError::NoPreview)),
        "fallback not used: {r:?}"
    );
}

#[test]
fn unknown_containers_are_offered_to_rawler_then_refused() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.raw");
    std::fs::write(&p, b"not a raw file at all").unwrap();
    assert!(matches!(
        RawFile::open(&p),
        Err(RawError::NotRecognised | RawError::Decode(_))
    ));
}

/// Only files with a RAW extension reach rawler; a video or other file is skipped as
/// "not recognised" without being decoded.
#[test]
fn non_raw_files_skip_rawler() {
    let dir = tempfile::tempdir().unwrap();
    let junk = vec![0x42u8; 64 * 1024];
    for name in ["clip.mp4", "clip.MOV", "notes.xmp", "noext"] {
        let p = dir.path().join(name);
        std::fs::write(&p, &junk).unwrap();
        assert!(
            matches!(RawFile::open(&p), Err(RawError::NotRecognised)),
            "{name}"
        );
    }
    assert!(imai_raw::has_raw_extension(std::path::Path::new("a.KDC")));
    assert!(!imai_raw::has_raw_extension(std::path::Path::new("a.mp4")));
}

/// HE* raw data cannot be decoded: the histogram comes from the embedded JPEG and says why.
#[test]
fn histogram_falls_back_to_the_embedded_jpeg_for_he_star() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("he.nef");
    std::fs::write(&p, fixtures::nef(1, 14)).unwrap();
    let h = RawFile::open(&p).unwrap().histogram().unwrap();
    match &h.source {
        imai_raw::HistogramSource::EmbeddedJpeg { reason } => {
            assert!(reason.contains("High Efficiency*"), "{reason}");
        }
        imai_raw::HistogramSource::Raw => panic!("HE* must not be decoded"),
    }
    assert_eq!(h.red.len(), 256);
    assert!(h.red.iter().sum::<u64>() > 0);
}
