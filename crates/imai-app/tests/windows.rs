// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the owner met on 29 December 2026: the import's folders per day opened empty, boxes of
//! different sizes, Settings in a small window, folders that could not be made or renamed, and a
//! card that had to be read before culling.

#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::models::{Fake, from};
use common::{harness, harness_with, make_folder, pump, wait_read, wait_ready};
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
    click(&mut h, "Import");
    pump(&mut h, |h| has(h, "Start culling"));
    click(&mut h, "Start culling");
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
    pump(&mut h, |h| has(h, "No RAW files in this folder"));
    click(&mut h, "Choose another folder…");
    assert!(h.state().picker_purpose().is_some());
}

/// A card is copied first, all of it, by kind; then the folder with the copies is offered.
#[test]
fn a_card_is_imported_and_never_culled_itself() {
    let f = make_folder(12);
    std::fs::write(f.root.join("NC_FLLST.DAT"), b"list").unwrap();
    std::fs::write(f.root.join("._clip.MOV"), b"a Mac's own").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("Work");
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    // Opened as if it were any folder: it is a card, so the import comes up for it instead.
    h.state_mut().is_card = |p| p.ends_with("DCIM");
    h.state_mut().open_path(f.root.clone());
    pump(&mut h, |h| h.state_mut().import_window().is_some());
    h.run_steps(3);
    assert!(h.state().viewer.is_none(), "never culled from the card");
    let w = h.state_mut().import_window().unwrap();
    assert_eq!(w.card.as_deref(), Some(f.root.as_path()));
    // First safe, then culled: that is what it comes up with.
    assert!(w.only);
    w.only = false;
    w.set_folder(imai_app::import::Target::Working, work.clone());
    w.date_folders = true;
    h.run_steps(2);
    click(&mut h, "Import");
    pump(&mut h, |h| has(h, "Start culling"));
    assert!(has(&h, "Your photos are here:"));
    let files = |d: &str| -> Vec<String> {
        let dir = std::fs::read_dir(work.join(d)).unwrap();
        dir.map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    let videos = files("Videos");
    assert!(
        videos.len() == 1 && videos[0].ends_with("_clip.MOV"),
        "{videos:?}"
    );
    assert_eq!(files("Others"), ["NC_FLLST.DAT"]);
    // The next page is the culling, of the copies.
    click(&mut h, "Start culling");
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert!(v.lib.root.starts_with(&work));
    assert_eq!(v.lib.photos.len(), f.photos);
}

/// A card put in is offered for import by itself, but does not come between a cull.
#[test]
fn a_card_put_in_opens_the_import() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().card_found(Some(f.root.clone()));
    h.run_steps(3);
    let card = h.state_mut().import_window().unwrap().card.clone();
    assert_eq!(card.as_deref(), Some(f.root.as_path()));

    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.state_mut().card_found(Some(f.root.clone()));
    h.run_steps(3);
    assert!(h.state_mut().import_window().is_none());
    assert!(has(&h, "Card found: back it up or import it"));
    h.state_mut().card_found(None);
    h.run_steps(3);
    assert!(!has(&h, "Card found: back it up or import it"));
}

/// The folder is read first, then the photos are shown, in their order.
#[test]
fn photos_are_shown_once_the_folder_is_read() {
    let f = make_folder(300);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    let mut seen = false;
    pump(&mut h, |h| {
        let Some(ready) = h.state().viewer.as_ref().map(|v| v.ready) else {
            return false;
        };
        if !ready && has(h, "Reading your photos") {
            seen = true;
            h.key_press(Key::P);
        }
        ready
    });
    h.run_steps(3);
    assert!(!has(&h, "Reading your photos"));
    // Nothing was decided about a photo that could not be seen yet.
    if seen {
        assert_eq!(h.state().viewer.as_ref().unwrap().decided().0, 0);
    }
}

#[test]
fn skipped_files_are_told_once_with_an_ok() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_read(&mut h);
    h.run_steps(3);
    assert!(has(&h, "1 file was skipped"));
    click(&mut h, "OK");
    assert!(!has(&h, "1 file was skipped"));
    h.run_steps(5);
    assert!(!has(&h, "1 file was skipped"));
}

