// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! From the independent audit of Part 5: a photo whose measurement failed once is measured
//! again when the folder is opened again.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::many_single_char_names
)]

mod common;

use std::time::{Duration, Instant};

use common::{harness, make_folder, wait_ready};

#[test]
fn a_failed_measurement_is_retried_when_the_folder_is_opened_again() {
    let f = make_folder(6);
    let settings = tempfile::tempdir().unwrap();
    {
        let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
        wait_ready(&mut h);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(30) {
            h.step();
            let v = h.state().viewer.as_ref().unwrap();
            if (0..v.lib.photos.len())
                .all(|i| v.analysis.place(i).is_some_and(|p| p.rank.is_some()))
            {
                break;
            }
        }
        h.state_mut().finish();
    }
    // One photo's measurement failed (a slow card, a read error): saved as null.
    let dir = settings.path().join("analysis");
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut j: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let first = j["measured"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    j["measured"][&first] = serde_json::Value::Null;
    std::fs::write(&file, serde_json::to_vec(&j).unwrap()).unwrap();

    // Opened again: the file reads fine now, so it should be measured.
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let t = Instant::now();
    let mut done = false;
    while t.elapsed() < Duration::from_secs(20) {
        h.step();
        let v = h.state().viewer.as_ref().unwrap();
        if (0..v.lib.photos.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.rank.is_some())) {
            done = true;
            break;
        }
    }
    assert!(
        done,
        "{first}: never measured again after one failure (cached as null)"
    );
}
