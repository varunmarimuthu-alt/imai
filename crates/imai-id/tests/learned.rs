// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Learning from confirmed names, on an engine small enough to work out by hand: three birds
//! and two mammals along the axes of the embedding.

#![allow(clippy::unwrap_used)] // tests

use std::collections::BTreeMap;
use std::path::PathBuf;

use imai_id::engine::{Engine, EngineConfig, FoundBy, GroupModel, Identification, Status, Subject};
use imai_id::learned::{Learned, Look, Reference};
use imai_id::model::{FnModel, Tensor};
use imai_id::npy::Matrix;
use imai_id::pack::{EncoderSpec, Group};
use imai_id::taxonomy::{Species, Taxonomy};

fn group(names: &[(&str, usize)]) -> GroupModel {
    let species = names
        .iter()
        .map(|(n, _)| Species {
            code: n.to_lowercase(),
            common: (*n).into(),
            scientific: (*n).into(),
            order: String::new(),
            family: String::new(),
            aliases: Vec::new(),
            shared_name: false,
        })
        .collect();
    let mut data = Vec::new();
    for (_, axis) in names {
        data.extend((0..6).map(|i| f32::from(u8::from(i == *axis))));
    }
    GroupModel::new(
        Taxonomy::new(species).unwrap(),
        Matrix {
            rows: names.len(),
            cols: 6,
            data,
        },
    )
    .unwrap()
}

fn engine() -> Engine {
    let mut groups = BTreeMap::new();
    groups.insert(
        Group::Birds,
        group(&[("Pitta", 0), ("Robin", 1), ("Drongo", 2)]),
    );
    groups.insert(Group::Mammals, group(&[("Fox", 3), ("Deer", 4)]));
    Engine::new(
        EngineConfig::default(),
        Box::new(FnModel(|_: &Tensor| Vec::new())),
        EncoderSpec {
            file: "e".into(),
            input: "i".into(),
            size: 16,
            mean: [0.0; 3],
            std: [1.0; 3],
            logit_scale: 20.0,
            int8: true,
            patches: false,
        },
        None,
        None,
        groups,
        BTreeMap::new(),
    )
}

/// What the engine says of an embedding before anything is learned.
fn seen(e: &Engine, emb: [f32; 6]) -> Identification {
    let n = emb.iter().map(|v| v * v).sum::<f32>().sqrt();
    let emb: Vec<f32> = emb.iter().map(|v| v / n).collect();
    let mut r = e.score(&emb, &BTreeMap::new(), true);
    r.found_by = FoundBy::Detector;
    r
}

fn confirmed(key: &str, group: &str, name: &str, id: &Identification) -> Reference {
    Reference {
        key: key.into(),
        model: "e".into(),
        group: group.into(),
        scientific: name.into(),
        common: name.into(),
        look: Look::new(&id.embedding).unwrap(),
        sure_of: (id.status == Status::Identified)
            .then(|| id.best().unwrap().species.scientific.clone()),
    }
}

fn first(r: &Identification) -> &str {
    &r.best().unwrap().species.common
}

#[test]
fn a_confirmed_bird_comes_first_the_next_time_but_is_left_to_check() {
    let e = engine();
    // Nearly even between Robin and Drongo, Robin a little ahead: it was a Drongo.
    let photo = [0.0, 0.71, 0.695, 0.0, 0.0, 0.2];
    let before = seen(&e, photo);
    assert_eq!((first(&before), before.status), ("Robin", Status::Check));
    let l = Learned::new(vec![confirmed("a", "birds", "Drongo", &before)]);
    let next = seen(&e, [0.0, 0.71, 0.69, 0.0, 0.0, 0.25]);
    let after = l.apply(&e, &next, &BTreeMap::new());
    assert_eq!((first(&after), after.status), ("Drongo", Status::Check));
    assert_eq!(after.note, "looks like the Drongo you confirmed");
}

#[test]
fn a_confirmed_look_alike_never_makes_the_wrong_name_sure() {
    let e = engine();
    let photo = seen(&e, [0.0, 0.70, 0.70, 0.0, 0.0, 0.2]);
    // Many Robins confirmed; this one may be the Drongo that looks like them.
    let robin = seen(&e, [0.0, 0.76, 0.62, 0.0, 0.0, 0.2]);
    let robins: Vec<_> = (0..9)
        .map(|i| confirmed(&i.to_string(), "birds", "Robin", &robin))
        .collect();
    let mut l = Learned::new(robins);
    assert_eq!(l.apply(&e, &photo, &BTreeMap::new()).status, Status::Check);
    // With Drongos to compare with as well, a clear Robin among them is sure.
    let drongo = seen(&e, [0.0, 0.2, 0.9, 0.0, 0.0, 0.4]);
    l.learn(confirmed("d", "birds", "Drongo", &drongo));
    let clear = seen(&e, [0.0, 0.715, 0.695, 0.0, 0.0, 0.2]);
    assert_eq!(clear.status, Status::Check);
    let r = l.apply(&e, &clear, &BTreeMap::new());
    assert_eq!((first(&r), r.status), ("Robin", Status::Identified));
    // Unless the detector did not find it, or it is not seen here.
    let guessed = Identification {
        found_by: FoundBy::FocusPoint,
        ..clear.clone()
    };
    assert_eq!(
        l.apply(&e, &guessed, &BTreeMap::new()).status,
        Status::Check
    );
    let rare = BTreeMap::from([(Group::Birds, vec![0.0, 0.05f32.ln(), 0.05f32.ln()])]);
    assert_eq!(l.apply(&e, &clear, &rare).status, Status::Check);
}

