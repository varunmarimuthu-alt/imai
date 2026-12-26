// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Identification only reads photos: after loading every fixture (RAW and standalone JPEG,
//! good and bad) and running the engine on them, the input folder is byte-identical (same
//! files, bytes, sizes and modification times). The only writes imai-id makes go to Imai's own
//! folders, and never into the input even when a cache folder is pointed at it by mistake with
//! an unsafe name.

#![allow(clippy::unwrap_used)] // tests

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use imai_id::engine::{Engine, EngineConfig, GroupModel};
use imai_id::model::{FnModel, Tensor};
use imai_id::npy::Matrix;
use imai_id::pack::{EncoderSpec, Group};
use imai_id::taxonomy::{Species, Taxonomy};

type Snapshot = BTreeMap<String, (Vec<u8>, u64, SystemTime)>;

fn snapshot(dir: &Path) -> Snapshot {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                (
                    std::fs::read(e.path()).unwrap(),
                    m.len(),
                    m.modified().unwrap(),
                ),
            )
        })
        .collect()
}

/// A second opinion that never answers.
struct Nobody;

impl imai_id::second::SecondOpinion for Nobody {
    fn ask(
        &self,
        _: &imai_id::second::Question,
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<imai_id::second::Answer, imai_id::second::NoAnswer> {
        Err(imai_id::second::NoAnswer::QuotaUsedUp)
    }
    fn name(&self) -> &'static str {
        "Nobody"
    }
}

fn engine() -> Engine {
    let encoder = FnModel(|t: &Tensor| {
        let n = t.shape[0];
        vec![(
            "embeddings".into(),
            Tensor::new(vec![n, 2], [1.0, 0.0].repeat(n)).unwrap(),
        )]
    });
    let tax = Taxonomy::new(vec![Species {
        code: "x".into(),
        common: "X".into(),
        scientific: "Genus x".into(),
        order: String::new(),
        family: String::new(),
        aliases: Vec::new(),
        shared_name: false,
    }])
    .unwrap();
    let mut groups = BTreeMap::new();
    groups.insert(
        Group::Birds,
        GroupModel::new(
            tax,
            Matrix {
                rows: 1,
                cols: 2,
                data: vec![1.0, 0.0],
            },
        )
        .unwrap(),
    );
    let spec = EncoderSpec {
        file: "e".into(),
        input: "pixel_values".into(),
        size: 16,
        mean: [0.0; 3],
        std: [1.0; 3],
        logit_scale: 100.0,
        int8: true,
        patches: false,
    };
    Engine::new(
        EngineConfig::default(),
        Box::new(encoder),
        spec,
        None,
        None,
        groups,
        BTreeMap::new(),
    )
}

#[test]
fn identification_leaves_the_input_byte_identical() {
    let input = tempfile::tempdir().unwrap();
    let mut files = vec![
        ("DSC_0001.NEF".to_owned(), imai_raw::fixtures::nef(1, 1)),
        ("DSC_0002.NEF".to_owned(), imai_raw::fixtures::nef(6, 1)),
        (
            "DSC_0003.JPG".to_owned(),
            imai_raw::fixtures::jpeg(320, 200),
        ),
        ("notes.txt".to_owned(), b"not a photo".to_vec()),
        (
            "broken.NEF".to_owned(),
            imai_raw::fixtures::nef(1, 1)[..300].to_vec(),
        ),
    ];
    files.extend(
        imai_raw::fixtures::all()
            .into_iter()
            .map(|(_, n, b)| (n.to_owned(), b)),
    );
    files.sort();
    for (name, bytes) in &files {
        std::fs::write(input.path().join(name), bytes).unwrap();
    }
    // Make modification times distinct from "now".
    std::thread::sleep(std::time::Duration::from_millis(20));
    let before = snapshot(input.path());
    let mut eng = engine();
    let mut loaded = 0;
    for (name, _) in &files {
        if let Ok(photo) = imai_id::photo::load(&input.path().join(name)) {
            loaded += 1;
            let r = eng
                .identify(
                    &photo.pixels,
                    photo.focus.or(Some((0.5, 0.5))),
                    &BTreeMap::new(),
                )
                .unwrap();
            assert_ne!(r.embedding.len(), 0);
        }
    }
    assert_eq!(
        loaded,
        files.len() - 2,
        "every photo loads; text and broken files are refused"
    );
    // The whole workflow over the same files, good and bad, second opinion included.
    let moments: Vec<Vec<std::path::PathBuf>> = files
        .chunks(2)
        .map(|c| c.iter().map(|f| input.path().join(&f.0)).collect())
        .collect();
    let report = imai_id::workflow::run(
        &mut eng,
        &imai_id::locality::Locality::default(),
        &moments,
        &imai_id::workflow::Options {
            second: Some((&Nobody, &|_, _| Some(vec![0]))),
            ..imai_id::workflow::Options::default()
        },
        &mut |_| true,
    )
    .unwrap();
    assert_eq!(report.moments.len(), moments.len());
    // An unsafe cache name pointed at the input is refused, so nothing appears there.
    assert!(imai_id::own_files::write_atomic(input.path(), "../escape.json", b"{}").is_err());
    assert_eq!(snapshot(input.path()), before);
}
