// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the owner met on 29 December 2026: folders per day opened empty, boxes of
//! different sizes, Settings in a small window, folders that could not be made or renamed, and a
//! card that had to be read before culling.

#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{harness, make_folder, pump, wait_read, wait_ready};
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

/// The log of that day: 8,180 photos in a folder for each day, then "photos=0 skipped=2" when the
/// folder around them was opened to cull them.
#[test]
fn a_folder_that_files_photos_by_day_opens_with_all_of_them() {
    let f = make_folder(6);
    let tmp = tempfile::tempdir().unwrap();
    let day = tmp.path().join("2026-12-28");
    std::fs::create_dir(&day).unwrap();
    for e in std::fs::read_dir(&f.root).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), day.join(e.file_name())).unwrap();
    }
    let mut h = harness(egui::Theme::Dark, Some(tmp.path()), None);
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.lib.photos.len(), f.photos);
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

/// A card in `DCIM` of a folder of its own, and a place for the keepers.
fn card(
    photos: usize,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    usize,
) {
    let f = make_folder(photos);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("card/DCIM/100NZ8__");
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&f.root).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    let home = tmp.path().join("Keepers");
    std::fs::create_dir(&home).unwrap();
    (tmp, dir, home, f.photos)
}

/// Every file below `dir`, its bytes and when it was changed.
fn everything(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, (Vec<u8>, String)> {
    let mut all = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let when = format!("{:?}", p.metadata().unwrap().modified().unwrap());
        if p.is_dir() {
            all.extend(everything(&p));
            all.insert(p, (Vec::new(), when));
        } else {
            all.insert(p.clone(), (std::fs::read(&p).unwrap(), when));
        }
    }
    all
}

fn in_a_card(p: &Path) -> bool {
    p.ancestors().any(|a| a.ends_with("card"))
}

/// However a card is opened, the warning and the promise come first; then the card itself is
/// culled, only the keepers are copied, and nothing on the card is any different.
#[test]
fn a_card_is_culled_after_a_warning_and_is_left_as_it_was() {
    let (tmp, dir, home, photos) = card(6);
    let top = tmp.path().join("card");
    let before = everything(&top);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().is_card = in_a_card;
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.state_mut().open_path(dir.clone());
    pump(&mut h, |h| h.state().asks_about_card().is_some());
    h.run_steps(3);
    assert!(
        h.state().viewer.is_none(),
        "not before the user has read it"
    );
    for title in ["Before you begin", "Your card is safe"] {
        assert!(has(&h, title), "{title}");
    }
    click(&mut h, "Cancel");
    assert!(h.state().asks_about_card().is_none() && h.state().viewer.is_none());

    h.state_mut().card_found(Some(top.clone()));
    h.state_mut().cull_from_card();
    h.run_steps(3);
    assert_eq!(h.state().asks_about_card(), Some(top.as_path()));
    click(&mut h, "Start culling from the card");
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.lib.photos.len(), photos);
    assert!(v.removable, "read as a card that can be pulled out");
    assert_eq!(v.mode, imai_raw::ReadMode::Copied);
    assert!(h.state().settings.last_input.is_none());

    // One kept, one rejected, one left.
    h.key_press(Key::P);
    h.run_steps(3);
    h.key_press(Key::X);
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.state_mut().wait_writes(Duration::from_secs(20));
    h.state_mut().finish();
    let copied = everything(&home);
    let raws = copied
        .keys()
        .filter(|p| p.extension().is_some_and(|e| e == "NEF"))
        .count();
    assert_eq!(raws, 1, "{:?}", copied.keys());
    assert_eq!(everything(&top), before);
}

