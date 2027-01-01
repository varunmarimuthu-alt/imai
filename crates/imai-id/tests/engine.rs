// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine's steps with fake models: the image encoder turns a crop's mean colour into an
//! embedding (red, green and blue each stand for a vector the test chooses), and the detector
//! returns the boxes the test gives it.

#![allow(clippy::unwrap_used, clippy::float_cmp)] // tests

use std::collections::BTreeMap;

use imai_id::engine::{Engine, EngineConfig, FoundBy, GroupModel, RouterModel, Status, Subject};
use imai_id::image::Rgb;
use imai_id::model::{FnModel, Model, Tensor};
use imai_id::npy::Matrix;
use imai_id::pack::{DetectorSpec, EncoderSpec, Group};
use imai_id::taxonomy::{Species, Taxonomy};

const D: usize = 16;

fn e(i: usize) -> Vec<f32> {
    let mut v = vec![0.0; D];
    v[i] = 1.0;
    v
}

fn add(a: &[f32], b: &[f32], k: f32) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + k * y).collect()
}

fn matrix(rows: &[Vec<f32>]) -> Matrix {
    Matrix {
        rows: rows.len(),
        cols: D,
        data: rows.concat(),
    }
}

fn taxonomy(names: &[&str]) -> Taxonomy {
    Taxonomy::new(
        names
            .iter()
            .map(|n| Species {
                code: n.to_lowercase(),
                common: (*n).into(),
                scientific: format!("Genus {}", n.to_lowercase()),
                order: String::new(),
                family: String::new(),
                aliases: Vec::new(),
                shared_name: false,
            })
            .collect(),
    )
    .unwrap()
}

/// Red, green and blue each stand for a vector.
fn encoder(colours: [Vec<f32>; 3]) -> Box<dyn Model> {
    Box::new(FnModel(move |t: &Tensor| {
        let (n, s) = (t.shape[0], t.shape[2]);
        let plane = s * s;
        let mut out = Vec::with_capacity(n * D);
        for i in 0..n {
            let mut emb = vec![0.0; D];
            for (c, v) in colours.iter().enumerate() {
                let start = (i * 3 + c) * plane;
                #[allow(clippy::cast_precision_loss)]
                let mean = t.data[start..start + plane].iter().sum::<f32>() / plane as f32;
                emb = add(&emb, v, mean);
            }
            out.extend(emb);
        }
        vec![("embeddings".into(), Tensor::new(vec![n, D], out).unwrap())]
    }))
}

/// Finds one animal over the whole 64 × 64 frame, or nothing.
fn detector(found: bool) -> (Box<dyn Model>, DetectorSpec) {
    let m = FnModel(move |_: &Tensor| {
        let rows = if found {
            vec![4.0, 4.0, 60.0, 60.0, 0.9, 0.0]
        } else {
            Vec::new()
        };
        let k = rows.len() / 6;
        vec![("out".into(), Tensor::new(vec![1, k, 6], rows).unwrap())]
    });
    let spec = DetectorSpec {
        file: "d".into(),
        input: "images".into(),
        size: 64,
        layout: "e2e".into(),
        channels: "RGB".into(),
        pad: 114,
        animal_class: 0,
    };
    (Box::new(m), spec)
}

const LABELS: [&str; 9] = [
    "bird",
    "mammal",
    "reptile",
    "amphibian",
    "butterfly",
    "moth",
    "other insect",
    "other animal",
    "no animal",
];

fn router() -> RouterModel {
    RouterModel {
        labels: LABELS.iter().map(|s| (*s).into()).collect(),
        text: matrix(&(0..9).map(e).collect::<Vec<_>>()).normalised(),
        orders: vec!["Lepidoptera".into(), "Odonata".into(), "Odonata".into()],
        order_names: vec![
            "Butterflies and moths".into(),
            "Dragonflies and damselflies".into(),
            "Dragonflies and damselflies".into(),
        ],
        // Odonata has two prompts: either one is enough.
        order_text: matrix(&[e(9), e(10), e(15)]).normalised(),
    }
}

fn spec() -> EncoderSpec {
    EncoderSpec {
        file: "e".into(),
        input: "pixel_values".into(),
        size: 32,
        mean: [0.0; 3],
        std: [1.0; 3],
        logit_scale: 100.0,
        int8: true,
        patches: false,
    }
}

/// Birds (3 species on e11–e13) and mammals (2 on e14–e15); amphibians known but off.
fn engine(colours: [Vec<f32>; 3], found: bool, with_router: bool) -> Engine {
    let mut groups = BTreeMap::new();
    groups.insert(
        Group::Birds,
        GroupModel::new(
            taxonomy(&["Pitta", "Robin", "Drongo"]),
            matrix(&[
                add(&e(0), &e(11), 1.0),
                add(&e(0), &e(12), 1.0),
                add(&e(0), &e(13), 1.0),
            ]),
        )
        .unwrap(),
    );
    if with_router {
        groups.insert(
            Group::Mammals,
            GroupModel::new(
                taxonomy(&["Tiger", "Leopard"]),
                matrix(&[add(&e(1), &e(14), 1.0), add(&e(1), &e(15), 1.0)]),
            )
            .unwrap(),
        );
    }
    let mut off = BTreeMap::new();
    off.insert(Group::Amphibians, "Amphibians are turned off".to_owned());
    Engine::new(
        EngineConfig::default(),
        encoder(colours),
        spec(),
        Some(detector(found)),
        with_router.then(router),
        groups,
        off,
    )
}

