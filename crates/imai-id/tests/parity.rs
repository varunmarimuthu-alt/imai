// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Numeric parity with Imai 1.x's Python engine for birds, on real models and photos.
//!
//! Needs the model pack and a reference file made by `tools/id_parity_reference.py`, so it is
//! ignored by default. CI (models workflow) runs it as:
//! `IMAI_ID_PACK=<pack> IMAI_ID_REFERENCE=<reference.json> cargo test -p imai-id --features onnx
//! --test parity -- --ignored` (with `ORT_DYLIB_PATH` naming ONNX Runtime).

#![cfg(feature = "onnx")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // tests

use std::collections::BTreeMap;
use std::path::PathBuf;

use imai_id::engine::{Engine, EngineConfig, Status, Subject};
use imai_id::onnx::{Device, OnnxLoader};
use imai_id::pack::{Group, Pack};

#[test]
#[ignore = "needs the model pack and Python reference answers (CI models workflow)"]
fn birds_match_the_python_engine_within_one_percent() {
    let pack = PathBuf::from(std::env::var("IMAI_ID_PACK").expect("IMAI_ID_PACK"));
    let reference =
        std::fs::read_to_string(std::env::var("IMAI_ID_REFERENCE").expect("IMAI_ID_REFERENCE"))
            .unwrap();
    let reference: serde_json::Value = serde_json::from_str(&reference).unwrap();
    let pack = Pack::open(&pack, true, None).unwrap();
    let loader = OnnxLoader {
        device: Device::Cpu,
        threads: 0,
    };
    let mut eng = Engine::load(&pack, &loader, EngineConfig::default()).unwrap();
    let rows = reference.as_array().unwrap();
    assert!(rows.len() >= 4, "the four Wikimedia test photos");
    let mut worst = 0.0f64;
    for r in rows {
        let path = PathBuf::from(r["path"].as_str().unwrap());
        let photo = imai_id::photo::load(&path).unwrap();
        let got = eng
            .identify(&photo.pixels, photo.focus, &BTreeMap::new())
            .unwrap();
        let want: Vec<(&str, f64)> = r["guesses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                (
                    g["common"].as_str().unwrap(),
                    g["probability"].as_f64().unwrap(),
                )
            })
            .collect();
        let name = path.file_name().unwrap().to_string_lossy();
        if want.is_empty() {
            assert_eq!(got.status, Status::NoAnimal, "{name}: Python found no bird");
            continue;
        }
        assert_eq!(
            got.subject,
            Subject::Species(Group::Birds),
            "{name}: routed to {:?}",
            got.route
        );
        for (i, (common, p)) in want.iter().enumerate() {
            let g = &got.guesses[i];
            println!(
                "{name} #{}: Rust {} {:.5}, Python {common} {p:.5}",
                i + 1,
                g.species.common,
                g.probability
            );
            // Same order, except where Python's own neighbours are within 1% (a near tie).
            let tie = want
                .iter()
                .enumerate()
                .any(|(j, w)| j != i && (w.1 - p).abs() <= 0.01 && w.0 == g.species.common);
            assert!(
                g.species.common == *common || tie,
                "{name}: guess {} differs",
                i + 1
            );
            let same = got.guesses.iter().find(|x| x.species.common == *common);
            if let Some(x) = same {
                let d = (f64::from(x.probability) - p).abs();
                worst = worst.max(d);
                assert!(d <= 0.01, "{name}: {common} differs by {d:.5}");
            } else {
                assert!(
                    *p <= 0.01,
                    "{name}: {common} ({p:.4}) is missing from Rust's top 3"
                );
            }
        }
        let (rb, pb) = (got.bbox.unwrap(), &r["box"]);
        for (k, v) in [rb.0, rb.1, rb.2, rb.3].iter().enumerate() {
            assert!(
                (v - pb[k].as_f64().unwrap()).abs() < 1.0,
                "{name}: box differs"
            );
        }
    }
    println!("largest difference in probability: {worst:.6}");
}