/// Keepers are never put on the card, wherever on it: nothing at all is written there.
#[test]
fn keepers_cannot_go_to_the_card() {
    let (tmp, dir, _, _) = card(4);
    let top = tmp.path().join("card");
    let before = everything(&top);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().open_from_card(dir);
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    for place in ["Keepers", "PRIVATE/a/b", "."] {
        h.state_mut().start_save(&ctx, &top.join(place));
        pump(&mut h, |h| {
            !h.state().viewer.as_ref().unwrap().cull.is_attaching()
        });
        let c = &h.state().viewer.as_ref().unwrap().cull;
        assert!(c.output().is_none(), "{place}");
        let why = c.output_error.as_ref().unwrap();
        assert!(why.contains("writes nothing on cards"), "{why}");
        assert_eq!(everything(&top), before, "{place}");
    }
}

/// Every card has the same drive letter. The next one starts afresh, with a folder of its own;
/// the one before finds its marks and its folder again when it is back.
#[test]
fn a_second_card_at_the_same_place_is_another_shoot() {
    let (tmp, dir, home, photos) = card(6);
    let top = tmp.path().join("card");
    let settings = tmp.path().join("settings");
    let other = tmp.path().join("other");
    let cull = |keep: Option<Key>| {
        let mut h = harness(egui::Theme::Dark, None, Some(&settings));
        h.run_steps(2);
        h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
        h.state_mut().open_from_card(top.clone());
        wait_ready(&mut h);
        pump(&mut h, |h| {
            !h.state().viewer.as_ref().unwrap().cull.is_attaching()
        });
        let found = h.state_mut().viewer.as_mut().unwrap().decided().1;
        if let Some(k) = keep {
            h.key_press(k);
            h.run_steps(3);
            pump(&mut h, |h| {
                h.state().viewer.as_ref().unwrap().cull.output().is_some()
            });
            h.state_mut().wait_writes(Duration::from_secs(20));
        }
        let out = h.state().viewer.as_ref().unwrap().cull.output();
        let out = out.map(Path::to_path_buf);
        h.state_mut().finish();
        (found, out)
    };
    let (found, first) = cull(Some(Key::P));
    assert_eq!(found, 0);
    // Out with it; in with another.
    common::rename(&top, &other);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..photos {
        let jpeg = imai_raw::fixtures::plain_jpeg(96, 96, [u8::try_from(i).unwrap() * 9, 90, 9]);
        std::fs::write(dir.join(format!("SHOT_{i:04}.JPG")), jpeg).unwrap();
    }
    let (found, second) = cull(Some(Key::P));
    assert_eq!(found, 0, "no marks of the other card");
    assert!(first.is_some() && second.is_some() && first != second);
    // And back.
    common::rename(&top, &tmp.path().join("second"));
    common::rename(&other, &top);
    assert_eq!(cull(None), (1, first));
}

