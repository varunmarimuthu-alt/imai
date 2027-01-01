// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A culled list through the whole workflow with pretend models and a pretend second opinion:
//! the photos are real JPEG files whose colour says what is in them.

#![allow(clippy::unwrap_used)] // tests

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use imai_id::engine::{Engine, EngineConfig, GroupModel, Identification, Status};
use imai_id::image::Rgb;
use imai_id::locality::Locality;
use imai_id::model::{FnModel, Tensor};
use imai_id::npy::Matrix;
use imai_id::pack::{DetectorSpec, EncoderSpec, Group};
use imai_id::photo::Photo;
use imai_id::second::{Answer, InTurn, Named, NoAnswer, Question, SecondOpinion, hear, weigh};
use imai_id::taxonomy::{Species, Taxonomy};
use imai_id::workflow::{self, By, Options, Step};

/// Bright photos are surely a Robin, dark ones lie between Robin and Drongo.
fn engine() -> Engine {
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
    let species = [("Pitta", ""), ("Robin", "Magpie Robin"), ("Drongo", "")]
        .map(|(n, a)| Species {
            code: n.to_lowercase(),
            common: n.into(),
            scientific: format!("Genus {}", n.to_lowercase()),
            order: String::new(),
            family: String::new(),
            aliases: vec![a.into()],
            shared_name: false,
        })
        .to_vec();
    let text = Matrix {
        rows: 3,
        cols: 3,
        data: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    };
    let mut groups = BTreeMap::new();
    groups.insert(
        Group::Birds,
        GroupModel::new(Taxonomy::new(species).unwrap(), text).unwrap(),
    );
    Engine::new(
        EngineConfig::default(),
        Box::new(encoder),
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
        Some((
            Box::new(detector),
            DetectorSpec {
                file: "d".into(),
                input: "i".into(),
                size: 64,
                layout: "e2e".into(),
                channels: "RGB".into(),
                pad: 114,
                animal_class: 0,
            },
        )),
        None,
        groups,
        BTreeMap::new(),
    )
}

fn jpeg(dir: &Path, name: &str, grey: u8) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, imai_raw::fixtures::plain_jpeg(96, 96, [grey; 3])).unwrap();
    p
}

struct Who<F: Fn(&Question) -> Result<Answer, NoAnswer> + Sync>(F, Mutex<usize>);

impl<F: Fn(&Question) -> Result<Answer, NoAnswer> + Sync> SecondOpinion for Who<F> {
    fn ask(&self, q: &Question, _: &AtomicBool) -> Result<Answer, NoAnswer> {
        *self.1.lock().unwrap() += 1;
        (self.0)(q)
    }
    fn name(&self) -> &'static str {
        "Tester"
    }
}

fn says(common: &str, confidence: f32) -> Answer {
    Answer {
        by: None,
        kind: "bird".into(),
        order: String::new(),
        species: vec![Named {
            common: common.into(),
            scientific: String::new(),
            confidence,
        }],
    }
}

#[allow(clippy::unnecessary_wraps)] // the type asked for
fn picture(_: &Photo, _: &Identification) -> Option<Vec<u8>> {
    Some(vec![1])
}

#[test]
fn only_unsure_moments_are_asked_about_and_agreement_settles_them() {
    let d = tempfile::tempdir().unwrap();
    let moments = vec![
        vec![jpeg(d.path(), "a.jpg", 250), jpeg(d.path(), "b.jpg", 20)],
        vec![jpeg(d.path(), "c.jpg", 20)],
        vec![d.path().join("gone.jpg")],
    ];
    let who = Who(
        |q: &Question| {
            assert_eq!(q.hints.len(), 3);
            assert!(q.hints[0].contains("(Genus "));
            assert_eq!(q.place, None);
            Ok(says("Magpie-Robin", 0.7))
        },
        Mutex::new(0),
    );
    let o = Options {
        second: Some((&who, &picture)),
        ..Options::default()
    };
    let mut steps = Vec::new();
    let r = workflow::run(
        &mut engine(),
        &Locality::default(),
        &moments,
        &o,
        &mut |s| {
            steps.push(match s {
                Step::Offline { index, .. } => ("offline", index),
                Step::Second { index, .. } => ("second", index),
            });
            true
        },
    )
    .unwrap();
    assert_eq!(*who.1.lock().unwrap(), 1, "the sure moment is not sent");
    assert_eq!(
        steps,
        [
            ("offline", 0),
            ("offline", 1),
            ("offline", 2),
            ("second", 1)
        ]
    );
    assert_eq!((r.asked, r.settled), (1, 1));
    assert_eq!(r.moments[0].by, By::Offline);
    assert_eq!(
        workflow::folder(&r.moments[0].id).as_deref(),
        Some("Birds/Robin")
    );
    assert_eq!(r.moments[1].by, By::Second);
    assert_eq!(r.moments[1].id.status, Status::Identified);
    assert_eq!(r.moments[2].unreadable.len(), 1);
    assert_eq!(workflow::folder(&r.moments[2].id), None);
    assert_eq!(r.second_problem, None);
}

