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