/// The keepers of a card are sorted from that card, if it is in: it was asked about before. With
/// another card in its place, or none, the folder itself is what is sorted.
#[test]
fn keepers_of_a_card_are_sorted_with_that_card_or_by_themselves() {
    let (tmp, dir, home, _) = card(4);
    let top = tmp.path().join("card");
    let settings = tmp.path().join("settings");
    let new = || {
        let mut h = harness(egui::Theme::Dark, None, Some(&settings));
        h.run_steps(2);
        h.state_mut().is_card = in_a_card;
        h
    };
    let mut h = new();
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.state_mut().open_from_card(top.clone());
    wait_ready(&mut h);
    h.key_press(Key::P);
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.state_mut().wait_writes(Duration::from_secs(20));
    let out = h.state().viewer.as_ref().unwrap().cull.output();
    let out = out.unwrap().to_path_buf();
    h.state_mut().finish();
    drop(h);

    let sorted = |from: &Path| {
        let mut h = new();
        h.state_mut().sort_folder(out.clone());
        pump(&mut h, |h| h.state().viewer.is_some());
        assert!(h.state().asks_about_card().is_none());
        assert_eq!(h.state().viewer.as_ref().unwrap().lib.root, from);
    };
    sorted(&top);
    common::rename(&top, &tmp.path().join("first"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("X.JPG"), imai_raw::fixtures::jpeg(64, 48)).unwrap();
    sorted(&out);
}

/// What is chosen in the card's window is for the card. The folder open behind it, and its keepers,
/// are as they were, whether the card is then culled or not.
#[test]
fn the_choice_for_a_card_leaves_the_open_folder_alone() {
    use imai_app::settings::Files;
    let (tmp, dir, home, photos) = card(4);
    let f = make_folder(4);
    with_jpegs(&f.root);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().settings.set_files(Files::RawAndJpeg);
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.state_mut().open_path(f.root.clone());
    wait_ready(&mut h);
    h.state_mut().viewer.as_mut().unwrap().keep_everything();
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.state_mut().wait_writes(Duration::from_secs(20));
    let jpegs = |home: &Path| {
        let all = everything(home).into_keys();
        all.filter(|p| p.extension().is_some_and(|e| e == "JPG"))
            .count()
    };
    let kept = jpegs(&home);
    assert!(kept > 0, "the folder has JPEGs beside its RAW files");
    for begin in [false, true] {
        h.state_mut().card_found(Some(tmp.path().join("card")));
        h.state_mut().cull_from_card();
        h.run_steps(3);
        h.get_by_role_and_label(Role::RadioButton, "Cull RAW, keep RAW")
            .click_accesskit();
        h.run_steps(5);
        h.state_mut().wait_writes(Duration::from_secs(20));
        assert_eq!(h.state().settings.files(), Files::RawAndJpeg);
        assert_eq!(h.state().viewer.as_ref().unwrap().lib.root, f.root);
        assert_eq!(jpegs(&home), kept);
        if begin {
            click(&mut h, "Start culling from the card");
        } else {
            click(&mut h, "Cancel");
        }
    }
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert!(v.lib.root.ends_with("card") && v.lib.photos.len() == photos);
    assert_eq!(h.state().settings.files(), Files::Raw);
    h.state_mut().finish();
    assert_eq!(jpegs(&home), kept);
    drop(dir);
}

/// The camera's JPEG beside each RAW file.
fn with_jpegs(dir: &Path) {
    for p in everything(dir).into_keys() {
        let jpeg = p.with_extension("JPG");
        if p.extension().is_some_and(|e| e == "NEF") && !jpeg.exists() {
            std::fs::write(jpeg, imai_raw::fixtures::plain_jpeg(96, 96, [90, 90, 9])).unwrap();
        }
    }
}

/// The user said yes to this card once: another choice in Settings opens it anew without asking.
#[test]
fn a_card_opened_anew_is_not_asked_about_again() {
    use imai_app::settings::Files;
    let (tmp, dir, _, _) = card(4);
    with_jpegs(&dir);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().is_card = in_a_card;
    h.state_mut().open_from_card(tmp.path().join("card"));
    wait_ready(&mut h);
    open_settings(&mut h);
    h.get_by_role_and_label(Role::RadioButton, "Cull JPEG, keep JPEG")
        .click_accesskit();
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().is_some_and(|v| v.ready) || h.state().asks_about_card().is_some()
    });
    assert!(h.state().asks_about_card().is_none());
    assert_eq!(h.state().settings.files(), Files::Jpeg);
    let v = h.state().viewer.as_ref().unwrap();
    assert!(v.from_card && v.removable);
    let jpeg = |p: &imai_app::library::Photo| p.kind == imai_app::library::Kind::Jpeg;
    assert!(!v.lib.photos.is_empty() && v.lib.photos.iter().all(jpeg));
}

/// Saying where keepers go makes no folder for a shoot of which nothing was kept yet.
#[test]
fn choosing_the_keepers_folder_makes_nothing_in_it_yet() {
    let (_tmp, _, home, _) = card(2);
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.state_mut().set_keepers_home(&home);
    h.run_steps(3);
    assert!(!h.state().viewer.as_ref().unwrap().cull.is_attaching());
    assert!(everything(&home).is_empty());
    h.key_press(Key::P);
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
}

