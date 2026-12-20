// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every container, from synthetic fixtures: format detection, previews, metadata, focus
//! mapping under every orientation, and robustness against truncated and corrupted files.

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use imai_raw::fixtures::{self, expect};
use imai_raw::{Format, Orientation, RawFile, inspect};

fn close(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 1e-6)
}

#[test]
fn every_container_yields_format_preview_and_metadata() {
    for (format, name, bytes) in fixtures::all() {
        let i = inspect(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(i.format, format, "{name}");
        let p = i
            .preview
            .as_ref()
            .unwrap_or_else(|| panic!("{name}: no preview"));
        assert_eq!(
            (p.width, p.height),
            expect::PREVIEW,
            "{name}: preview {}",
            p.source
        );
        let m = &i.metadata;
        assert!(m.make.is_some() && m.model.is_some(), "{name}: camera");
        assert_eq!(m.iso, Some(expect::ISO), "{name}: iso");
        assert!(
            close(m.shutter_s, 1.0 / 2000.0),
            "{name}: shutter {:?}",
            m.shutter_s
        );
        assert!(close(m.aperture, 5.6), "{name}: aperture");
        assert!(close(m.focal_length_mm, 600.0), "{name}: focal length");
        assert!(close(m.exposure_compensation_ev, -0.7), "{name}: ev");
        let t = m
            .captured
            .unwrap_or_else(|| panic!("{name}: no capture time"));
        assert_eq!(t.to_string(), "2026-03-14T06:41:07.25+05:30", "{name}");
    }
}

#[test]
fn thumbnails_are_found_where_cameras_put_them() {
    for (_, name, bytes) in fixtures::all() {
        let i = inspect(&bytes).unwrap();
        // Fixtures without a separate small JPEG: DNG, RW2 (the RW2 JPEG is the only one).
        let expected = !matches!(i.format, Format::Dng | Format::Rw2);
        assert_eq!(
            i.thumbnail.is_some(),
            expected,
            "{name}: thumbnail {:?}",
            i.thumbnail
        );
        if let Some(t) = &i.thumbnail {
            assert!(
                t.width.max(t.height) >= 120 && t.pixels() < i.preview.as_ref().unwrap().pixels(),
                "{name}"
            );
        }
    }
}

#[test]
fn gps_and_lens_where_recorded() {
    let i = inspect(&fixtures::nef(1, 3)).unwrap();
    let g = i.metadata.gps.unwrap();
    assert!((g.latitude - (10.0 + 19.0 / 60.0 + 12.0 / 3600.0)).abs() < 1e-9);
    assert!((g.longitude - (76.0 + 57.0 / 60.0)).abs() < 1e-9);
    assert_eq!(g.altitude_m, Some(1100.0));
    assert_eq!(i.metadata.lens.as_deref(), Some(expect::LENS));
    assert!(inspect(&fixtures::cr3(1)).unwrap().metadata.gps.is_some());
}

#[test]
fn burst_hints() {
    let n = inspect(&fixtures::nef(1, 3)).unwrap().metadata.burst;
    assert_eq!(
        (n.continuous, n.shutter_count, n.pre_release_capture),
        (Some(true), Some(123_456), Some(false))
    );
    let s = inspect(&fixtures::arw(1)).unwrap().metadata.burst;
    assert_eq!((s.continuous, s.sequence_number), (Some(true), Some(3)));
    let c = inspect(&fixtures::cr2(1)).unwrap().metadata.burst;
    assert_eq!(c.continuous, Some(true));
    let f = inspect(&fixtures::raf(1)).unwrap().metadata.burst;
    assert_eq!((f.continuous, f.sequence_number), (Some(true), Some(4)));
}

#[test]
fn nikon_pre_release_flag_in_standalone_jpeg() {
    let on = inspect(&fixtures::nikon_jpeg(true)).unwrap();
    assert_eq!(on.format, Format::Jpeg);
    assert_eq!(on.metadata.burst.pre_release_capture, Some(true));
    assert!(on.metadata.focus.is_some(), "JPEG maker note focus");
    assert!(on.thumbnail.is_some(), "EXIF thumbnail");
    let off = inspect(&fixtures::nikon_jpeg(false)).unwrap();
    assert_eq!(off.metadata.burst.pre_release_capture, Some(false));
    // A JPEG with no maker note says nothing, rather than "no".
    let plain = inspect(&fixtures::jpeg(64, 48)).unwrap();
    assert_eq!(plain.metadata.burst.pre_release_capture, None);
}

/// Where the focus centre must land in the upright image for each orientation, when the
/// sensor-frame centre is (0.75, 0.25).
fn expected_upright(o: u16) -> (f64, f64) {
    let (u, v) = expect::FOCUS;
    Orientation::from_exif(u32::from(o)).map_unit(u, v)
}

#[test]
fn focus_points_map_into_the_upright_preview() {
    type Builder = fn(u16) -> Vec<u8>;
    let cases: [(&str, Builder); 4] = [
        ("Nikon AFInfo2 0400", |o| fixtures::nef(o, 3)),
        ("Canon AFInfo2", fixtures::cr2),
        ("Canon AFInfo2", fixtures::cr3),
        ("Sony FocusLocation", fixtures::arw),
    ];
    for (source, build) in cases {
        for o in 1..=8u16 {
            let i = inspect(&build(o)).unwrap();
            let f = i
                .metadata
                .focus
                .clone()
                .unwrap_or_else(|| panic!("{source} o={o}: {:?}", i.metadata.notes));
            assert_eq!(f.source, source);
            let (ex, ey) = expected_upright(o);
            assert!(
                (f.x - ex).abs() < 1e-3 && (f.y - ey).abs() < 1e-3,
                "{source} o={o}: got ({}, {}) want ({ex}, {ey})",
                f.x,
                f.y
            );
            let px = i.focus_in_preview_px.unwrap();
            let (w, h) = i
                .preview
                .as_ref()
                .unwrap()
                .upright_size(Orientation::from_exif(u32::from(o)));
            assert!(
                (px[0] - ex * f64::from(w)).abs() < 1.0 && (px[1] - ey * f64::from(h)).abs() < 1.0
            );
        }
    }
}

#[test]
fn nikon_focus_area_size_and_result() {
    let f = inspect(&fixtures::nef(1, 3))
        .unwrap()
        .metadata
        .focus
        .unwrap();
    assert!((f.width - 400.0 / 8256.0).abs() < 1e-9 && (f.height - 400.0 / 5504.0).abs() < 1e-9);
    assert_eq!(f.in_focus, Some(true));
    // Rotated 90°: width and height trade places.
    let r = inspect(&fixtures::nef(6, 3))
        .unwrap()
        .metadata
        .focus
        .unwrap();
    assert!((r.width - 400.0 / 5504.0).abs() < 1e-9);
}

/// Real Z 8 files keep `NEFCompression` only in tag 0x0051 (`fixtures::nef` writes it there);
/// DSLRs use tag 0x0093 (`fixtures::big_nef`). Both must be read.
#[test]
fn nikon_he_star_is_recognised() {
    let i = inspect(&fixtures::big_nef()).unwrap();
    assert_eq!(i.metadata.raw_compression.as_deref(), Some("Lossless"));
    let i = inspect(&fixtures::nef(1, 14)).unwrap();
    assert_eq!(
        i.metadata.raw_compression.as_deref(),
        Some("High Efficiency*")
    );
    assert!(i.preview.is_some());
}

#[test]
fn dng_lossless_raw_strip_is_not_a_preview() {
    let i = inspect(&fixtures::dng(1)).unwrap();
    assert_eq!(i.images.len(), 1, "{:?}", i.images);
}

#[test]
fn decoded_previews_are_upright_and_fitted() {
    let dir = tempfile::tempdir().unwrap();
    for o in [1u16, 3, 6, 8] {
        let p = dir.path().join(format!("o{o}.nef"));
        std::fs::write(&p, fixtures::nef(o, 3)).unwrap();
        let f = RawFile::open(&p).unwrap();
        let full = f.decode_preview(None).unwrap();
        let want = if o >= 5 { (424, 640) } else { (640, 424) };
        assert_eq!((full.width, full.height), want, "o={o}");
        let small = f.decode_preview(Some((200, 200))).unwrap();
        assert!(
            small.width <= 200 && small.height <= 200 && small.width.max(small.height) >= 190,
            "o={o} {small:?}"
        );
        let thumb = f.decode_thumbnail((100, 100)).unwrap();
        assert!(thumb.width <= 100 && thumb.height <= 100);
    }
}

#[test]
fn orientation_marker_lands_where_expected() {
    // A white mark at stored (0.75, 0.25); after decoding with orientation 6 it must sit at
    // the upright position the focus mapping predicts.
    let jpeg = fixtures::jpeg_marked(640, 424, Some((480, 106)));
    let img = imai_raw::decode::decode_jpeg(&jpeg, Orientation::from_exif(6), None).unwrap();
    let (ex, ey) = expected_upright(6);
    let (cx, cy) = (ex * f64::from(img.width), ey * f64::from(img.height));
    let at = |x: f64, y: f64| {
        let (x, y) = (x as usize, y as usize);
        img.pixels[(y * img.width as usize + x) * 3]
    };
    assert!(at(cx, cy) > 240, "mark not at ({cx}, {cy})");
}

#[test]
fn truncated_files_never_panic() {
    for (_, name, bytes) in fixtures::all().into_iter().chain(fixtures::extra()) {
        let step = (bytes.len() / 300).max(1);
        for len in (0..bytes.len()).step_by(step) {
            let _ = inspect(&bytes[..len]);
        }
        let _ = name;
    }
}

#[test]
fn corrupted_files_never_panic() {
    // Deterministic pseudo-random byte flips across every fixture.
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (_, _, bytes) in fixtures::all().into_iter().chain(fixtures::extra()) {
        for round in 0..300 {
            let mut b = bytes.clone();
            for _ in 0..8 {
                let i = usize::try_from(next() % b.len() as u64).unwrap();
                b[i] = u8::try_from(next() & 0xFF).unwrap();
            }
            if let Ok(i) = inspect(&b) {
                // Whatever was found must lie inside the file.
                for j in &i.images {
                    assert!(j.range.end <= b.len());
                }
                // Decoding is slow in debug builds; try every tenth corrupted file.
                if let Some(p) = i.preview.as_ref().filter(|_| round % 10 == 0) {
                    let _ = imai_raw::decode::decode_jpeg(
                        &b[p.range.clone()],
                        i.metadata.orientation,
                        Some((64, 64)),
                    );
                }
            }
        }
    }
}

#[test]
fn unknown_bytes_are_not_recognised() {
    assert!(matches!(
        inspect(b""),
        Err(imai_raw::RawError::NotRecognised)
    ));
    assert!(matches!(
        inspect(b"PK\x03\x04 zip"),
        Err(imai_raw::RawError::NotRecognised)
    ));
}

#[test]
fn every_further_format_yields_a_preview_and_its_camera() {
    for (format, name, bytes) in fixtures::extra() {
        let i = inspect(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(i.format, format, "{name}");
        let p = i
            .preview
            .as_ref()
            .unwrap_or_else(|| panic!("{name}: no preview {:?}", i.metadata.notes));
        let want = if format == Format::Kdc {
            (320, 212)
        } else {
            expect::PREVIEW
        };
        assert_eq!((p.width, p.height), want, "{name}: {}", p.source);
        assert!(
            i.metadata.make.is_some() && i.metadata.model.is_some(),
            "{name}: camera"
        );
        // Every one decodes.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let img = RawFile::open(&path)
            .unwrap()
            .decode_thumbnail((128, 128))
            .unwrap();
        assert!(
            img.width <= 128 && img.height <= 128 && img.width.max(img.height) >= 120,
            "{name}: {img:?}"
        );
    }
}

#[test]
fn further_formats_carry_their_own_metadata() {
    let c = inspect(&fixtures::crw(90)).unwrap();
    assert_eq!(c.metadata.model.as_deref(), Some("Canon EOS 300D DIGITAL"));
    assert_eq!(
        c.metadata.captured.unwrap().to_string(),
        "2026-03-14T06:41:07"
    );
    assert_eq!(c.metadata.orientation, Orientation::from_exif(6));
    let x = inspect(&fixtures::x3f()).unwrap();
    assert_eq!(x.metadata.model.as_deref(), Some("SIGMA DP2 Merrill"));
    assert_eq!(x.metadata.iso, Some(800));
    assert!(close(x.metadata.aperture, 5.6) && close(x.metadata.focal_length_mm, 30.0));
    let m = inspect(&fixtures::mrw()).unwrap();
    assert_eq!(m.metadata.iso, Some(expect::ISO));
    assert_eq!(m.preview.unwrap().kind, imai_raw::ImageKind::JpegBadSoi);
    let k = inspect(&fixtures::rgb_only(320, 212)).unwrap();
    assert_eq!(k.preview.unwrap().kind, imai_raw::ImageKind::Rgb8);
    assert_eq!(
        inspect(&fixtures::tiff_family("NIKON", "COOLPIX P7800", 1))
            .unwrap()
            .metadata
            .iso,
        Some(expect::ISO)
    );
}

/// Copying a file into memory (removable cards) reads exactly what mapping it does.
#[test]
fn copied_and_mapped_reads_agree() {
    use imai_raw::ReadMode;
    let dir = tempfile::tempdir().unwrap();
    for (_, name, bytes) in fixtures::all() {
        let p = dir.path().join(name);
        std::fs::write(&p, &bytes).unwrap();
        let mapped = RawFile::open_with(&p, ReadMode::Mapped).unwrap();
        let copied = RawFile::open_with(&p, ReadMode::Copied).unwrap();
        assert!(!mapped.is_copied() && copied.is_copied(), "{name}");
        assert_eq!(mapped.preview_bytes(), copied.preview_bytes(), "{name}");
        assert_eq!(
            format!("{:?}", mapped.metadata()),
            format!("{:?}", copied.metadata()),
            "{name}"
        );
    }
}

/// Every fixture gives a histogram: raw where it decodes, else from its embedded JPEG.
#[test]
fn every_fixture_has_a_histogram() {
    let dir = tempfile::tempdir().unwrap();
    for (_, name, bytes) in fixtures::all() {
        let p = dir.path().join(name);
        std::fs::write(&p, &bytes).unwrap();
        let h = RawFile::open(&p).unwrap().histogram();
        let h = h.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(h.green.iter().sum::<u64>() > 0, "{name}");
    }
}
