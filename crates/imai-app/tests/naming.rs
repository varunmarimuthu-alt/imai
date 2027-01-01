// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Naming the picks from the Names window, with pretend models: bright photos are surely a
//! Magpie-Robin, dark ones could be that or a Drongo.

#![allow(clippy::unwrap_used, clippy::many_single_char_names)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use common::models::{Fake, from};
use common::{harness_with, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::naming::{Entry, Outcome};
use imai_app::session::{Decision, photo_id};

const ROBIN: &str = "Oriental Magpie-Robin";
const DRONGO: &str = "Greater Racket-tailed Drongo";

/// Photos 1, 3, 5… bright, 2, 4, 6… dark.
fn folder(n: usize) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    for i in 1..=n {
        let grey = if i % 2 == 1 { 230 } else { 20 };
        std::fs::write(
            root.join(format!("DSC_{i:04}.JPG")),
            imai_raw::fixtures::plain_jpeg(96, 96, [grey; 3]),
        )
        .unwrap();
    }
    (tmp, root)
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    std::fs::read_dir(root)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap().modified().unwrap();
            (p.clone(), (std::fs::read(&p).unwrap(), m))
        })
        .collect()
}

fn pick(h: &mut Harness<'_, ImaiApp>, photos: &[usize]) {
    for &i in photos {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        v.decide(Some(Decision::Pick), false);
    }
    h.step();
    // The output chooser that the first pick offers.
    h.key_press(Key::Escape);
    h.step();
}

fn entry(h: &Harness<'_, ImaiApp>, i: usize) -> Option<Entry> {
    let v = h.state().viewer.as_ref().unwrap();
    v.names.get(&photo_id(&v.lib.photos[i])).cloned()
}

fn confirmed(h: &Harness<'_, ImaiApp>, i: usize) -> Option<String> {
    entry(h, i)?.confirmed.map(|n| n.common)
}

fn wait_named(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        !h.state().viewer.as_ref().unwrap().names.is_running()
    });
}

fn open_and_name(h: &mut Harness<'_, ImaiApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    h.step();
    h.step();
    h.get_by_role_and_label(Role::Button, "Name my picks")
        .click();
    h.step();
    wait_named(h);
}

#[test]
fn picks_are_named_checked_with_the_keyboard_and_remembered() {
    let (_tmp, root) = folder(6);
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        Some(settings.path()),
        from(&fake),
    );
    wait_ready(&mut h);
    pick(&mut h, &[0, 1, 3]);
    open_and_name(&mut h);

    assert_eq!(entry(&h, 0).unwrap().outcome, Outcome::Sure);
    assert_eq!(entry(&h, 1).unwrap().outcome, Outcome::Check);
    assert_eq!(entry(&h, 1).unwrap().guesses.len(), 3);
    assert!(entry(&h, 2).is_none(), "only picks are named");
    h.get_by_label_contains("3 picks in 3 moments  ·  1 sure  ·  2 to check");

    // 2 chooses the second guess and goes on to the next moment that needs a look.
    h.state_mut().viewer.as_mut().unwrap().go(1);
    h.step();
    let second = entry(&h, 1).unwrap().guesses[1].name.common.clone();
    h.key_press(Key::Num2);
    h.step();
    assert_eq!(confirmed(&h, 1), Some(second));
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cur, 3);
    assert_eq!(
        v.cull.marks(&v.lib.photos[1]).rating,
        0,
        "2 is not a rating here"
    );
    // Enter accepts the first guess: by now the name just given to a photo like it.
    h.key_press(Key::Enter);
    h.step();
    assert_eq!(confirmed(&h, 3), Some(DRONGO.into()));
    // The sure one, all at once.
    h.step();
    h.get_by_role_and_label(Role::Button, "Confirm the 1 sure")
        .click();
    h.step();
    h.step();
    assert_eq!(confirmed(&h, 0), Some(ROBIN.into()));

    // Opened again: the names are there, and the models are not needed.
    h.state_mut().finish();
    drop(h);
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        Some(settings.path()),
        from(&fake),
    );
    wait_ready(&mut h);
    assert_eq!(confirmed(&h, 0), Some(ROBIN.into()));
    assert_eq!(fake.loads.load(Ordering::SeqCst), 1);
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before, "the photos are untouched");
}

