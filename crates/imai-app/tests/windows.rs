// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the owner met on 29 December 2026: the import's folders per day opened empty, boxes of
//! different sizes, Settings in a small window, folders that could not be made or renamed, and a
//! card that had to be read before culling.

#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{harness, make_folder, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;

fn settings(dir: &Path, json: &serde_json::Value) {
    std::fs::write(dir.join("settings.json"), json.to_string()).unwrap();
}

fn click(h: &mut Harness<'_, ImaiApp>, button: &str) {
    h.get_by_role_and_label(Role::Button, button)
        .click_accesskit(); // also below the fold
    h.run_steps(3);
}

fn has(h: &Harness<'_, ImaiApp>, label: &str) -> bool {
    h.query_all_by_label(label).count() > 0
}

fn open_settings(h: &mut Harness<'_, ImaiApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run_steps(3);
}

/// The log of that day: 8,180 photos imported into a folder for each day, then "photos=0
/// skipped=2" when that folder was opened to cull them.
#[test]
fn a_folder_that_files_photos_by_day_opens_with_all_of_them() {
    let f = make_folder(6);
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("Work");
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().open_import();
    {
        let w = h.state_mut().import_window().unwrap();
        w.set_folder(imai_app::import::Target::Card, f.root.clone());
        w.set_folder(imai_app::import::Target::Working, work.clone());
        w.date_folders = true;
    }
    h.run_steps(2);
    click(&mut h, "Only import");
    pump(&mut h, |h| has(h, "Cull the imported photos"));
    click(&mut h, "Cull the imported photos");
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    // Photos in the folders inside; Imai's own two lists are not "skipped files".
    assert_eq!(v.lib.photos.len(), f.photos);
    let skipped: Vec<_> = v.lib.skipped.iter().map(|s| s.rel.as_str()).collect();
    assert!(
        skipped.iter().all(|s| s.contains(".NEF")),
        "only the broken photo: {skipped:?}"
    );
}

#[test]
fn a_folder_with_no_photos_at_all_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("a/b")).unwrap();
    let mut h = harness(egui::Theme::Dark, Some(tmp.path()), None);
    pump(&mut h, |h| has(h, "No photos in this folder"));
    click(&mut h, "Choose another folder…");
    assert!(h.state().picker_purpose().is_some());
}

/// Culling starts at once, straight from the card, and the import goes on behind.
#[test]
fn culling_starts_while_the_card_is_imported() {
    let f = make_folder(30);
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("Work");
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().open_import();
    {
        let w = h.state_mut().import_window().unwrap();
        w.set_folder(imai_app::import::Target::Card, f.root.clone());
        w.set_folder(imai_app::import::Target::Working, work.clone());
    }
    h.run_steps(2);
    click(&mut h, "Import and start culling");
    wait_ready(&mut h);
    assert_eq!(h.state().viewer.as_ref().unwrap().len(), f.photos);
    assert!(!has(&h, "Import from a card"), "out of the way");
    h.key_press(Key::Escape); // the list of skipped files
    h.run_steps(2);
    h.key_press(Key::P);
    h.run_steps(2);
    assert_eq!(h.state().viewer.as_ref().unwrap().decided().0, 1);
    pump(&mut h, |h| {
        !h.state_mut().import_window().is_some_and(|w| w.running())
    });
    h.run_steps(2);
    let r = h.state_mut().import_window().unwrap();
    let r = r.report().unwrap().as_ref().unwrap();
    assert!(r.all_verified() && r.imported >= f.photos, "{r:?}");
    // The status bar says so, and brings the window back.
    let line = h.state_mut().import_window().unwrap().in_short().unwrap().0;
    assert!(line.starts_with("Import done"), "{line}");
    h.get_by_label(&line).click();
    h.run_steps(3);
    assert!(has(&h, "Import from a card"));
}

#[test]
fn skipped_files_are_told_once_with_an_ok() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.run_steps(3);
    assert!(has(&h, "2 files were skipped"));
    click(&mut h, "OK");
    assert!(!has(&h, "2 files were skipped"));
    h.run_steps(5);
    assert!(!has(&h, "2 files were skipped"));
}

