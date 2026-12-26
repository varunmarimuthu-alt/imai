// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Searching the library by words, and what animals do, with a pretend model: bright photos are
//! alike to one word and "in flight", dark ones to longer sentences.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use common::models::{Fake, from};
use common::{harness_with, pump, wait_ready};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::viewer::passes::Facets;
use imai_id::search::Doing;

fn jpeg(level: u8, w: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(w, 64, image::Rgb([level; 3]))
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .unwrap();
    out.into_inner()
}

/// Two bright photos in "Indian Pitta", two dark ones in "White-throated Kingfisher".
fn library() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Photos");
    for (folder, level) in [("Indian Pitta", 240), ("White-throated Kingfisher", 10)] {
        let dir = root.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..2 {
            let name = format!("{}_{i}.JPG", if level > 100 { "PIT" } else { "KIN" });
            std::fs::write(dir.join(name), jpeg(level, 96 + i)).unwrap();
        }
    }
    (tmp, root)
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut out = BTreeMap::new();
    for d in std::fs::read_dir(root).unwrap().flatten() {
        for f in std::fs::read_dir(d.path()).unwrap().flatten() {
            let m = f.metadata().unwrap().modified().unwrap();
            out.insert(f.path(), (std::fs::read(f.path()).unwrap(), m));
        }
    }
    out
}

fn app(open: Option<&Path>, settings: &Path, search: bool) -> Harness<'static, ImaiApp> {
    let fake = Fake {
        search,
        ..Fake::default()
    };
    harness_with(
        egui::Theme::Dark,
        open,
        Some(settings),
        from(&Arc::new(fake)),
    )
}

fn all_read(h: &mut Harness<'_, ImaiApp>, photos: usize) {
    pump(h, |h| {
        let r = h.state().library().reading();
        r.iter().map(|r| r.done).sum::<usize>() == photos && r.iter().all(|r| r.all.is_some())
    });
}

fn found(h: &mut Harness<'_, ImaiApp>, text: &str) -> Vec<String> {
    let ctx = h.ctx.clone();
    if !h.state().is_search_open() {
        h.state_mut().open_search(&ctx);
        h.step();
    }
    h.step();
    let field = h.get_by_label("Search for");
    field.focus();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.key_press(Key::Backspace);
    h.step();
    h.get_by_label("Search for").type_text(text);
    pump(h, |h| {
        let l = h.state().library();
        !l.is_looking() && l.found.as_ref().is_some_and(|f| f.0.text == text)
    });
    let found = h.state().library().found.as_ref().unwrap();
    found.1.iter().map(|h| h.rel.clone()).collect()
}

#[test]
fn photos_are_found_by_words_and_opened_and_only_read() {
    let (_tmp, root) = library();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), true);
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    h.step();
    h.step();
    h.get_by_label_contains("Find any photo by what it shows");
    let ctx = h.ctx.clone();
    h.state_mut().add_to_library(&ctx, &root);
    // Inside what is there already.
    h.state_mut()
        .add_to_library(&ctx, &root.join("Indian Pitta"));
    assert_eq!(h.state().settings.library.len(), 1);
    all_read(&mut h, 4);

    let bright = found(&mut h, "sunny");
    assert_eq!(bright.len(), 4);
    assert!(bright[..2].iter().all(|r| r.contains("PIT")), "{bright:?}");
    let dark = found(&mut h, "very dark forest");
    assert!(dark[..2].iter().all(|r| r.contains("KIN")), "{dark:?}");
    assert_eq!(h.state().library().found.as_ref().unwrap().1[0].doing, 0);

    // Only those in flight, whatever the words.
    h.get_by_label("In flight").click();
    pump(&mut h, |h| {
        let l = h.state().library();
        l.found.as_ref().is_some_and(|f| f.0.doing != 0)
    });
    assert_eq!(h.state().library().found.as_ref().unwrap().1.len(), 2);

    // A click opens the photo's folder at the photo.
    pump(&mut h, |h| h.state().library().pictures.len() == 2);
    h.get_by_label("PIT_1.JPG").click();
    h.step();
    h.step();
    assert!(!h.state().is_search_open());
    wait_ready(&mut h);
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.current().is_some_and(|p| p.name == "PIT_1.JPG")
    });
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before);
}