#[test]
fn another_name_is_searched_or_typed_and_can_be_taken_back() {
    let (_tmp, root) = folder(4);
    let fake = Arc::new(Fake::default());
    let mut h = harness_with(egui::Theme::Light, Some(&root), None, from(&fake));
    wait_ready(&mut h);
    pick(&mut h, &[1]);
    open_and_name(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().names.list.is_some()
    });
    let type_it = |h: &mut Harness<'_, ImaiApp>, text: &str| {
        h.get_by_role_and_label(Role::TextInput, "Another name")
            .focus();
        h.step();
        h.get_by_role_and_label(Role::TextInput, "Another name")
            .type_text(text);
        h.step();
        h.step();
    };
    type_it(&mut h, "racket");
    let hits: Vec<_> = h.query_all_by_label(DRONGO).collect();
    assert!(!hits.is_empty());
    h.key_press(Key::Enter);
    h.step();
    h.step();
    assert_eq!(confirmed(&h, 1), Some(DRONGO.into()));
    h.get_by_label("Take back").click();
    h.step();
    h.step();
    assert_eq!(confirmed(&h, 1), None);
    // In no list: only its own button takes it, never a stray Enter.
    type_it(&mut h, "Tree frog");
    h.key_press(Key::Enter);
    h.step();
    assert_eq!(confirmed(&h, 1), None);
    h.step();
    h.get_by_label_contains("as typed").click();
    h.step();
    h.step();
    assert_eq!(confirmed(&h, 1), Some("Tree frog".into()));
}

#[test]
fn a_run_can_be_stopped_and_names_confirmed_meanwhile_stay() {
    let (_tmp, root) = folder(4);
    let fake = Arc::new(Fake::default());
    fake.hold.store(true, Ordering::SeqCst);
    let mut h = harness_with(egui::Theme::Dark, Some(&root), None, from(&fake));
    wait_ready(&mut h);
    pick(&mut h, &[0, 1]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    h.step();
    h.step();
    h.get_by_role_and_label(Role::Button, "Name my picks")
        .click();
    h.step();
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert!(v.names.is_running());
    v.go(0);
    v.confirm_name(imai_app::naming::Name::typed("My robin").unwrap());
    fake.hold.store(false, Ordering::SeqCst);
    wait_named(&mut h);
    assert_eq!(confirmed(&h, 0), Some("My robin".into()));
    assert!(entry(&h, 1).is_some());

    // Again, stopped while the models load: nothing more is named, nothing is lost.
    fake.hold.store(true, Ordering::SeqCst);
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(2);
    v.decide(Some(Decision::Pick), false);
    h.step();
    h.step();
    h.get_by_role_and_label(Role::Button, "Name 1 new").click();
    h.step();
    h.step();
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    h.step();
    fake.hold.store(false, Ordering::SeqCst);
    wait_named(&mut h);
    assert!(entry(&h, 2).is_none());
    assert_eq!(confirmed(&h, 0), Some("My robin".into()));
}

#[test]
fn closing_in_the_middle_of_a_run_does_not_hang() {
    let (_tmp, root) = folder(4);
    let fake = Arc::new(Fake::default());
    fake.hold.store(true, Ordering::SeqCst);
    let mut h = harness_with(egui::Theme::Dark, Some(&root), None, from(&fake));
    wait_ready(&mut h);
    pick(&mut h, &[0]);
    let ctx = h.ctx.clone();
    h.state_mut().name_picks(&ctx, false);
    let f = Arc::clone(&fake);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        f.hold.store(false, Ordering::SeqCst);
    });
    let t = std::time::Instant::now();
    h.state_mut().finish();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(!h.state().viewer.as_ref().unwrap().names.is_running());
}

