// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Learning from the names confirmed in the app, with pretend models: dark photos could be a
//! Magpie-Robin or a Drongo, the Robin a little ahead.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::models::{Fake, from};
use common::{harness_with, pump, wait_ready};
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::naming::{Entry, Name, Outcome};
use imai_app::session::{Decision, photo_id};

const ROBIN: &str = "Oriental Magpie-Robin";
const DRONGO: &str = "Greater Racket-tailed Drongo";

fn folder(tmp: &Path, name: &str, photos: usize) -> PathBuf {
    let root = tmp.join(name);
    std::fs::create_dir_all(&root).unwrap();
    for i in 1..=photos {
        std::fs::write(
            root.join(format!("DSC_{i:04}.JPG")),
            imai_raw::fixtures::plain_jpeg(96, 96, [20; 3]),
        )
        .unwrap();
    }
    root
}

/// Opens a folder, picks and names all of it.
fn named(root: &Path, settings: &Path, learn: bool) -> Harness<'static, ImaiApp> {
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(root),
        Some(settings),
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    h.state_mut().settings.learn = learn;
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.mark_shown(imai_cull::book::Edit::Decide(Some(Decision::Pick)));
    h.step();
    h.key_press(Key::Escape);
    h.step();
    let ctx = h.ctx.clone();
    h.state_mut().name_picks(&ctx, false);
    pump(&mut h, |h| {
        !h.state().viewer.as_ref().unwrap().names.is_running()
    });
    h
}

fn entry(h: &Harness<'_, ImaiApp>, i: usize) -> Entry {
    let v = h.state().viewer.as_ref().unwrap();
    v.names.get(&photo_id(&v.lib.photos[i])).cloned().unwrap()
}

fn first(h: &Harness<'_, ImaiApp>, i: usize) -> String {
    entry(h, i).guesses[0].name.common.clone()
}

fn confirm(h: &mut Harness<'_, ImaiApp>, i: usize, name: Name) {
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(i);
    v.confirm_name(name);
    h.step();
}

fn drongo(h: &Harness<'_, ImaiApp>) -> Name {
    let e = entry(h, 0);
    let g = e.guesses.iter().find(|g| g.name.common == DRONGO);
    g.unwrap().name.clone()
}

#[test]
fn a_correction_helps_at_once_in_this_folder_and_later_in_another() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = named(&folder(tmp.path(), "One", 3), settings.path(), true);
    assert_eq!(first(&h, 0), ROBIN);
    let d = drongo(&h);
    confirm(&mut h, 0, d);
    // The others look like it: its name comes first now, and they still wait for a yes.
    for i in [1, 2] {
        let e = entry(&h, i);
        assert_eq!(e.guesses[0].name.common, DRONGO);
        assert_eq!((e.outcome, e.confirmed), (Outcome::Check, None));
        assert!(e.note.contains("you confirmed"), "{}", e.note);
    }
    h.state_mut().finish();
    drop(h);

    // No folder, file name or path is in what was learned.
    let file = settings.path().join("learned/learned.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(DRONGO) && !text.contains(&*tmp.path().to_string_lossy()));

    let two = folder(tmp.path(), "Two", 1);
    let h = named(&two, settings.path(), true);
    assert_eq!(first(&h, 0), DRONGO);
    assert_eq!(entry(&h, 0).outcome, Outcome::Check);
    drop(h);
    // Turned off: as if nothing had been learned.
    std::fs::remove_dir_all(settings.path().join("names")).unwrap();
    let h = named(&two, settings.path(), false);
    assert_eq!(first(&h, 0), ROBIN);
}

#[test]
fn a_typed_name_is_learned_and_taken_back() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = named(&folder(tmp.path(), "One", 2), settings.path(), true);
    confirm(&mut h, 0, Name::typed("Tree frog").unwrap());
    let e = entry(&h, 1);
    assert_eq!(e.guesses[0].name.common, "Tree frog");
    assert!(e.guesses[0].yours);
    assert_eq!(e.info(), "Tree frog?", "no made-up percentage");
    h.state_mut().finish();
    drop(h);
    let mut h = named(&folder(tmp.path(), "Two", 1), settings.path(), true);
    assert_eq!(first(&h, 0), "Tree frog");
    // The first folder again: its confirmed name taken back is forgotten.
    let one = tmp.path().join("One");
    h.state_mut().open_path(one);
    wait_ready(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    let id = photo_id(&v.lib.photos[0]);
    v.names.confirm(&[id], None);
    h.step();
    h.state_mut().finish();
    let text = std::fs::read_to_string(settings.path().join("learned/learned.json")).unwrap();
    assert!(!text.contains("Tree frog"), "{text}");
}

#[test]
fn settings_shows_what_was_learned_and_forgets_it_when_asked_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = named(&folder(tmp.path(), "One", 1), settings.path(), true);
    let d = drongo(&h);
    confirm(&mut h, 0, d);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    h.step();
    h.step();
    h.get_by_label_contains("Learned 1 name from 1 moment");
    for b in ["Forget everything…", "Yes, forget everything"] {
        h.get_by_role_and_label(Role::Button, b).click_accesskit();
        h.step();
        h.step();
    }
    h.get_by_label_contains("Each name you confirm helps");
    h.state_mut().finish();
    let text = std::fs::read_to_string(settings.path().join("learned/learned.json")).unwrap();
    assert!(!text.contains(DRONGO));
}
