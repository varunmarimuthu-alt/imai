// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A pack v3 on disk: groups ready, off, missing and damaged; the engine loads what is ready.

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::format_collect,
    clippy::format_push_string
)] // tests

use std::path::Path;

use imai_id::engine::{Engine, EngineConfig, ModelLoader};
use imai_id::model::{FnModel, Model, Tensor};
use imai_id::pack::{Group, GroupState, Pack, Problem};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn npy(rows: usize, cols: usize) -> Vec<u8> {
    let mut h = format!("{{'descr': '<f4', 'fortran_order': False, 'shape': ({rows}, {cols}), }}");
    while (10 + h.len() + 1) % 64 != 0 {
        h.push(' ');
    }
    h.push('\n');
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    out.extend_from_slice(&u16::try_from(h.len()).unwrap().to_le_bytes());
    out.extend_from_slice(h.as_bytes());
    for i in 0..rows * cols {
        out.extend_from_slice(&(if i % (cols + 1) == 0 { 1.0f32 } else { 0.0 }).to_le_bytes());
    }
    out
}

fn put(dir: &Path, name: &str, bytes: &[u8], files: &mut serde_json::Map<String, Value>) {
    std::fs::write(dir.join(name), bytes).unwrap();
    let h: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    files.insert(name.into(), json!({"sha256": h, "bytes": bytes.len()}));
}

fn group(dir: &Path, key: &str, n: usize, on: bool) -> Value {
    let mut files = serde_json::Map::new();
    let mut csv = String::from("code,common,scientific,order,family\n");
    for i in 0..n {
        csv.push_str(&format!("{key}{i},{key} {i},Genus {key}{i},O,F\n"));
    }
    put(
        dir,
        &format!("{key}_species.csv"),
        csv.as_bytes(),
        &mut files,
    );
    put(dir, &format!("{key}_text.npy"), &npy(n, 8), &mut files);
    put(
        dir,
        &format!("{key}_countries.json"),
        br#"{"IN": [0]}"#,
        &mut files,
    );
    put(
        dir,
        &format!("{key}_gbif_keys.csv"),
        // The House Crow, which is recorded all over India: `regions.csv` has its say too.
        b"gbif_key,index\n2482499,0\n",
        &mut files,
    );
    json!({
        "species": format!("{key}_species.csv"), "embeddings": format!("{key}_text.npy"),
        "country_lists": format!("{key}_countries.json"), "gbif_keys": format!("{key}_gbif_keys.csv"),
        "gbif_taxon_keys": [1], "source": "GBIF Backbone Taxonomy", "licence": "CC-BY-4.0",
        "species_count": n, "built": "2026-12-24", "enabled_by_default": on, "files": files,
    })
}

fn make_pack(dir: &Path) {
    let mut shared = serde_json::Map::new();
    put(dir, "image_encoder.onnx", b"encoder", &mut shared);
    put(dir, "detector.onnx", b"detector", &mut shared);
    put(dir, "places.csv", b"name,admin1,country,lat,lon,population,alternates\nValparai,Tamil Nadu,IN,10.327,76.955,70000,\n", &mut shared);
    let mut router = serde_json::Map::new();
    put(dir, "router_text.npy", &npy(9, 8), &mut router);
    put(dir, "insect_orders_text.npy", &npy(2, 8), &mut router);
    let m = json!({
        "format": 1, "pack_format": 3, "version": "models-v3", "built": "2026-12-24",
        "packs": {
            "shared": {
                "encoder": {"file": "image_encoder.onnx", "input": "pixel_values", "size": 224, "mean": [0,0,0], "std": [1,1,1], "logit_scale": 100.0},
                "detector": {"file": "detector.onnx", "input": "images", "size": 640, "layout": "e2e", "channels": "RGB"},
                "gazetteer": "places.csv", "country_names": {"IN": "India"}, "files": shared,
            },
            "router": {
                "labels": ["bird", "mammal", "reptile", "amphibian", "butterfly", "moth", "other insect", "other animal", "no animal"],
                "embeddings": "router_text.npy",
                "insect_orders": ["Lepidoptera", "Odonata"], "insect_order_names": ["Butterflies and moths", "Dragonflies"],
                "insect_order_embeddings": "insect_orders_text.npy", "files": router,
            },
            "birds": group(dir, "birds", 3, true),
            "mammals": group(dir, "mammals", 2, true),
            "reptiles": group(dir, "reptiles", 2, true),
            "butterflies": group(dir, "butterflies", 2, true),
            "amphibians": group(dir, "amphibians", 2, false),
        }
    });
    std::fs::write(dir.join("manifest.json"), m.to_string()).unwrap();
}