#[test]
fn without_the_models_the_window_says_what_to_do() {
    struct Missing;
    impl imai_app::naming::Models for Missing {
        fn places(&self) -> Result<imai_id::locality::Locality, String> {
            Err("not installed".into())
        }

        fn engine(&self) -> Result<(imai_id::Engine, imai_id::locality::Locality), String> {
            Err("The species models are not installed.".into())
        }
        fn species(&self) -> Result<imai_app::naming::SpeciesList, String> {
            Err("The species models are not installed.".into())
        }
        fn finder(&self) -> Result<imai_id::detector::Finder, String> {
            Err("The species models are not installed.".into())
        }
    }
    let (_tmp, root) = folder(2);
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        None,
        imai_app::naming::ModelsFrom(Arc::new(Missing)),
    );
    wait_ready(&mut h);
    pick(&mut h, &[0]);
    open_and_name(&mut h);
    h.step();
    h.get_by_label_contains("models are not installed");
}

/// Every photo under `Picks/`, relative to it.
fn picks_in(out: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, into: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, into);
            } else {
                let rel = p.strip_prefix(root).unwrap();
                into.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut v = Vec::new();
    walk(&out.join("Picks"), &out.join("Picks"), &mut v);
    v.sort();
    v
}

fn wait_saved(h: &mut Harness<'_, ImaiApp>) {
    h.state_mut().wait_writes(Duration::from_secs(20));
    h.step();
    if h.state().summary().is_some() {
        h.key_press(Key::Escape);
        h.step();
    }
    h.step();
}

fn click(h: &mut Harness<'_, ImaiApp>, button: &str) {
    h.step();
    h.get_by_role_and_label(Role::Button, button).click();
    h.step();
    wait_saved(h);
}

#[test]
fn named_picks_are_sorted_into_folders_and_out_again() {
    let (_tmp, root) = folder(4);
    let before = snapshot(&root);
    let out_tmp = tempfile::tempdir().unwrap();
    let out = out_tmp.path().join("Out");
    let fake = Arc::new(Fake::default());
    let mut h = harness_with(egui::Theme::Dark, Some(&root), None, from(&fake));
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out);
    wait_saved(&mut h);
    let decide = |h: &mut Harness<'_, ImaiApp>, i: usize, d: Option<Decision>| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        v.decide(d, false);
        h.step();
    };
    for i in 0..3 {
        decide(&mut h, i, Some(Decision::Pick));
    }
    wait_saved(&mut h);
    let flat = ["DSC_0001.JPG", "DSC_0002.JPG", "DSC_0003.JPG"];
    assert_eq!(picks_in(&out), flat);
    open_and_name(&mut h);

    // Two are sure; the dark one still needs a name.
    click(&mut h, "Sort 3 into folders");
    let robin = |n: u32| format!("Birds/{ROBIN}/DSC_000{n}.JPG");
    assert_eq!(
        picks_in(&out),
        [robin(1), robin(3), "Birds/To name/DSC_0002.JPG".to_owned()]
    );
    h.get_by_label("Sorted into folders");
    assert!(h.state().names_open(), "the scorecard does not take over");

    // Named now: one more sort moves only that one.
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(1);
    v.confirm_name(imai_app::naming::Name::typed("Tree frog").unwrap());
    click(&mut h, "Sort 1 into folders");
    assert_eq!(
        picks_in(&out),
        [
            robin(1),
            robin(3),
            "Others/Tree frog/DSC_0002.JPG".to_owned()
        ]
    );

    // Unpicked and picked again: Imai knows its new copy is not sorted.
    decide(&mut h, 0, None);
    wait_saved(&mut h);
    decide(&mut h, 0, Some(Decision::Pick));
    wait_saved(&mut h);
    assert!(picks_in(&out).contains(&"DSC_0001.JPG".to_owned()));
    h.get_by_role_and_label(Role::Button, "Sort 1 into folders");

    click(&mut h, "Undo sorting");
    assert_eq!(picks_in(&out), flat);
    assert_eq!(snapshot(&root), before, "the photos are untouched");
}

