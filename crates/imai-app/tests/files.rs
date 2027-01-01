// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! RAW in and RAW out, RAW in with the JPEGs out too, and JPEG in and JPEG out: from one card's
//! folder of pairs, a RAW alone and a JPEG alone. The folder itself stays as it is.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use common::{pump, wait_ready};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::settings::{CullBy, Files};
use imai_app::{AppOptions, ImaiApp};
use imai_raw::fixtures;

fn folder(names: &[&str]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("Card");
    std::fs::create_dir(&card).unwrap();
    std::fs::create_dir(tmp.path().join("Keepers")).unwrap();
    for (n, name) in names.iter().enumerate() {
        let n = u8::try_from(n).unwrap();
        let big = fixtures::plain_jpeg(300, 200, [40 * n, 90, 200]);
        let bytes = if name.ends_with("NEF") {
            let small = fixtures::plain_jpeg(160, 120, [40 * n, 90, 200]);
            fixtures::nef_with(1, 13, big, small.clone(), small)
        } else {
            big
        };
        std::fs::write(card.join(name), bytes).unwrap();
    }
    tmp
}

/// Every file below `dir`: its path in it, its bytes and when it was changed.
fn all(dir: &Path) -> BTreeMap<String, (Vec<u8>, std::time::SystemTime)> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                todo.push(e.path());
            } else {
                let name = e
                    .path()
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let when = e.metadata().unwrap().modified().unwrap();
                out.insert(name, (std::fs::read(e.path()).unwrap(), when));
            }
        }
    }
    out
}

fn open(tmp: &Path, files: Files) -> Harness<'static, ImaiApp> {
    let options = AppOptions {
        open: Some(tmp.join("Card")),
        settings_dir: Some(tmp.join("settings")),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| {
            let mut options = options.clone();
            let open = options.open.take().unwrap();
            let mut app = ImaiApp::new(&cc.egui_ctx, options);
            let s = &mut app.settings;
            s.set_files(files);
            s.cull_by = Some(CullBy::All);
            s.finish_by_itself = false;
            s.notes_when_done = false;
            s.keepers_home = Some(
                open.parent()
                    .unwrap()
                    .join("Keepers")
                    .to_string_lossy()
                    .into(),
            );
            app.open_path(open);
            app
        });
    pump(&mut h, |h| {
        h.state().viewer.as_ref().is_some_and(|v| v.ready)
    });
    if !h.state().viewer.as_ref().unwrap().is_empty() {
        wait_ready(&mut h);
    }
    h
}

fn names(h: &Harness<'_, ImaiApp>) -> Vec<String> {
    let v = h.state().viewer.as_ref().unwrap();
    v.lib.photos.iter().map(|p| p.name.clone()).collect()
}

/// Picks every photo, and the photos that are then in the keepers folder.
fn keep_all(h: &mut Harness<'_, ImaiApp>, tmp: &Path) -> Vec<String> {
    let n = names(h).len();
    for _ in 0..n {
        h.key_press(Key::P);
        h.step();
        h.step();
    }
    pump(h, |h| {
        h.state().viewer.as_ref().unwrap().cull.output().is_some()
    });
    h.state_mut().wait_writes(Duration::from_secs(30));
    h.state_mut().finish();
    let kept = all(&tmp.join("Keepers"));
    let photos = kept
        .keys()
        .filter(|k| k.ends_with("NEF") || k.ends_with("JPG"));
    photos
        .map(|k| k.rsplit('/').next().unwrap().to_owned())
        .collect()
}

#[test]
fn what_goes_in_and_what_comes_out_is_as_chosen_and_the_folder_stays_as_it_is() {
    let files = ["A.NEF", "A.JPG", "B.NEF", "B.JPG", "C.NEF", "D.JPG"];
    for (choice, shown, kept) in [
        (
            Files::Raw,
            vec!["A.NEF", "B.NEF", "C.NEF"],
            vec!["A.NEF", "B.NEF", "C.NEF"],
        ),
        (
            Files::RawAndJpeg,
            vec!["A.NEF", "B.NEF", "C.NEF"],
            vec!["A.JPG", "A.NEF", "B.JPG", "B.NEF", "C.NEF"],
        ),
        (
            Files::Jpeg,
            vec!["A.JPG", "B.JPG", "D.JPG"],
            vec!["A.JPG", "B.JPG", "D.JPG"],
        ),
    ] {
        let tmp = folder(&files);
        let before = all(&tmp.path().join("Card"));
        let mut h = open(tmp.path(), choice);
        let mut now = names(&h);
        now.sort();
        assert_eq!(now, shown, "{choice:?}");
        assert_eq!(keep_all(&mut h, tmp.path()), kept, "{choice:?}");
        // Byte for byte, and not touched.
        let after = all(&tmp.path().join("Card"));
        assert!(before == after, "{choice:?} changed the folder");
        for (name, (bytes, _)) in all(&tmp.path().join("Keepers")) {
            if let Some((original, _)) = before.get(name.rsplit('/').next().unwrap()) {
                assert!(*original == bytes, "{name}");
            }
        }
    }
}