#[test]
fn a_cloud_that_fails_changes_nothing_and_is_not_asked_for_ever() {
    let d = tempfile::tempdir().unwrap();
    let moments: Vec<Vec<PathBuf>> = (0..40)
        .map(|i| vec![jpeg(d.path(), &format!("{i:02}.jpg"), 20)])
        .collect();
    for (error, most) in [
        (NoAnswer::Refused("API key not valid".into()), 8),
        (NoAnswer::QuotaUsedUp, 8),
        (NoAnswer::Failed("no connection".into()), 14),
    ] {
        let who = Who(|_: &Question| Err(error.clone()), Mutex::new(0));
        let o = Options {
            second: Some((&who, &picture)),
            ..Options::default()
        };
        let r = workflow::run(
            &mut engine(),
            &Locality::default(),
            &moments,
            &o,
            &mut |_| true,
        )
        .unwrap();
        let asked = *who.1.lock().unwrap();
        assert!(asked <= most, "{error}: asked {asked} times");
        assert_eq!(r.settled, 0);
        assert!(r.moments.iter().all(|m| m.id.status == Status::Check
            && m.by == By::Offline
            && m.id.guesses.len() == 3));
        let why = r.second_problem.unwrap();
        assert!(
            why.starts_with("Tester: ") && why.contains("40 stay"),
            "{why}"
        );
    }
}

#[test]
fn the_run_can_be_stopped() {
    let d = tempfile::tempdir().unwrap();
    let moments: Vec<Vec<PathBuf>> = (0..10)
        .map(|i| vec![jpeg(d.path(), &format!("{i}.jpg"), 250)])
        .collect();
    let r = workflow::run(
        &mut engine(),
        &Locality::default(),
        &moments,
        &Options::default(),
        &mut |s| !matches!(s, Step::Offline { done: 3, .. }),
    )
    .unwrap();
    assert!(r.stopped);
    assert_eq!(r.moments.len(), 3);
}

#[test]
fn an_answer_is_worth_what_the_lists_and_the_place_say() {
    let mut eng = engine();
    let none = BTreeMap::new();
    let local = eng
        .identify(&Rgb::filled(64, 64, [20; 3]), None, &none)
        .unwrap();
    assert_eq!(local.status, Status::Check);
    let w = |a: Answer, p: &BTreeMap<Group, Vec<f32>>| weigh(&eng, &local, &a, p, "Tester");

    let r = w(says("Drongo", 0.59), &none);
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.best().unwrap().species.common, "Drongo", "shown first");
    assert_eq!(r.guesses.len(), 3);
    assert_eq!(r.note, "Tester is not sure either");

    let r = w(says("Dodo", 1.0), &none);
    assert_eq!(r.status, Status::Check);
    assert!(r.note.contains("Dodo") && r.note.contains("not in the installed lists"));
    assert_eq!(r.guesses, local.guesses);

    let priors: BTreeMap<_, _> = [(Group::Birds, vec![0.0, 0.0, 0.05f32.ln()])].into();
    let r = w(says("Drongo", 1.0), &priors);
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.note, "Tester is sure, but it is not usually seen here");

    let r = w(
        Answer {
            kind: "no animal".into(),
            ..Answer::default()
        },
        &none,
    );
    assert_eq!(
        (r.status, r.note.as_str()),
        (Status::Check, "Tester sees no animal")
    );
    assert_eq!(r.guesses, local.guesses, "what was known is kept");
}

#[test]
fn an_ai_on_this_computer_only_suggests() {
    struct Here;
    impl SecondOpinion for Here {
        fn ask(&self, _: &Question, _: &AtomicBool) -> Result<Answer, NoAnswer> {
            Err(NoAnswer::Refused("not asked here".into()))
        }
        fn name(&self) -> &'static str {
            "Tester"
        }
        fn settles(&self) -> bool {
            false
        }
    }
    let mut eng = engine();
    let none = BTreeMap::new();
    let local = eng
        .identify(&Rgb::filled(64, 64, [20; 3]), None, &none)
        .unwrap();
    let own = local.best().unwrap().species.common.clone();
    for name in ["Drongo", "Robin", own.as_str()] {
        let r = hear(&eng, &Here, &local, &says(name, 1.0), &none);
        assert_eq!(r.status, Status::Check, "however sure it is");
        assert_eq!(r.best().unwrap().species.common, own, "Imai's stays first");
        assert_eq!(r.note, format!("Tester suggests {name}"));
        assert!(r.guesses.iter().take(2).any(|g| g.species.common == name));
        assert_eq!(r.guesses.len(), local.guesses.len());
    }
}