/// Audit: photos of one moment the user has given different names keep them. (Raising the
/// burst gap in Settings merges moments that were named apart.)
#[test]
fn different_names_in_one_moment_are_kept_apart() {
    let f = common::make_folder(6);
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&f.root),
        None,
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.analysis.complete()
    });
    let v = h.state_mut().viewer.as_mut().unwrap();
    let moment = v.analysis.moment_frames(0);
    assert!(moment.len() >= 3, "the fixture is one burst: {moment:?}");
    for &i in &moment[..3] {
        v.go(i);
        v.decide(Some(Decision::Pick), false);
    }
    let name = |t: &str| imai_app::naming::Name::typed(t);
    let id = |i: usize| photo_id(&h.state().viewer.as_ref().unwrap().lib.photos[i]);
    let (a, b) = (id(moment[0]), id(moment[1]));
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.names.confirm(&[a], name("Frog"));
    v.names.confirm(&[b], name("Heron"));
    let to: BTreeMap<usize, String> = v.to_sort().into_iter().collect();
    assert_eq!(to[&moment[0]], "Others/Frog");
    assert_eq!(to[&moment[1]], "Others/Heron");
    // The third could be either: the user decides.
    assert_ne!(to.get(&moment[2]).map(String::as_str), Some("Others/Frog"));
}

/// Audit: on a photo that is not a pick, 2 is still two stars.
#[test]
fn the_number_keys_rate_a_photo_that_has_nothing_to_choose_from() {
    let (_tmp, root) = folder(4);
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        None,
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    pick(&mut h, &[0]);
    open_and_name(&mut h);
    h.state_mut().viewer.as_mut().unwrap().go(2);
    h.step();
    h.key_press(Key::Num2);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.marks(&v.lib.photos[2]).rating, 2);
}

/// Audit: the window must not slow down with the size of the cull.
#[test]
#[ignore = "a stopwatch: run by hand"]
fn how_long_a_frame_takes_with_three_thousand_picks() {
    let (_tmp, root) = folder(3000);
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        None,
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.mark_shown(imai_cull::book::Edit::Decide(Some(Decision::Pick)));
    let rows = v.name_rows();
    for r in rows.iter() {
        v.names
            .confirm(&r.ids, imai_app::naming::Name::typed("Frog"));
    }
    let time = |h: &mut Harness<'_, ImaiApp>| {
        let mut t: Vec<Duration> = (0..21)
            .map(|_| {
                let t = std::time::Instant::now();
                h.step();
                t.elapsed()
            })
            .collect();
        t.sort();
        t[10]
    };
    h.step();
    h.key_press(Key::Escape);
    h.step();
    let closed = time(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().open_names(&ctx);
    let open = time(&mut h);
    println!(
        "FRAME closed {closed:?}, open {open:?}, rows {}",
        rows.len()
    );
}

/// With the real models and real photos: set `IMAI_NAMING_PHOTOS` to a folder of photos, and
/// have the models installed (`ORT_DYLIB_PATH` names ONNX Runtime when it is elsewhere).
#[test]
#[ignore = "needs the model pack and ONNX Runtime"]
fn real_photos_are_named_by_the_real_models() {
    let root = PathBuf::from(std::env::var_os("IMAI_NAMING_PHOTOS").unwrap());
    let before = snapshot(&root);
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        None,
        imai_app::naming::ModelsFrom::default(),
    );
    wait_ready(&mut h);
    let n = h.state().viewer.as_ref().unwrap().len();
    pick(&mut h, &(0..n).collect::<Vec<_>>());
    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    h.step();
    let ctx = h.ctx.clone();
    h.state_mut().name_picks(&ctx, false);
    let v = |h: &Harness<'_, ImaiApp>| h.state().viewer.as_ref().unwrap().names.is_running();
    while v(&h) {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    let names = &h.state().viewer.as_ref().unwrap().names;
    assert_eq!(names.problem, None);
    assert!(names.list.as_ref().is_some_and(|l| !l.is_empty()));
    for i in 0..n {
        let e = entry(&h, i).unwrap();
        let name = &h.state().viewer.as_ref().unwrap().lib.photos[i].name;
        println!("{name}: {:?} {}", e.outcome, e.info());
    }
    assert_eq!(snapshot(&root), before);
}