struct Fake;
impl ModelLoader for Fake {
    fn load(
        &self,
        path: &Path,
        _input: &str,
        processor: bool,
    ) -> Result<Box<dyn Model>, imai_id::IdError> {
        let encoder = path.to_string_lossy().contains("encoder");
        assert_eq!(
            processor, encoder,
            "the int8 encoder never goes to the graphics card"
        );
        Ok(Box::new(FnModel(|_: &Tensor| Vec::new())))
    }
}

#[test]
fn reports_each_group_and_loads_the_ready_ones() {
    let d = tempfile::tempdir().unwrap();
    make_pack(d.path());
    // Mammals not installed; reptiles damaged (same size, other bytes); butterflies incomplete.
    for f in [
        "mammals_species.csv",
        "mammals_text.npy",
        "mammals_countries.json",
        "mammals_gbif_keys.csv",
    ] {
        std::fs::remove_file(d.path().join(f)).unwrap();
    }
    let mut b = std::fs::read(d.path().join("reptiles_text.npy")).unwrap();
    let last = b.len() - 1;
    b[last] ^= 0xFF;
    std::fs::write(d.path().join("reptiles_text.npy"), b).unwrap();
    std::fs::remove_file(d.path().join("butterflies_text.npy")).unwrap();

    let pack = Pack::open(d.path(), true, None).unwrap();
    assert_eq!(pack.groups[&Group::Birds], GroupState::Ready);
    assert_eq!(pack.groups[&Group::Amphibians], GroupState::Off);
    assert_eq!(
        pack.groups[&Group::Mammals],
        GroupState::Unusable(Problem::NotInstalled)
    );
    assert_eq!(
        pack.groups[&Group::Reptiles],
        GroupState::Unusable(Problem::Damaged(vec!["reptiles_text.npy".into()]))
    );
    assert_eq!(
        pack.groups[&Group::Butterflies],
        GroupState::Unusable(Problem::Incomplete(vec!["butterflies_text.npy".into()]))
    );
    assert_eq!(
        pack.problems().len(),
        2,
        "damaged and incomplete are reported; not installed is a choice"
    );
    assert_eq!(pack.not_installed(), vec![Group::Mammals]);
    let plan = pack.download_plan(Group::Reptiles);
    assert_eq!(plan.len(), 4);
    assert!(plan.iter().all(|(_, url, _)| {
        url.starts_with("https://github.com/varunmarimuthu-alt/imai/releases/download/models-v3/")
    }));
    assert!(pack.summary().contains("Reptiles: damaged"));

    // Without hash checks the damaged file is not noticed (same size): only `verify` finds it.
    let quick = Pack::open(d.path(), false, None).unwrap();
    assert_eq!(quick.groups[&Group::Reptiles], GroupState::Off);

    // Turning amphibians on by choice.
    let chosen = Pack::open(d.path(), true, Some(&[Group::Birds, Group::Amphibians])).unwrap();
    assert_eq!(chosen.groups[&Group::Amphibians], GroupState::Ready);

    let eng = Engine::load(&pack, &Fake, EngineConfig::default()).unwrap();
    assert_eq!(eng.groups(), vec![Group::Birds]);
    assert!(eng.config.others, "birds and mammals only");
    let eng = Engine::load(&chosen, &Fake, EngineConfig::default()).unwrap();
    assert!(!eng.config.others, "amphibians were asked for");
    let loc = imai_id::locality::Locality::load(&pack).unwrap();
    let place = loc.place(Some((10.33, 76.96)), None).unwrap();
    assert_eq!(place.name, "Valparai");
    let pp = loc.priors(&place, None, None);
    assert_eq!(pp.lists[&Group::Birds], "Recorded in India (GBIF)");
    assert_eq!(pp.priors[&Group::Birds][0], 0.0);
}

#[test]
fn the_shared_part_must_be_whole() {
    let d = tempfile::tempdir().unwrap();
    make_pack(d.path());
    std::fs::write(d.path().join("detector.onnx"), b"DETECTOR").unwrap();
    let e = Pack::open(d.path(), true, None).unwrap_err().to_string();
    assert!(e.contains("shared models are damaged"), "{e}");
    assert!(
        Pack::open(&d.path().join("nothing"), false, None)
            .unwrap_err()
            .to_string()
            .contains("no model pack")
    );
}
