// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The end of a cull: saved by itself, Field Notes, and the question whether to sort, with
//! pretend models (bright photos are surely a Magpie-Robin).

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use common::models::{Fake, from};
use common::{harness_with, pump, wait_ready};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::app::finish::Step;
use imai_app::picker::Purpose;
use imai_app::session::Decision;

fn shoot(at: &Path, name: &str) -> PathBuf {
    let root = at.join(name);
    std::fs::create_dir_all(&root).unwrap();
    for i in 1..=4 {
        let grey = if i == 2 { 20 } else { 230 };
        let bytes = imai_raw::fixtures::plain_jpeg(96, 96, [grey; 3]);
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), bytes).unwrap();
    }
    root
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let all = std::fs::read_dir(root).unwrap().flatten();
    all.map(|e| {
        let m = e.metadata().unwrap().modified().unwrap();
        (e.path(), (std::fs::read(e.path()).unwrap(), m))
    })
    .collect()
}

fn app(root: &Path, settings: &Path) -> Harness<'static, ImaiApp> {
    let models = from(&Arc::new(Fake::default()));
    let mut h = harness_with(egui::Theme::Dark, Some(root), Some(settings), models);
    wait_ready(&mut h);
    h
}

fn decide(h: &mut Harness<'_, ImaiApp>, what: &[Decision]) {
    for (i, d) in what.iter().enumerate() {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        v.decide(Some(*d), false);
        h.step();
    }
}

fn wait(h: &mut Harness<'_, ImaiApp>, time: Duration) {
    let begun = Instant::now();
    while begun.elapsed() < time {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn asks(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| h.state().finish_step() == Some(Step::Ask));
    h.step();
    h.step();
}

/// Every photo below a folder, by its path in it.
fn photos(dir: &Path) -> Vec<String> {
    fn walk(at: &Path, root: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), root, out);
            } else if e.path().extension().is_some_and(|x| x == "JPG") {
                let rel = e.path().strip_prefix(root).unwrap().to_path_buf();
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

use Decision::{Pick, Reject};

#[test]
fn saved_told_and_sorted_without_asking_for_each_step() {
    let tmp = tempfile::tempdir().unwrap();
    let root = shoot(tmp.path(), "Kabini");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(&root, settings.path());

    decide(&mut h, &[Pick, Pick, Reject]);
    // Asked once, on the first pick.
    assert_eq!(h.state().picker_purpose(), Some(Purpose::Home));
    h.key_press(Key::Escape);
    h.step();
    h.state_mut().set_keepers_home(&home);
    wait(&mut h, Duration::from_secs(2));
    assert_eq!(h.state().finish_step(), None, "one photo is still open");

    decide(&mut h, &[Pick, Pick, Reject, Pick]);
    assert_eq!(h.state().finish_step(), None, "it may be taken back");
    pump(&mut h, |h| h.state().is_notes_open());
    h.step();
    h.step();
    h.get_by_label_contains("Done. 3 keepers are saved and checked in");
    let out = home.join("Kabini");
    assert_eq!(
        photos(&out),
        [
            "Picks/DSC_0001.JPG",
            "Picks/DSC_0002.JPG",
            "Picks/DSC_0004.JPG"
        ]
    );
    assert!(h.state().summary().is_none(), "no window to close for it");

    h.key_press(Key::Escape);
    asks(&mut h);
    h.get_by_label("Start sorting").click();
    h.step();
    pump(&mut h, |h| h.state().finish_step() == Some(Step::Sorted));
    h.state_mut().wait_writes(Duration::from_secs(20));
    let sorted = photos(&out);
    assert!(
        sorted.contains(&"Picks/Birds/Oriental Magpie-Robin/DSC_0001.JPG".to_owned()),
        "{sorted:?}"
    );
    assert!(
        sorted.contains(&"Picks/Birds/To name/DSC_0002.JPG".to_owned()),
        "{sorted:?}"
    );
    assert_eq!(sorted.len(), 3);

    // The unsure one is named by hand, and goes to its folder by itself.
    h.step();
    h.step();
    assert!(!h.state().names_open());
    h.get_by_label("Name the last one").click();
    h.step();
    h.step();
    assert!(h.state().names_open());
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 1, "at what is left");
    h.key_press(Key::Num1);
    h.step();
    pump(&mut h, |h| {
        !h.state().is_saving() && h.state().finish_step() == Some(Step::Sorted)
    });
    assert!(!h.state().names_open(), "nothing is left to name");
    h.state_mut().wait_writes(Duration::from_secs(20));
    assert!(
        photos(&out).iter().all(|p| !p.contains("To name")),
        "{:?}",
        photos(&out)
    );
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before);
}

