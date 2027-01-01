// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pretend species models, so naming is tested without the real ones.

#![allow(dead_code, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use imai_app::naming::{Models, ModelsFrom, SpeciesList};
use imai_id::IdError;
use imai_id::detector::Finder;
use imai_id::engine::{Engine, EngineConfig, GroupModel, ModelLoader};
use imai_id::head::{self, HeadFinder};
use imai_id::locality::Locality;
use imai_id::model::{FnModel, Model, Tensor};
use imai_id::npy::Matrix;
use imai_id::pack::{DetectorSpec, EncoderSpec, Group};
use imai_id::search::{DIMS, SearchModel};
use imai_id::taxonomy::{Species, Taxonomy};

/// Counts its loads; while `hold` is set, loading waits.
#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) loads: AtomicUsize,
    pub(crate) hold: AtomicBool,
    /// Also points at a head, up and to the left in the animal.
    pub(crate) head: bool,
    /// Has the model that searches by words.
    pub(crate) search: bool,
}

struct PretendSearch;

impl ModelLoader for PretendSearch {
    fn load(&self, path: &Path, _: &str, _: bool) -> Result<Box<dyn Model>, IdError> {
        let is_text = path.ends_with("text.onnx");
        Ok(Box::new(FnModel(move |t: &Tensor| {
            let bright = if is_text {
                // Its beginning, "a photo of", one word and its end.
                t.data.iter().filter(|v| **v > 0.0).count() == 6
            } else {
                t.data.iter().sum::<f32>() > 0.0
            };
            let mut v = vec![0.0; DIMS];
            v[0] = if bright { 1.0 } else { -1.0 };
            vec![("out".into(), Tensor::new(vec![1, DIMS], v).unwrap())]
        })))
    }
}

impl Models for Fake {
    fn engine(&self) -> Result<(Engine, Locality), String> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        while self.hold.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok((engine(), Locality::default()))
    }

    fn species(&self) -> Result<SpeciesList, String> {
        Ok(SpeciesList::new(vec![(Group::Birds, species())]))
    }

    fn places(&self) -> Result<Locality, String> {
        Ok(Locality::default())
    }

    /// Bright photos are alike to sentences of one word, and in flight; dark ones to longer
    /// sentences.
    fn search(&self, with_text: bool) -> Result<SearchModel, String> {
        if !self.search {
            return Err("Searching by words is not installed.".into());
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("search")).unwrap();
        let mut w = vec![0.0; DIMS];
        w[0] = 1.0;
        let v = serde_json::json!({"id": "pretend", "size": 32, "mean": [0.5, 0.5, 0.5],
            "std": [0.5, 0.5, 0.5], "doing": {"flight": {"bias": 0.0, "weights": w}}});
        std::fs::write(dir.path().join("search/search.json"), v.to_string()).unwrap();
        SearchModel::load(dir.path(), &PretendSearch, with_text).map_err(|e| e.to_string())
    }

    /// Always finds an animal in the middle of the frame.
    fn finder(&self) -> Result<Finder, String> {
        let model = FnModel(|_: &Tensor| {
            let found = vec![16.0, 16.0, 48.0, 48.0, 0.9, 0.0];
            vec![("out".into(), Tensor::new(vec![1, 1, 6], found).unwrap())]
        });
        let finder = Finder::new(Box::new(model), detector_spec());
        if !self.head {
            return Ok(finder);
        }
        let encoder = FnModel(|_: &Tensor| vec![(head::PATCHES.to_owned(), head_patches())]);
        let spec = EncoderSpec {
            patches: true,
            ..encoder_spec()
        };
        Ok(finder.with_head(HeadFinder::new(Box::new(encoder), spec)))
    }
}

/// Features of 4 × 4 fields of which only the second in the second row looks like a head.
#[allow(clippy::cast_precision_loss)]
fn head_patches() -> Tensor {
    let w: Vec<f32> = include_str!("../../../imai-id/src/head_weights.csv")
        .lines()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let mean = w.iter().sum::<f32>() / w.len() as f32;
    let data = (0..17)
        .flat_map(|f| {
            let sign = if f == 6 { 1.0 } else { 0.0 };
            w.iter().map(move |v| (v - mean) * sign)
        })
        .collect();
    Tensor::new(vec![1, 17, w.len()], data).unwrap()
}

fn encoder_spec() -> EncoderSpec {
    EncoderSpec {
        file: "e".into(),
        input: "i".into(),
        size: 16,
        mean: [0.0; 3],
        std: [1.0; 3],
        logit_scale: 20.0,
        int8: true,
        patches: false,
    }
}