#[test]
fn frames_of_a_moment_decide_together() {
    let mut eng = engine();
    let none = BTreeMap::new();
    let look = |eng: &mut Engine, g: u8| {
        eng.identify(&Rgb::filled(64, 64, [g; 3]), None, &none)
            .unwrap()
    };
    let (dark, light) = (look(&mut eng, 20), look(&mut eng, 250));
    assert_eq!(dark.status, Status::Check);
    let both = eng.together(&[dark.clone(), light.clone()], &none).unwrap();
    assert_eq!(both.status, Status::Identified, "{:?}", both.guesses);
    assert_eq!(both.best().unwrap().species.common, "Robin");

    // A frame of something else entirely does not pull the answer.
    let mut other = light.clone();
    other.embedding = vec![1.0, 0.0, 0.0];
    let r = eng.together(&[dark.clone(), other], &none).unwrap();
    assert_eq!(r.guesses, dark.guesses);

    // Two frames sure of two birds: the user decides.
    let mut twin = light.clone();
    twin.guesses.swap(0, 1);
    let r = eng.together(&[light, twin], &none).unwrap();
    assert_eq!(r.status, Status::Check);
    assert_eq!(r.note, "frames of this moment disagree");
    assert!(eng.together(&[], &none).is_none());
}

#[test]
fn a_photo_that_may_show_a_person_is_never_sent() {
    let mut id = engine()
        .identify(&Rgb::filled(64, 64, [20; 3]), None, &BTreeMap::new())
        .unwrap();
    assert!(workflow::worth_asking(&id));
    id.perhaps_person = true;
    assert!(!workflow::worth_asking(&id));
}

#[test]
fn species_with_the_same_english_name_get_folders_of_their_own() {
    let mut eng = engine();
    let mut id = eng
        .identify(&Rgb::filled(64, 64, [250; 3]), None, &BTreeMap::new())
        .unwrap();
    let twins = ["Rapala schistacea", "Rapala manea"].map(|s| Species {
        code: s.into(),
        common: "Slate Flash".into(),
        scientific: s.into(),
        order: String::new(),
        family: String::new(),
        aliases: Vec::new(),
        shared_name: false,
    });
    let t = Taxonomy::new(twins.to_vec()).unwrap();
    id.guesses[0].species = t.species[1].clone();
    assert_eq!(
        workflow::folder(&id).as_deref(),
        Some("Birds/Slate Flash (Rapala manea)")
    );
}

/// Gives what it was told to, and counts how often it was asked.
struct Told(&'static str, Result<Answer, NoAnswer>, AtomicUsize);

impl SecondOpinion for Told {
    fn ask(&self, _: &Question, _: &AtomicBool) -> Result<Answer, NoAnswer> {
        self.2.fetch_add(1, Ordering::Relaxed);
        self.1.clone()
    }
    fn name(&self) -> &str {
        self.0
    }
}

impl SecondOpinion for &Told {
    fn ask(&self, q: &Question, s: &AtomicBool) -> Result<Answer, NoAnswer> {
        (*self).ask(q, s)
    }
    fn name(&self) -> &str {
        self.0
    }
}

#[test]
fn the_next_ai_takes_over_when_one_gives_no_answer() {
    let told = |who, what| Told(who, what, AtomicUsize::new(0));
    let ask = |t: &InTurn<&Told>| t.ask(&Question::default(), &AtomicBool::new(false));
    let times = |t: &Told| t.2.load(Ordering::Relaxed);
    let good = || Ok(says("Robin", 0.9));

    // Out of quota: it is not asked again.
    let (a, b) = (told("A", Err(NoAnswer::QuotaUsedUp)), told("B", good()));
    let t = InTurn::new(&a, Some(&b));
    for _ in 0..4 {
        assert_eq!(ask(&t).unwrap().by.as_deref(), Some("B"));
    }
    assert_eq!((times(&a), times(&b), t.name()), (1, 4, "B"));

    // Down: three times, then the other one first.
    let down = || Err(NoAnswer::Failed("down".into()));
    let (a, b) = (told("A", down()), told("B", good()));
    let t = InTurn::new(&a, Some(&b));
    for _ in 0..5 {
        ask(&t).unwrap();
    }
    assert_eq!((times(&a), times(&b)), (3, 5));

    // It answers: the other hears nothing.
    let (a, b) = (told("A", good()), told("B", good()));
    let t = InTurn::new(&a, Some(&b));
    assert_eq!(ask(&t).unwrap().by.as_deref(), Some("A"));
    assert_eq!(times(&b), 0);

    // Both are out: both reasons, and it is over only if it is for both.
    let (a, b) = (
        told("A", Err(NoAnswer::QuotaUsedUp)),
        told("B", Err(NoAnswer::Refused("bad key".into()))),
    );
    let e = ask(&InTurn::new(&a, Some(&b))).unwrap_err();
    assert!(e.is_final(), "{e}");
    assert!(
        e.to_string().contains("quota") && e.to_string().contains("B: "),
        "{e}"
    );
    let a = told("A", down());
    assert!(!ask(&InTurn::new(&a, Some(&b))).unwrap_err().is_final());
}