#[test]
fn what_was_read_is_kept_and_only_new_photos_are_read_again() {
    let (_tmp, root) = library();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), true);
    let ctx = h.ctx.clone();
    h.state_mut().open_search(&ctx);
    h.state_mut().add_to_library(&ctx, &root);
    all_read(&mut h, 4);
    h.state_mut().finish();
    drop(h);
    let files = || -> Vec<(PathBuf, u64)> {
        std::fs::read_dir(settings.path().join("search"))
            .unwrap()
            .flatten()
            .map(|f| (f.path(), f.metadata().unwrap().len()))
            .collect()
    };
    assert_eq!(files().len(), 1);

    // The drive is away: its photos are still found.
    let away = root.with_file_name("Away");
    std::fs::rename(&root, &away).unwrap();
    let mut h = app(None, settings.path(), true);
    assert!(
        !h.state().library().is_started(),
        "nothing runs until it is wanted"
    );
    assert_eq!(found(&mut h, "sunny").len(), 4);
    pump(&mut h, |h| {
        h.query_by_label_contains("not there now ·").is_some()
    });
    h.state_mut().finish();
    drop(h);
    std::fs::rename(&away, &root).unwrap();

    // One gone, one new.
    std::fs::remove_file(root.join("Indian Pitta/PIT_0.JPG")).unwrap();
    std::fs::write(root.join("Indian Pitta/PIT_9.JPG"), jpeg(240, 80)).unwrap();
    let mut h = app(None, settings.path(), true);
    let ctx = h.ctx.clone();
    h.state_mut().open_search(&ctx);
    h.step();
    pump(&mut h, |h| {
        let r = h.state().library().reading();
        r.first().is_some_and(|r| r.all == Some(4) && r.done == 4)
    });
    let names = found(&mut h, "sunny");
    assert!(names.iter().any(|n| n.ends_with("PIT_9.JPG")), "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with("PIT_0.JPG")), "{names:?}");

    // Taken out: nothing of it is kept.
    h.get_by_label("Remove").click();
    h.step();
    h.step();
    assert_eq!(h.state().settings.library.len(), 0);
    h.state_mut().finish();
    drop(h);
    assert!(files().iter().all(|f| f.1 == 0), "{:?}", files());
}

#[test]
fn a_species_folder_helps_and_a_missing_model_is_said() {
    let (_tmp, root) = library();
    // All look the same: only the folders tell them apart.
    for i in 0..2 {
        std::fs::write(
            root.join(format!("Indian Pitta/PIT_{i}.JPG")),
            jpeg(10, 96 + i),
        )
        .unwrap();
    }
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(None, settings.path(), true);
    let ctx = h.ctx.clone();
    h.state_mut().add_to_library(&ctx, &root);
    h.state_mut().open_search(&ctx);
    all_read(&mut h, 4);
    for (words, first) in [
        ("two pittas in rain", "PIT"),
        ("kingfishers in the rain", "KIN"),
    ] {
        let hits = found(&mut h, words);
        assert!(hits[..2].iter().all(|r| r.contains(first)), "{hits:?}");
    }
    h.state_mut().finish();
    drop(h);

    let mut h = app(None, settings.path(), false);
    let ctx = h.ctx.clone();
    h.state_mut().open_search(&ctx);
    pump(&mut h, |h| {
        h.query_by_label_contains("not installed").is_some()
    });
    h.key_press(Key::Escape);
    h.step();
    assert!(!h.state().is_search_open());
}

#[test]
fn what_animals_do_is_shown_and_filtered_while_culling() {
    let (_tmp, root) = library();
    let settings = tempfile::tempdir().unwrap();
    let mut h = app(Some(&root), settings.path(), true);
    h.state_mut().settings.recursive = true;
    h.state_mut().open_path(root.clone());
    wait_ready(&mut h);
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.len() == 4 && v.scores_complete() && !v.notes.is_running()
    });
    let v = h.state_mut().viewer.as_mut().unwrap();
    let flying: Vec<usize> = (0..4).filter(|&i| v.doing(i) != 0).collect();
    assert_eq!(flying.len(), 2);
    v.go(flying[0]);
    let rows = v.info_rows();
    assert!(
        rows.contains(&("Behaviour", "In flight".to_owned())),
        "{rows:?}"
    );
    v.set_facets(Facets {
        doing: Some(Doing::Flight),
        ..Facets::default()
    });
    assert_eq!(v.order(), flying);
    h.state_mut().finish();
}