/// The boxes from choosing a folder to the end of the cull: one size, one place.
#[test]
fn the_boxes_have_one_size_and_place() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.run_steps(5);
    let rect = |h: &Harness<'_, ImaiApp>, id: egui::Id| h.ctx.memory(|m| m.area_rect(id)).unwrap();
    let title = |t: &str| imai_app::app::window_id(t);
    let skipped = rect(&h, title("2 files were skipped"));
    click(&mut h, "OK");
    h.state_mut().open_import();
    h.run_steps(5);
    let import = rect(&h, title("Import from a card"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.run_steps(5);
    let chooser = rect(&h, title("Open folder"));
    h.key_press(Key::Escape);
    open_settings(&mut h);
    click(&mut h, "Save settings");
    h.run_steps(3);
    let saved = rect(&h, title("Settings saved"));
    let near = |a: egui::Rect, b: egui::Rect| {
        (a.min - b.min).length() < 2.0 && (a.max - b.max).length() < 2.0
    };
    for (name, r) in [("import", import), ("chooser", chooser), ("saved", saved)] {
        assert!(near(skipped, r), "{name}: {r:?}, not {skipped:?}");
    }
    assert!(h.ctx.content_rect().contains_rect(skipped));
}

#[test]
fn settings_fill_the_window_and_saving_asks_to_go_back() {
    let f = make_folder(4);
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(dir.path()));
    wait_ready(&mut h);
    h.run_steps(3);
    click(&mut h, "OK");
    open_settings(&mut h);
    // Boxes from the left edge to the right one.
    let left = h.get_by_label("Appearance").rect().min.x;
    let right = h.get_by_label("Image editors").rect().min.x;
    assert!(left < 60.0 && right > 1280.0 / 2.0, "{left} {right}");
    // The photo cannot be seen, so no key decides it.
    h.key_press(Key::P);
    h.run_steps(2);
    assert_eq!(h.state().viewer.as_ref().unwrap().decided().0, 0);

    h.get_by_label("Move to the next photo after a decision")
        .click();
    h.run_steps(3);
    click(&mut h, "Undo changes");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(3);
    assert!(has(&h, "Settings saved"));
    click(&mut h, "Stay here");
    assert!(!has(&h, "Settings saved"));
    assert!(has(&h, "Save settings"), "still there");
    click(&mut h, "Save settings");
    click(&mut h, "Close Settings");
    assert!(!has(&h, "Save settings"), "back to the photos");
    h.key_press(Key::P);
    h.run_steps(2);
    assert_eq!(h.state().viewer.as_ref().unwrap().decided().0, 1);
    h.state_mut().finish();
    assert!(dir.path().join("settings.json").exists());
}

#[test]
fn show_all_panels_brings_everything_back_at_its_usual_size() {
    let f = make_folder(4);
    let dir = tempfile::tempdir().unwrap();
    settings(
        dir.path(),
        &serde_json::json!({
            "show_filmstrip": false, "side_share": 0.45, "strip_share": 0.35,
            "panels": {
                "info": {"open": false, "collapsed": false},
                "histogram": {"open": true, "collapsed": true},
                "close-up": {"open": false, "collapsed": true},
            },
        }),
    );
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(dir.path()));
    wait_ready(&mut h);
    open_settings(&mut h);
    click(&mut h, "Show all panels");
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.state_mut().finish();
    let text = std::fs::read(dir.path().join("settings.json")).unwrap();
    let s: serde_json::Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(s["show_filmstrip"], true);
    for p in s["panels"].as_object().unwrap().values() {
        assert!(p["open"] == true && p["collapsed"] == false, "{p}");
    }
    assert!((s["side_share"].as_f64().unwrap() - 0.25).abs() < 1e-3);
    assert!((s["strip_share"].as_f64().unwrap() - 0.14).abs() < 1e-3);
}

/// The keepers' chooser makes a folder, renames it and takes it.
#[test]
fn folders_are_made_renamed_and_taken_in_the_chooser() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("Older")).unwrap();
    settings(
        dir.path(),
        &serde_json::json!({ "keepers_home": home.path().to_string_lossy() }),
    );
    let mut h = harness(egui::Theme::Dark, None, Some(dir.path()));
    h.run_steps(3);
    open_settings(&mut h);
    click(&mut h, "Change…");
    pump(&mut h, |h| has(h, "Older"));

    click(&mut h, "New folder");
    // The buttons below stay in sight, also with the row for the name, in the smallest window.
    for size in [[1280.0, 800.0], [960.0, 600.0]] {
        h.set_size(size.into());
        h.run_steps(4);
        let area = h
            .ctx
            .memory(|m| m.area_rect(imai_app::app::window_id("Where should your keepers go?")))
            .unwrap();
        let save = h.get_by_role_and_label(Role::Button, "Save here").rect();
        assert!(area.contains_rect(save), "{save:?} in {area:?}");
    }
    h.get_by_label("Name of the new folder").type_text("Kabini");
    h.run_steps(2);
    click(&mut h, "Make it");
    pump(&mut h, |h| has(h, "Kabini"));
    assert!(home.path().join("Kabini").is_dir());

    // A name that is taken is refused, in words, and can be changed.
    h.key_press(Key::F2);
    h.run_steps(3);
    let field = "New name for “Kabini”";
    h.get_by_label(field).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label(field).type_text("Older");
    h.run_steps(2);
    click(&mut h, "Rename it");
    pump(&mut h, |h| {
        h.query_by_label("There is a “Older” here already.")
            .is_some()
    });
    h.get_by_label(field).type_text(" 2");
    h.run_steps(2);
    click(&mut h, "Rename it");
    pump(&mut h, |h| has(h, "Older 2"));
    assert!(home.path().join("Older 2").is_dir());
    assert!(!home.path().join("Kabini").exists());

    // The folder just named is the one taken, as in Windows.
    click(&mut h, "Save here");
    let t = Instant::now();
    h.state_mut().finish();
    assert!(t.elapsed() < Duration::from_mins(1));
    let s = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(s.contains("Older 2"), "{s}");
}

/// Where photos come from, there is nothing to make or rename with.
#[test]
fn the_card_is_only_ever_looked_at() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.run_steps(3);
    assert!(!has(&h, "New folder"));
    assert!(!has(&h, "Rename"));
    drop(f);
}