#[test]
fn a_sure_name_against_what_was_confirmed_is_asked_about() {
    let e = engine();
    let photo = seen(&e, [0.0, 0.9, 0.55, 0.0, 0.0, 0.1]);
    assert_eq!((first(&photo), photo.status), ("Robin", Status::Identified));
    let l = Learned::new(vec![confirmed("a", "birds", "Drongo", &photo)]);
    // The very same look, and one that only shares the wrong name.
    assert_eq!(l.apply(&e, &photo, &BTreeMap::new()).status, Status::Check);
    let another = seen(&e, [0.0, 1.0, 0.0, 0.0, 0.0, 0.3]);
    let r = l.apply(&e, &another, &BTreeMap::new());
    assert_eq!((first(&r), r.status), ("Robin", Status::Check));
    assert_eq!(r.note, "you have corrected this name before");
}

#[test]
fn a_photo_taken_for_another_group_is_brought_back() {
    let e = engine();
    let fox = seen(&e, [0.6, 0.0, 0.0, 0.7, 0.0, 0.3]);
    assert_eq!(
        fox.subject,
        Subject::Species(Group::Birds),
        "no router here"
    );
    let l = Learned::new(vec![confirmed("a", "mammals", "Fox", &fox)]);
    let r = l.apply(&e, &fox, &BTreeMap::new());
    assert_eq!(r.subject, Subject::Species(Group::Mammals));
    assert_eq!((first(&r), r.status), ("Fox", Status::Check));
}

#[test]
fn nothing_learned_that_applies_changes_nothing() {
    let e = engine();
    let photo = seen(&e, [0.0, 0.71, 0.695, 0.0, 0.0, 0.2]);
    let none = Learned::default();
    assert_eq!(none.apply(&e, &photo, &BTreeMap::new()), photo);
    let mut other = confirmed("a", "birds", "Drongo", &photo);
    other.model = "an older pack".into();
    assert_eq!(
        Learned::new(vec![other]).apply(&e, &photo, &BTreeMap::new()),
        photo
    );
}

/// The gain, on real photos with the real models: `IMAI_LABELLED` is a folder of
/// `<group>/<scientific name>/photos`, `IMAI_PACK` the model pack. Each photo is named knowing
/// every other one.
#[cfg(feature = "onnx")]
#[test]
#[ignore = "needs the model pack, ONNX Runtime and labelled photos"]
fn how_much_learning_helps() {
    let dir = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
    let pack = imai_id::Pack::open(&dir("IMAI_PACK"), false, None).unwrap();
    let mut e = Engine::load(
        &pack,
        &imai_id::onnx::OnnxLoader::default(),
        EngineConfig::default(),
    )
    .unwrap();
    let mut all = Vec::new();
    for g in std::fs::read_dir(dir("IMAI_LABELLED")).unwrap().flatten() {
        let key = g.file_name().into_string().unwrap();
        if Group::from_key(&key).is_none_or(|g| e.group(g).is_none()) {
            continue;
        }
        for s in std::fs::read_dir(g.path()).unwrap().flatten() {
            for p in std::fs::read_dir(s.path()).unwrap().flatten() {
                let photo = imai_id::photo::load(&p.path()).unwrap();
                let id = e
                    .identify(&photo.pixels, photo.focus, &BTreeMap::new())
                    .unwrap();
                all.push((key.clone(), s.file_name().into_string().unwrap(), id));
            }
        }
    }
    let count = |results: &[Identification]| {
        let (mut right, mut sure, mut wrong) = (0, 0, 0);
        for (r, (_, name, _)) in results.iter().zip(&all) {
            let ok = r.best().is_some_and(|g| g.species.scientific == *name);
            right += usize::from(ok);
            sure += usize::from(r.status == Status::Identified);
            wrong += usize::from(r.status == Status::Identified && !ok);
        }
        (right, sure, wrong)
    };
    let before: Vec<_> = all.iter().map(|a| a.2.clone()).collect();
    let after: Vec<_> = (0..all.len())
        .map(|i| {
            let others = all.iter().enumerate().filter(|(j, _)| *j != i);
            let refs = others
                .map(|(j, (g, n, id))| Reference {
                    model: e.encoder_id.clone(),
                    ..confirmed(&j.to_string(), g, n, id)
                })
                .collect();
            Learned::new(refs).apply(&e, &all[i].2, &BTreeMap::new())
        })
        .collect();
    let (b, a) = (count(&before), count(&after));
    println!(
        "GAIN of {}: (first right, sure, sure but wrong) {b:?} -> {a:?}",
        all.len()
    );
    assert!(a.0 > b.0 && a.2 <= b.2);
}