fn gone(h: &Harness<'_, ImaiApp>) -> bool {
    h.state().viewer.as_ref().is_some_and(|v| v.card_gone)
}

/// Taken out and put back, a card goes on where it was, and what could not be copied meanwhile is
/// copied then. Another card in its place is not taken for it.
#[test]
fn a_card_that_comes_back_goes_on_and_another_does_not() {
    let (tmp, dir, home, _) = card(5);
    let top = tmp.path().join("card");
    let away = tmp.path().join("away");
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
    h.state_mut().open_from_card(top.clone());
    wait_ready(&mut h);
    let raws = |home: &Path| {
        let all = everything(home).into_keys();
        all.filter(|p| p.extension().is_some_and(|e| e == "NEF"))
            .count()
    };
    h.key_press(Key::P);
    h.run_steps(3);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.state_mut().wait_writes(Duration::from_secs(20));
    assert_eq!(raws(&home), 1);

    common::rename(&top, &away);
    pump(&mut h, |h| gone(h));
    h.key_press(Key::P);
    h.run_steps(3);
    h.state_mut().wait_writes(Duration::from_secs(20));
    assert_eq!(raws(&home), 1, "the card is out");
    // Another card, with the first one's folders but not its photos.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("DSC_9999.NEF"), b"another").unwrap();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(2500) {
        h.step();
        std::thread::sleep(Duration::from_millis(50));
        assert!(gone(&h), "another card is not this one");
    }
    std::fs::remove_dir_all(&top).unwrap();
    common::rename(&away, &top);
    pump(&mut h, |h| !gone(h));
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        (0..v.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.score.is_some()))
    });
    h.state_mut().wait_writes(Duration::from_secs(20));
    assert_eq!(raws(&home), 2, "copied now that the card is back");
}

/// The first keeper is chosen while the card is out: its folder is made, and it is copied, once the
/// card is back. The same if Imai was closed in between.
#[test]
fn a_keeper_chosen_while_the_card_was_out_is_copied_later() {
    for closed in [false, true] {
        let (tmp, _, home, _) = card(3);
        let top = tmp.path().join("card");
        let away = tmp.path().join("away");
        let settings = tmp.path().join("settings");
        let open = |home: &Path| {
            let mut h = harness(egui::Theme::Dark, None, Some(&settings));
            h.run_steps(2);
            h.state_mut().settings.keepers_home = Some(home.to_string_lossy().into_owned());
            h.state_mut().open_from_card(top.clone());
            wait_ready(&mut h);
            h
        };
        let mut h = open(&home);
        common::rename(&top, &away);
        pump(&mut h, |h| gone(h));
        h.key_press(Key::P);
        h.run_steps(3);
        pump(&mut h, |h| {
            !h.state().viewer.as_ref().unwrap().cull.is_attaching()
        });
        assert!(everything(&home).is_empty());
        if closed {
            h.state_mut().finish();
            drop(h);
            common::rename(&away, &top);
            h = open(&home);
        } else {
            common::rename(&away, &top);
        }
        pump(&mut h, |h| {
            h.state().viewer.as_ref().unwrap().cull.output().is_some()
        });
        h.state_mut().wait_writes(Duration::from_secs(20));
        let all = everything(&home).into_keys();
        let raws = all.filter(|p| p.extension().is_some_and(|e| e == "NEF"));
        assert_eq!(raws.count(), 1, "closed: {closed}");
    }
}

/// A card pulled out while its photos are read: once it is back, all of them are there.
#[test]
fn photos_missed_while_the_card_was_out_are_read_when_it_is_back() {
    let (tmp, _, _, photos) = card(400);
    let top = tmp.path().join("card");
    let away = tmp.path().join("away");
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().open_from_card(top.clone());
    pump(&mut h, |h| h.state().viewer.is_some());
    common::rename(&top, &away);
    pump(&mut h, |h| {
        gone(h) && h.state().viewer.as_ref().unwrap().ready
    });
    common::rename(&away, &top);
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref();
        v.is_some_and(|v| v.ready && !v.card_gone && v.lib.photos.len() == photos)
    });
    assert!(h.state().asks_about_card().is_none());
}