pub(crate) fn from(f: &Arc<Fake>) -> ModelsFrom {
    ModelsFrom(Arc::clone(f) as Arc<dyn Models>)
}

fn species() -> Vec<Species> {
    [
        ("Indian Pitta", ""),
        ("Oriental Magpie-Robin", "Magpie Robin"),
        ("Greater Racket-tailed Drongo", ""),
    ]
    .map(|(n, a)| Species {
        code: n.to_lowercase(),
        common: n.into(),
        scientific: format!("Genus {}", n.to_lowercase()),
        order: String::new(),
        family: String::new(),
        aliases: vec![a.into()],
        shared_name: false,
    })
    .to_vec()
}

/// Bright photos are surely a Robin, dark ones lie between Robin and Drongo.
pub(crate) fn engine() -> Engine {
    let encoder = FnModel(|t: &Tensor| {
        let (n, plane) = (t.shape[0], t.shape[2] * t.shape[3]);
        let mut out = Vec::new();
        for i in 0..n {
            let from = i * 3 * plane;
            #[allow(clippy::cast_precision_loss)]
            let mean = t.data[from..from + plane].iter().sum::<f32>() / plane as f32;
            out.extend(if mean > 0.5 {
                [0.0, 1.0, 0.0]
            } else {
                [0.0, 0.71, 0.70]
            });
        }
        vec![("e".into(), Tensor::new(vec![n, 3], out).unwrap())]
    });
    let detector = FnModel(|_: &Tensor| {
        vec![(
            "out".into(),
            Tensor::new(vec![1, 1, 6], vec![4.0, 4.0, 60.0, 60.0, 0.9, 0.0]).unwrap(),
        )]
    });
    let text = Matrix {
        rows: 3,
        cols: 3,
        data: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    };
    let mut groups = BTreeMap::new();
    groups.insert(
        Group::Birds,
        GroupModel::new(Taxonomy::new(species()).unwrap(), text).unwrap(),
    );
    Engine::new(
        EngineConfig::default(),
        Box::new(encoder),
        encoder_spec(),
        Some((Box::new(detector), detector_spec())),
        None,
        groups,
        BTreeMap::new(),
    )
}

fn detector_spec() -> DetectorSpec {
    DetectorSpec {
        file: "d".into(),
        input: "i".into(),
        size: 64,
        layout: "e2e".into(),
        channels: "RGB".into(),
        pad: 114,
        animal_class: 0,
    }
}

/// Writes that these photos of `root` were measured the last time it was open: the faces all sharp,
/// the eyes as clear as said (0: none seen).
pub(crate) fn known_before(settings: &Path, root: &Path, photos: &[(std::path::PathBuf, f32)]) {
    use imai_app::notes::report::{Assessed, Eye};
    let mut known = serde_json::Map::new();
    for (path, eye) in photos {
        let seen = Assessed {
            verdict: imai_vision::clarity::Verdict::Sharp,
            clear: Some(0.6),
            focus: Some(0.6),
            closer: Some(0.5),
            closer_tried: true,
            eye: if *eye > 0.0 {
                Eye::Seen([0.4, 0.4, 0.01], *eye, Some(0.6))
            } else {
                Eye::NotSeen
            },
            doing: None,
            light: imai_vision::quality::Light::default(),
            head: Some([0.4, 0.4, 0.05]),
            head_sure: 9.0,
            on_head: true,
            animal: Some([0.25, 0.25, 0.75, 0.75]),
            grain: Some(1.0),
            room: None,
            room_tried: true,
        };
        let bytes = std::fs::metadata(path).unwrap().len();
        // The same photo as Imai files it.
        let mut lib = imai_app::library::build(
            root,
            vec![imai_app::library::Entry {
                rel: vec![path.file_name().unwrap().to_string_lossy().into_owned()],
                bytes,
            }],
            imai_app::library::StandaloneJpegs::All,
        );
        let mut photo = lib.photos.remove(0);
        photo.meta = Some(imai_app::library::read_metadata(
            path,
            imai_raw::ReadMode::Copied,
        ));
        let when = imai_app::session::captured(&photo).unwrap_or_default();
        let id = format!("{} {when}", imai_app::session::photo_id(&photo));
        known.insert(id, serde_json::json!(seen));
    }
    std::fs::create_dir_all(settings.join("notes")).unwrap();
    let all = serde_json::json!({
        "version": imai_app::notes::VERSION,
        "root": root.to_string_lossy(),
        "photos": known,
    });
    let name = imai_app::session::record_name(root).replacen("session-", "notes-", 1);
    std::fs::write(settings.join("notes").join(name), all.to_string()).unwrap();
}