#[test]
fn a_folder_culled_as_raw_and_then_as_jpeg_keeps_both_and_loses_nothing() {
    let tmp = folder(&["A.NEF", "A.JPG", "B.NEF", "B.JPG"]);
    let before = all(&tmp.path().join("Card"));
    let mut h = open(tmp.path(), Files::RawAndJpeg);
    assert_eq!(
        keep_all(&mut h, tmp.path()),
        ["A.JPG", "A.NEF", "B.JPG", "B.NEF"]
    );
    drop(h);
    let mut h = open(tmp.path(), Files::Jpeg);
    let mut now = names(&h);
    now.sort();
    assert_eq!(now, ["A.JPG", "B.JPG"]);
    let kept = keep_all(&mut h, tmp.path());
    for name in ["A.JPG", "A.NEF", "B.JPG", "B.NEF"] {
        assert!(kept.iter().any(|k| k == name), "{name} gone: {kept:?}");
    }
    drop(h);
    // And back.
    let mut h = open(tmp.path(), Files::Raw);
    h.state_mut().wait_writes(Duration::from_secs(30));
    h.state_mut().finish();
    let kept = all(&tmp.path().join("Keepers"));
    for name in ["A.NEF", "B.NEF"] {
        assert!(kept.keys().any(|k| k.ends_with(name)), "{name}");
    }
    let same = before == all(&tmp.path().join("Card"));
    assert!(same, "the folder was changed");
}

#[test]
fn a_folder_of_the_other_kind_offers_to_change_over() {
    let tmp = folder(&["A.JPG", "B.JPG"]);
    let mut h = open(tmp.path(), Files::Raw);
    pump(&mut h, |h| {
        h.query_by_label("Cull the JPEGs without a RAW file")
            .is_some()
    });
    h.get_by_label("Cull the JPEGs without a RAW file").click();
    h.step();
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref();
        v.is_some_and(|v| v.ready && v.len() == 2)
    });
    assert_eq!(h.state().settings.files(), Files::Jpeg);
    // Changed in Settings with a folder open, it is opened anew and Settings stay.
    h.state_mut().finish();
    drop(h);
    let tmp = folder(&["A.NEF"]);
    let mut h = open(tmp.path(), Files::Jpeg);
    pump(&mut h, |h| h.query_by_label("Cull the RAW files").is_some());
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    h.step();
    h.step();
    h.get_by_label("Cull RAW, keep RAW and JPEG").click();
    h.step();
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref();
        v.is_some_and(|v| v.ready && v.len() == 1)
    });
    h.get_by_label("Save settings");
}

/// Found by the audit of 1 January: the JPEGs kept with the RAWs went when JPEGs were chosen.
#[test]
fn choosing_jpegs_takes_no_keeper_away() {
    let tmp = folder(&["A.NEF", "A.JPG", "B.NEF", "B.JPG"]);
    let mut h = open(tmp.path(), Files::RawAndJpeg);
    let all_four = ["A.JPG", "A.NEF", "B.JPG", "B.NEF"];
    assert_eq!(keep_all(&mut h, tmp.path()), all_four);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    h.step();
    h.step();
    h.get_by_label("Cull JPEG, keep JPEG").click();
    h.step();
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref();
        v.is_some_and(|v| v.ready && v.cull.output().is_some())
            && names(h).iter().all(|n| n.ends_with("JPG"))
    });
    h.state_mut().wait_writes(Duration::from_secs(30));
    h.state_mut().finish();
    let kept = all(&tmp.path().join("Keepers"));
    for name in all_four {
        assert!(kept.keys().any(|k| k.ends_with(name)), "{name} gone");
    }
}