#[test]
fn one_who_only_culls_stops_there_and_the_next_shoot_is_not_asked_about() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    // Cards name every folder alike.
    let first = shoot(&tmp.path().join("a"), "100NCZ_8");
    let second = shoot(&tmp.path().join("b"), "100NCZ_8");

    let mut h = app(&first, settings.path());
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    decide(&mut h, &[Pick, Reject, Reject, Reject]);
    pump(&mut h, |h| h.state().is_notes_open());
    h.key_press(Key::Escape);
    asks(&mut h);
    h.get_by_label("Stop here").click();
    h.step();
    h.step();
    assert_eq!(h.state().finish_step(), None);
    // Not again, whatever is changed.
    decide(&mut h, &[Pick, Pick]);
    wait(&mut h, Duration::from_secs(3));
    assert_eq!(h.state().finish_step(), None);
    assert!(!h.state().names_open() && !h.state().is_notes_open());

    h.state_mut().open_path(second);
    wait_ready(&mut h);
    decide(&mut h, &[Reject, Reject, Reject, Reject]);
    pump(&mut h, |h| h.state().is_notes_open());
    h.step();
    h.get_by_label_contains("No photo was picked");
    h.key_press(Key::Escape);
    wait(&mut h, Duration::from_millis(500));
    assert_eq!(h.state().finish_step(), None, "nothing to sort");
    assert_eq!(h.state().picker_purpose(), None);
    h.state_mut().open_path(first);
    wait_ready(&mut h);
    wait(&mut h, Duration::from_secs(3));
    assert_eq!(h.state().finish_step(), None, "it was finished before");
    h.state_mut().finish();
    assert_eq!(photos(&home.join("100NCZ_8")).len(), 2);
    assert!(home.join("100NCZ_8 (2)").is_dir());
    assert_eq!(photos(&home.join("100NCZ_8 (2)")).len(), 0);
}

#[test]
fn save_keepers_finishes_a_cull_with_photos_left_open() {
    let tmp = tempfile::tempdir().unwrap();
    let root = shoot(tmp.path(), "Valparai");
    let home = tmp.path().join("Keepers");
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(&root, settings.path());
    // The drive is not there: the marks are kept, nothing is made up for it.
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    decide(&mut h, &[Pick]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.step();
    pump(&mut h, |h| h.state().finish_step().is_none());
    h.get_by_label_contains("is not available");
    assert!(!home.exists());

    std::fs::create_dir(&home).unwrap();
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.step();
    pump(&mut h, |h| h.state().is_notes_open());
    h.key_press(Key::Escape);
    asks(&mut h);
    h.key_press(Key::Escape);
    h.step();
    assert_eq!(h.state().finish_step(), None);
    assert_eq!(photos(&home.join("Valparai")), ["Picks/DSC_0001.JPG"]);
    h.state_mut().finish();
}

#[test]
fn field_notes_lead_on_to_sorting_and_sorting_can_be_resumed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = shoot(tmp.path(), "Kabini");
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(&root, settings.path());
    h.state_mut().set_keepers_home(&home);
    decide(&mut h, &[Pick, Pick, Reject, Pick]);
    pump(&mut h, |h| h.state().is_notes_open());
    pump(&mut h, |h| {
        h.query_by_label("Continue to sorting").is_some()
    });
    h.get_by_label("Continue to sorting").click();
    h.step();
    h.step();
    assert!(!h.state().is_notes_open());
    // First of all: where?
    h.get_by_label("Where were they taken?");
    h.get_by_label("Start sorting").click();
    h.step();
    assert!(h.state().names_open());
    pump(&mut h, |h| h.state().finish_step() == Some(Step::Sorted));
    h.state_mut().wait_writes(Duration::from_secs(20));
    h.step();
    h.step();
    h.get_by_label("Name the last one").click();
    h.step();
    h.step();

    // Settings are in front of the names, which are there again afterwards.
    let names = |h: &Harness<'_, ImaiApp>| h.query_by_label("Name again").is_some();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    h.step();
    h.step();
    assert!(h.query_by_label("Bursts and suggestions").is_some());
    assert!(!names(&h), "in front of Settings");
    assert!(h.state().names_open());
    h.key_press(Key::Escape);
    h.step();
    h.step();
    assert!(names(&h));

    // Closed with one moment not named: the status bar says so and leads back to it.
    h.key_press(Key::Escape);
    h.step();
    pump(&mut h, |h| h.state().finish_step() == Some(Step::Sorted));
    h.step();
    h.step();
    h.get_by_label("Go on later").click();
    h.step();
    h.step();
    assert!(!h.state().names_open());
    h.state_mut().viewer.as_mut().unwrap().go(3);
    h.step();
    h.get_by_label("Resume sorting: 1 to name").click();
    h.step();
    h.step();
    h.get_by_label("Name the last one").click();
    h.step();
    h.step();
    assert!(h.state().names_open());
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 1, "at what is left");
    h.key_press(Key::Num1);
    h.step();
    let out = home.join("Kabini");
    pump(&mut h, |_| {
        photos(&out).iter().all(|p| !p.contains("To name"))
    });
    pump(&mut h, |h| h.state().finish_step() == Some(Step::Sorted));
    h.step();
    h.step();
    h.get_by_label("Look over each species");
    h.get_by_label("Accept all as they are").click();
    h.step();
    pump(&mut h, |h| h.query_by_label("Finish").is_some());
    h.get_by_label("Finish").click();
    h.step();
    h.step();
    assert!(h.query_by_label_contains("Resume sorting").is_none());
}

/// The app is built able to copy, paste and open links on every system. Tests hand events in
/// themselves, so without this nothing would notice.
#[test]
fn the_window_has_a_clipboard_and_opens_links() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    let all = std::fs::read_to_string(root).unwrap();
    let line = all.lines().find(|l| l.starts_with("eframe =")).unwrap();
    for feature in ["\"clipboard\"", "\"links\""] {
        assert!(line.contains(feature), "{feature} is missing: {line}");
    }
}