/// The boxes from choosing a folder to the end of the cull: one size, one place.
#[test]
fn the_boxes_have_one_size_and_place() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_read(&mut h);
    h.run_steps(5);
    let rect = |h: &Harness<'_, ImaiApp>, id: egui::Id| h.ctx.memory(|m| m.area_rect(id)).unwrap();
    let title = |t: &str| imai_app::app::window_id(t);
    let skipped = rect(&h, title("1 file was skipped"));
    click(&mut h, "OK");
    h.state_mut().open_import();
    h.run_steps(5);
    let import = rect(&h, title("Import or back up"));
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

/// As Imai starts for the user: no test's own settings.
fn as_installed(open: &Path) -> Harness<'static, ImaiApp> {
    let options = imai_app::app::AppOptions {
        reduced_motion: true,
        open: Some(open.to_path_buf()),
        splash: true,
        ..imai_app::app::AppOptions::default()
    };
    Harness::builder()
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()))
}

/// Imai culls RAW files. The only JPEGs that are photos of their own are the frames of a
/// pre-capture burst, which the camera saves in no other way.
#[test]
fn only_raw_files_are_culled() {
    let f = make_folder(30);
    let mut h = as_installed(&f.root);
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.lib.photos.len(), f.photos);
    let jpegs = v.lib.photos.iter();
    let jpegs = jpegs.filter(|p| p.kind == imai_app::library::Kind::Jpeg);
    let pre = |p: &&imai_app::library::Photo| p.meta.as_ref().is_some_and(|m| m.pre_capture);
    assert_eq!(jpegs.clone().count(), f.pre_capture);
    assert!(jpegs.clone().all(|p| pre(&p)));

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("A.JPG"), imai_raw::fixtures::jpeg(64, 48)).unwrap();
    let mut h = as_installed(tmp.path());
    pump(&mut h, |h| has(h, "No RAW files in this folder"));
    assert!(h.state().viewer.as_ref().unwrap().lib.photos.is_empty());
}

#[test]
fn the_splash_names_its_maker_and_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = as_installed(tmp.path());
    h.step();
    assert!(has(&h, "Built for personal use by Varun Marimuthu"));
    pump(&mut h, |h| {
        !has(h, "Built for personal use by Varun Marimuthu")
    });
    // Or at once, at a key.
    let mut h = as_installed(tmp.path());
    h.step();
    h.key_press(Key::Space);
    h.step();
    h.step();
    assert!(!has(&h, "Built for personal use by Varun Marimuthu"));
}

/// A backup has nothing to do with culling; but it ends by saying where the photos are and asking
/// whether to cull them. Faces were looked for meanwhile, and are not looked for again.
#[test]
fn a_card_is_only_backed_up_and_then_culling_is_offered() {
    let f = make_folder(8);
    let tmp = tempfile::tempdir().unwrap();
    let (keep, home) = (tmp.path().join("Cards"), tmp.path().join("settings"));
    let fake = std::sync::Arc::new(Fake {
        head: true,
        ..Fake::default()
    });
    let mut h = harness_with(egui::Theme::Dark, None, Some(&home), from(&fake));
    h.run_steps(2);
    h.state_mut().open_backup();
    {
        let w = h.state_mut().import_window().unwrap();
        assert!(w.only);
        w.set_folder(imai_app::import::Target::Card, f.root.clone());
        w.set_folder(imai_app::import::Target::Keep, keep.clone());
    }
    h.run_steps(2);
    assert!(!has(&h, "Names"), "nothing is renamed");
    click(&mut h, "Back up");
    pump(&mut h, |h| has(h, "Start culling"));
    assert!(has(&h, "Everything is safe. Do you want to cull them now?"));
    for b in ["Sort by species", "Show the folder", "Not now"] {
        h.get_by_role_and_label(Role::Button, b);
    }
    let dir = h.state_mut().import_window().unwrap().imported_folder();
    let dir = dir.unwrap();
    assert!(dir.starts_with(&keep), "{dir:?}");
    // The same names as on the card.
    for e in std::fs::read_dir(&f.root).unwrap() {
        let e = e.unwrap();
        assert!(dir.join(e.file_name()).exists(), "{:?}", e.file_name());
    }
    pump(&mut h, |h| {
        let (done, all) = h.state_mut().looked_ahead();
        all > 0 && done == all
    });
    h.run_steps(3);
    click(&mut h, "Start culling");
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert!(v.lib.root.starts_with(&keep));
    assert_eq!(v.lib.photos.len(), f.photos);
    h.state_mut().finish();
    let s = std::fs::read_to_string(home.join("settings.json")).unwrap();
    let s: serde_json::Value = serde_json::from_str(&s).unwrap();
    assert_eq!(s["import_only_back_up"], true);
    assert_eq!(s["card_backups"], keep.to_string_lossy().as_ref());
}