/// The window lies over everything else, so Escape closes it first.
#[test]
fn escape_closes_the_card_window_before_what_is_behind_it() {
    let f = make_folder(3);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    open_settings(&mut h);
    h.state_mut().card_found(Some(f.root.clone()));
    h.state_mut().cull_from_card();
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().asks_about_card().is_none());
    assert!(has(&h, "Save settings"));
}

/// A card put in is offered by itself, but does not come between a cull; taken out, it is no
/// longer asked about.
#[test]
fn a_card_put_in_is_offered() {
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    h.state_mut().card_found(Some(f.root.clone()));
    h.run_steps(3);
    assert_eq!(h.state().asks_about_card(), Some(f.root.as_path()));
    h.state_mut().card_found(None);
    h.run_steps(3);
    assert!(h.state().asks_about_card().is_none());

    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.state_mut().card_found(Some(f.root.clone()));
    h.run_steps(3);
    assert!(h.state().asks_about_card().is_none());
    assert!(has(&h, "Card found: cull from it"));
    h.state_mut().card_found(None);
    h.run_steps(3);
    assert!(!has(&h, "Card found: cull from it"));
}

/// Without a card in, it is asked which folder it is; any other choice ends the question.
#[test]
fn the_start_has_two_things_to_do() {
    use imai_app::picker::Purpose;
    let f = make_folder(4);
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run_steps(2);
    for (button, purpose) in [
        ("Cull a folder…", Purpose::Open),
        ("Cull from a card…", Purpose::Card),
        ("Sort a folder…", Purpose::Sort),
    ] {
        let b = egui_kittest::kittest::by().role(Role::Button);
        h.get(b.label_contains(button)).click_accesskit();
        h.run_steps(3);
        assert_eq!(h.state().picker_purpose(), Some(purpose), "{button}");
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
    h.state_mut().card_found(Some(f.root.clone()));
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.run_steps(3);
    assert!(h.state().asks_about_card().is_none());
    assert_eq!(h.state().picker_purpose(), Some(Purpose::Open));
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
    h.state_mut().card_found(Some(f.root.clone()));
    h.state_mut().cull_from_card();
    h.run_steps(5);
    let card = rect(&h, title("Cull from a card"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.run_steps(5);
    let chooser = rect(&h, title("Cull a folder"));
    h.key_press(Key::Escape);
    open_settings(&mut h);
    click(&mut h, "Save settings");
    h.run_steps(3);
    let saved = rect(&h, title("Settings saved"));
    let near = |a: egui::Rect, b: egui::Rect| {
        (a.min - b.min).length() < 2.0 && (a.max - b.max).length() < 2.0
    };
    for (name, r) in [("card", card), ("chooser", chooser), ("saved", saved)] {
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

/// A box over the photo: keys meant for it decide nothing behind it, and Escape closes it. A
/// folder being written to keeps its name.
#[test]
fn nothing_is_decided_behind_a_box() {
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let decided = |h: &mut Harness<'_, ImaiApp>| h.state_mut().viewer.as_mut().unwrap().decided().1;
    h.state_mut().card_found(Some(f.root.clone()));
    h.state_mut().cull_from_card();
    h.run_steps(2);
    for key in [egui::Key::P, egui::Key::X, egui::Key::K, egui::Key::Enter] {
        h.key_press(key);
        h.run_steps(2);
        assert_eq!(decided(&mut h), 0, "{key:?}");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().asks_about_card().is_none());
    h.key_press(egui::Key::P);
    h.run_steps(2);
    assert_eq!(decided(&mut h), 1);
}