fn red() -> Rgb {
    Rgb::filled(64, 64, [255, 0, 0])
}

fn none() -> BTreeMap<Group, Vec<f32>> {
    BTreeMap::new()
}

#[test]
fn a_sure_bird_is_identified_with_its_top_three() {
    let mut eng = engine([add(&e(0), &e(12), 1.0), e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.status, Status::Identified);
    assert_eq!(r.subject, Subject::Species(Group::Birds));
    assert_eq!(r.best().unwrap().species.common, "Robin");
    assert_eq!(r.guesses.len(), 3);
    assert_eq!(r.found_by, FoundBy::Detector);
    assert_eq!(r.route[0].0, "bird");
    assert_eq!(r.embedding.len(), D);
}

#[test]
fn a_clear_species_settles_a_doubt_between_two_groups() {
    // Equal parts bird and mammal, but only the mammal side names a species.
    let half = add(&e(0), &e(1), 1.0);
    let mut eng = engine([add(&half, &e(14), 1.0), e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.subject, Subject::Species(Group::Mammals));
    assert_eq!(r.best().unwrap().species.common, "Tiger");
    assert_eq!(r.status, Status::Identified);
    assert_eq!(r.guesses.len(), 2, "only its own group's species");
    // Unusual here: still first, never sorted without asking.
    let priors = [(Group::Mammals, vec![0.05f32.ln(), 0.0])].into();
    let r = eng.rescore(&r, &priors);
    assert_eq!(r.best().unwrap().species.common, "Tiger");
    assert_eq!((r.status, r.expected_here), (Status::Check, Some(false)));
    assert_eq!(r.note, "not usually seen here");
}

#[test]
fn a_doubt_no_species_settles_is_left_to_check() {
    // As much a Pitta as a Tiger.
    let half = add(&e(0), &e(1), 1.0);
    let both = add(&add(&half, &e(14), 1.0), &e(11), 1.0);
    let mut eng = engine([both, e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.note, "not sure of the group");
}

#[test]
fn moths_and_other_insects_stop_at_their_order() {
    let mut eng = engine([add(&e(5), &e(10), 1.0), e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    match &r.subject {
        Subject::Insect { order, .. } => assert_eq!(order, "Odonata"),
        s => panic!("{s:?}"),
    }
    assert_eq!(r.guesses.len(), 0);
    // A butterfly with no butterfly pack installed is an insect too, named to its order.
    let mut eng = engine([add(&e(4), &e(9), 1.0), e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert!(
        matches!(&r.subject, Subject::Insect { order, .. } if order == "Lepidoptera"),
        "{:?}",
        r.subject
    );
}

#[test]
fn a_group_that_is_off_says_so() {
    let mut eng = engine([e(3), e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.subject, Subject::GroupOnly(Group::Amphibians));
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.note, "Amphibians are turned off");
    let mut eng = engine([e(7), e(0), e(0)], true, true);
    assert_eq!(
        eng.identify(&red(), None, &none()).unwrap().subject,
        Subject::OtherAnimal
    );
}

#[test]
fn neither_bird_nor_mammal_is_others_for_now() {
    let others = |colours: [Vec<f32>; 3]| {
        let mut eng = engine(colours, true, true);
        eng.config.others = true;
        eng.identify(&red(), None, &none()).unwrap()
    };
    // Reptile, amphibian, butterfly, moth, other insect, other animal.
    for (k, label) in LABELS.iter().enumerate().take(8).skip(2) {
        let r = others([e(k), e(0), e(0)]);
        assert_eq!(r.subject, Subject::OtherAnimal, "{label}");
        assert_eq!(r.status, Status::Identified, "{label}");
        assert_eq!(imai_id::workflow::folder(&r).as_deref(), Some("Others"));
        assert!(r.others() > 0.9, "{}", r.others());
    }
    // A doubt between two of them is no doubt about "Others".
    let r = others([add(&e(2), &e(3), 1.0), e(0), e(0)]);
    assert_eq!(r.status, Status::Identified);
    // One between a bird and a reptile is.
    let r = others([add(&e(0), &e(2), 1.0), e(0), e(0)]);
    assert_eq!(r.status, Status::Check);
    // Birds and mammals are named as before.
    let r = others([add(&e(0), &e(12), 1.0), e(0), e(0)]);
    assert_eq!(r.best().unwrap().species.common, "Robin");
}

#[test]
fn a_detected_animal_is_never_no_animal() {
    let mut eng = engine([add(&e(8), &e(0), 0.3), e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_ne!(r.status, Status::NoAnimal);
    assert_eq!(r.subject, Subject::Species(Group::Birds));
}

#[test]
fn without_a_focus_point_the_whole_frame_is_looked_at() {
    let mut eng = engine([add(&e(0), &e(11), 1.0), e(0), e(0)], false, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.found_by, FoundBy::Frame);
    assert_eq!(r.best().unwrap().species.common, "Pitta");
    assert_eq!(r.status, Status::Check, "never sorted without asking");
    assert_eq!(r.note, "found only by looking at the whole frame");
    assert_eq!(eng.rescore(&r, &none()).status, Status::Check);
    // An empty frame is still empty.
    let mut eng = engine([e(8), e(0), e(0)], false, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.status, Status::NoAnimal);
    // A birds-only pack cannot tell an empty frame, so it does not guess.
    let mut eng = engine([add(&e(0), &e(11), 1.0), e(0), e(0)], false, false);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!((r.status, r.found_by), (Status::NoAnimal, FoundBy::None));
}

#[test]
fn small_subjects_missed_by_the_detector_are_found_at_the_focus_point() {
    // A 48-pixel red butterfly in a blue 400-pixel frame: the small crop is all butterfly,
    // the large one mostly sky ("no animal"). Red: butterfly (Lepidoptera); blue: nothing.
    let mut img = Rgb::filled(400, 400, [0, 0, 255]);
    for y in 176..224 {
        for x in 176..224 {
            img.pixels[(y * 400 + x) * 3..(y * 400 + x) * 3 + 3].copy_from_slice(&[255, 0, 0]);
        }
    }
    let mut eng = engine([add(&e(4), &e(9), 1.0), e(0), e(8)], false, true);
    let r = eng.identify(&img, Some((0.5, 0.5)), &none()).unwrap();
    assert_eq!(r.found_by, FoundBy::FocusPoint);
    assert!(
        matches!(&r.subject, Subject::Insect { order, .. } if order == "Lepidoptera"),
        "{:?}",
        r.subject
    );
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.note, "found only by the focus point");
    let b = r.bbox.unwrap();
    assert!(
        (b.2 - b.0 - 64.0).abs() < 1e-9,
        "the small crop (48 px, at least 64): {b:?}"
    );
}

#[test]
fn an_unusual_best_guess_is_checked_never_ruled_out() {
    let mut eng = engine([add(&e(0), &e(12), 1.0), e(0), e(0)], true, true);
    // The place lists only Pitta: Robin is still first (the photo says so) but is checked.
    let mut priors = BTreeMap::new();
    priors.insert(Group::Birds, vec![0.0, 0.05f32.ln(), 0.05f32.ln()]);
    let r = eng.identify(&red(), None, &priors).unwrap();
    assert_eq!(r.best().unwrap().species.common, "Robin");
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.expected_here, Some(false));
    assert_eq!(r.note, "not usually seen here");
    // Scored again without the place, from the kept embedding: identified.
    let again = eng.rescore(&r, &BTreeMap::new());
    assert_eq!(again.status, Status::Identified);
    assert_eq!(again.expected_here, None);
}

#[test]
fn a_format_1_pack_is_birds_only() {
    let mut eng = engine([add(&e(0), &e(11), 1.0), e(0), e(0)], true, false);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.subject, Subject::Species(Group::Birds));
    assert_eq!(r.status, Status::Identified);
    assert_eq!(r.route.len(), 0);
}

#[test]
fn a_split_between_moth_and_other_insect_is_no_doubt() {
    let e5 = add(&add(&e(5), &e(6), 1.0), &e(10), 1.0);
    let mut eng = engine([e5, e(0), e(0)], true, true);
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert!(matches!(&r.subject, Subject::Insect { order, .. } if order == "Odonata"));
    assert_eq!(r.status, Status::Identified, "{:?}", r.route);
}

#[test]
fn a_label_with_several_prompts_needs_only_one_to_match() {
    let mut router = router();
    // A second "bird" prompt, on its own direction.
    router.labels.push("bird".into());
    router.text.data.extend(e(8 + 5));
    router.text.rows += 1;
    let mut groups = BTreeMap::new();
    groups.insert(
        Group::Birds,
        GroupModel::new(taxonomy(&["Pitta", "Robin"]), matrix(&[e(13), e(12)])).unwrap(),
    );
    let mut eng = Engine::new(
        EngineConfig::default(),
        encoder([e(13), e(0), e(0)]),
        spec(),
        Some(detector(true)),
        Some(router),
        groups,
        BTreeMap::new(),
    );
    let r = eng.identify(&red(), None, &none()).unwrap();
    assert_eq!(r.best().unwrap().species.common, "Pitta");
    assert_eq!(r.status, Status::Identified);
    assert_eq!(r.route.iter().filter(|(l, _)| l == "bird").count(), 1);
}