/// Only when asked for: the card itself can be culled, and is only read.
#[test]
fn a_card_can_be_culled_without_a_copy_if_the_user_says_so() {
    let f = make_folder(6);
    let all = |d: &Path| -> std::collections::BTreeMap<_, _> {
        let d = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path());
        d.filter(|p| p.is_file())
            .map(|p| (p.clone(), std::fs::read(p).unwrap()))
            .collect()
    };
    let before = all(&f.root);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().is_card = |p| p.ends_with("DCIM");
    h.state_mut().open_path(f.root.clone());
    pump(&mut h, |h| h.state_mut().import_window().is_some());
    h.run_steps(3);
    click(&mut h, "Cull from the card, without a copy");
    wait_ready(&mut h);
    assert!(h.state_mut().import_window().is_none());
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.lib.photos.len(), f.photos);
    h.state_mut().finish();
    assert_eq!(all(&f.root), before);
}

/// Any folder can be backed up too, under its own name. That is all it is: nothing is looked for
/// in it, and culling is not offered.
#[test]
fn a_folder_is_only_backed_up() {
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("Tadoba 2025");
    std::fs::create_dir_all(from.join("sub")).unwrap();
    std::fs::create_dir_all(from.join("System Volume Information")).unwrap();
    std::fs::write(from.join("System Volume Information/x"), b"x").unwrap();
    std::fs::write(from.join("sub/a.txt"), b"text").unwrap();
    std::fs::write(from.join("b.jpg"), b"not really").unwrap();
    let keep = tmp.path().join("Backups");
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().open_backup();
    let w = h.state_mut().import_window().unwrap();
    w.set_folder(imai_app::import::Target::Card, from);
    w.set_folder(imai_app::import::Target::Keep, keep.clone());
    h.run_steps(2);
    assert!(!has(&h, "Cull from the card, without a copy"));
    click(&mut h, "Back up");
    pump(&mut h, |h| has(h, "Back up another"));
    assert!(!has(&h, "Start culling"));
    assert!(keep.join("Tadoba 2025/sub/a.txt").is_file());
    assert!(keep.join("Tadoba 2025/b.jpg").is_file());
    assert!(!keep.join("Tadoba 2025/System Volume Information").exists());
    assert_eq!(h.state_mut().looked_ahead(), (0, 0));
}

/// A box over the photo: keys meant for it decide nothing behind it, and Escape closes it. A
/// folder being written to keeps its name.
#[test]
fn nothing_is_decided_behind_a_box() {
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let decided = |h: &mut Harness<'_, ImaiApp>| h.state_mut().viewer.as_mut().unwrap().decided().1;
    h.state_mut().open_backup();
    h.run_steps(2);
    for key in [egui::Key::P, egui::Key::X, egui::Key::K, egui::Key::Enter] {
        h.key_press(key);
        h.run_steps(2);
        assert_eq!(decided(&mut h), 0, "{key:?}");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state_mut().import_window().is_none());
    h.key_press(egui::Key::P);
    h.run_steps(2);
    assert_eq!(decided(&mut h), 1);
}
