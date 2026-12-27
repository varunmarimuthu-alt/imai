// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The second opinion from the app, with a pretend AI on this computer: nothing is asked until
//! it is turned on, only the unsure picks are, and what is sent holds nothing it should not.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::models::{Fake, from};
use common::pretend_ai::{self, PretendAi};
use common::{harness_with, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::ai::OWN_ADDRESS;
use imai_app::naming::Outcome;
use imai_app::session::{Decision, photo_id};

const DRONGO: &str = "Greater Racket-tailed Drongo";
const KEY: &str = "sk-test-0123456789";

/// One bright photo (sure) and one dark one (unsure), both picked.
fn app(settings: Option<&std::path::Path>) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
    let tmp = tempfile::tempdir().unwrap();
    let root: PathBuf = tmp.path().join("Private folder");
    std::fs::create_dir_all(&root).unwrap();
    for (name, grey) in [("DSC_0001.JPG", 230), ("DSC_0002.JPG", 20)] {
        std::fs::write(
            root.join(name),
            imai_raw::fixtures::plain_jpeg(96, 96, [grey; 3]),
        )
        .unwrap();
    }
    let fake = Arc::new(Fake::default());
    let mut h = harness_with(egui::Theme::Dark, Some(&root), settings, from(&fake));
    wait_ready(&mut h);
    for i in 0..2 {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        v.decide(Some(Decision::Pick), false);
    }
    h.step();
    h.key_press(Key::Escape);
    h.step();
    (tmp, h)
}

fn choose(h: &mut Harness<'_, ImaiApp>, ai: &PretendAi) {
    let a = &mut h.state_mut().settings.ai;
    a.on = true;
    a.service = OWN_ADDRESS.into();
    a.address.clone_from(&ai.address);
    a.model = "sees-well".into();
}

fn name_picks(h: &mut Harness<'_, ImaiApp>) {
    let ctx = h.ctx.clone();
    h.state_mut().name_picks(&ctx, true);
    pump(h, |h| {
        !h.state().viewer.as_ref().unwrap().names.is_running()
    });
}

fn outcome(h: &Harness<'_, ImaiApp>, i: usize) -> (Outcome, String) {
    let v = h.state().viewer.as_ref().unwrap();
    let e = v.names.get(&photo_id(&v.lib.photos[i])).unwrap();
    (e.outcome, e.guesses[0].name.common.clone())
}

fn settings_open(h: &mut Harness<'_, ImaiApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.step();
    h.step();
}

fn click(h: &mut Harness<'_, ImaiApp>, button: &str) {
    h.get_by_role_and_label(Role::Button, button)
        .click_accesskit();
    h.step();
}

#[test]
fn the_ai_is_asked_only_when_on_and_only_about_the_unsure_pick() {
    let ai = pretend_ai::start(DRONGO, KEY);
    let settings = tempfile::tempdir().unwrap();
    let (_tmp, mut h) = app(Some(settings.path()));
    name_picks(&mut h);
    assert_eq!(outcome(&h, 1).0, Outcome::Check);
    assert_eq!(ai.asked.lock().unwrap().len(), 0, "off: nothing is sent");

    // The key goes in through Settings.
    choose(&mut h, &ai);
    settings_open(&mut h);
    h.get_by_role_and_label(Role::PasswordInput, "Key").focus();
    h.step();
    h.get_by_role_and_label(Role::PasswordInput, "Key")
        .type_text(KEY);
    h.step();
    h.step();
    click(&mut h, "Save key");
    pump(&mut h, |h| h.query_by_label("saved").is_some());
    click(&mut h, "Check that it answers");
    pump(&mut h, |h| {
        h.query_by_label_contains("It answers").is_some()
    });
    h.key_press(Key::Escape);
    h.step();
    ai.asked.lock().unwrap().clear();

    name_picks(&mut h);
    assert_eq!(h.state().viewer.as_ref().unwrap().names.problem, None);
    // It answers from this computer, so it only suggests, after Imai's own guess.
    assert_eq!(outcome(&h, 1).0, Outcome::Check);
    assert_ne!(outcome(&h, 1).1, DRONGO);
    let v = h.state().viewer.as_ref().unwrap();
    let e = v.names.get(&photo_id(&v.lib.photos[1])).unwrap();
    assert_eq!(e.guesses[1].name.common, DRONGO);
    let asked = ai.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "the sure one is not sent");
    assert!(asked[0].contains("data:image/jpeg;base64,"));
    // Neither the photo's name nor its folder's.
    for part in ["DSC_0002", "Private folder"] {
        assert!(!asked[0].contains(part), "{part} was sent");
    }

    // The key is in no file of Imai's.
    h.state_mut().finish();
    let mut dirs = vec![settings.path().to_path_buf()];
    let mut files = 0;
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            } else if e.path().extension().is_some_and(|x| x == "lock") {
                // Held by the window until it closes, and Windows lets nobody read it then.
                assert_eq!(e.metadata().unwrap().len(), 0);
            } else {
                files += 1;
                let text = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
                assert!(!text.contains(KEY), "{}", e.path().display());
            }
        }
    }
    assert!(files > 0);
}

#[test]
fn a_wrong_or_missing_key_leaves_the_offline_names_and_says_why() {
    let ai = pretend_ai::start(DRONGO, "another-key");
    let (_tmp, mut h) = app(None);
    choose(&mut h, &ai);
    name_picks(&mut h);
    assert_eq!(outcome(&h, 0).0, Outcome::Sure);
    assert_eq!(outcome(&h, 1).0, Outcome::Check);
    let why = |h: &Harness<'_, ImaiApp>| {
        h.state()
            .viewer
            .as_ref()
            .unwrap()
            .names
            .problem
            .clone()
            .unwrap()
    };
    assert!(why(&h).starts_with("No second opinion"), "{}", why(&h));
    assert_eq!(
        ai.asked.lock().unwrap().len(),
        1,
        "a refusal is not repeated"
    );

    h.state_mut().settings.ai.service = "claude".into();
    name_picks(&mut h);
    assert!(why(&h).contains("needs your own key"), "{}", why(&h));
}

/// The Names window on the unsure photo, already named offline.
fn on_the_unsure_one(h: &mut Harness<'_, ImaiApp>) {
    name_picks(h);
    let ctx = h.ctx.clone();
    h.state_mut().open_names(&ctx);
    h.state_mut().viewer.as_mut().unwrap().go(1);
    h.step();
    h.step();
}

fn idle(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        h.state().viewer.as_ref().unwrap().names.asking.is_none()
    });
    h.step();
    h.step();
}

#[test]
fn one_photo_is_asked_about_when_the_user_presses_ask() {
    let ai = pretend_ai::start(DRONGO, KEY);
    let (_tmp, mut h) = app(None);
    choose(&mut h, &ai);
    h.state_mut().settings.ai.on = false;
    on_the_unsure_one(&mut h);
    assert_eq!(ai.asked.lock().unwrap().len(), 0, "nothing by itself");

    // Without its key: said beside the photo, with the way to Settings.
    click(&mut h, "Ask Your own AI");
    idle(&mut h);
    h.get_by_label_contains("wrong key");
    let keys = h.state().settings.ai.key_id();
    h.state().keys().set(&keys, Some(KEY)).unwrap();
    ai.asked.lock().unwrap().clear();

    click(&mut h, "Ask Your own AI");
    idle(&mut h);
    let asked = ai.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains("data:image/jpeg;base64,"));
    for part in ["DSC_0002", "Private folder"] {
        assert!(!asked[0].contains(part), "{part} was sent");
    }
    // First, and still the user's to choose, though the AI is 95 % sure.
    assert_eq!(outcome(&h, 1), (Outcome::Check, DRONGO.into()));
    h.get_by_label_contains("Your own AI suggests");
    h.key_press(Key::Num1);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    let e = v.names.get(&photo_id(&v.lib.photos[1])).unwrap();
    assert_eq!(e.confirmed.as_ref().unwrap().common, DRONGO);
}

#[test]
fn a_picture_and_a_question_are_copied_and_the_answer_is_pasted_back() {
    let (_tmp, mut h) = app(None);
    on_the_unsure_one(&mut h);
    let mut copied = Vec::new();
    let mut step = |h: &mut Harness<'_, ImaiApp>| {
        h.step();
        copied.extend(h.output().platform_output.commands.iter().cloned());
    };
    h.get_by_role_and_label(Role::Button, "Copy for an AI app")
        .click_accesskit();
    let begun = std::time::Instant::now();
    while h.query_by_label("Copy the question").is_none() {
        step(&mut h);
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(begun.elapsed().as_secs() < 20);
    }
    h.get_by_role_and_label(Role::Button, "Copy the question")
        .click_accesskit();
    step(&mut h);
    step(&mut h);
    let picture = copied.iter().find_map(|c| match c {
        egui::OutputCommand::CopyImage(i) => Some(i.resolution()),
        _ => None,
    });
    let words = copied.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    // A cut around the animal, not the whole photo of 96 × 96.
    assert!(picture.unwrap()[0] < 96, "{picture:?}");
    assert!(words.unwrap().contains("3 most likely species"));

    let field = "Another name";
    h.get_by_role_and_label(Role::TextInput, field).focus();
    h.step();
    h.get_by_role_and_label(Role::TextInput, field).type_text(
        "1. Greater Racket-tailed Drongo (Genus greater racket-tailed drongo), 80 %, for its long \
         tail streamers. 2. Oriental Magpie-Robin (Genus oriental magpie-robin), 15 %.",
    );
    h.step();
    h.step();
    h.get_by_label_contains("Oriental Magpie-Robin in the answer");
    h.get_by_label_contains("Greater Racket-tailed Drongo in the answer")
        .click_accesskit();
    h.step();
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    let e = v.names.get(&photo_id(&v.lib.photos[1])).unwrap();
    assert_eq!(e.confirmed.as_ref().unwrap().common, DRONGO);
}

#[test]
fn the_second_ai_is_asked_when_the_first_gives_no_answer() {
    let refuses = pretend_ai::start(DRONGO, "another-key");
    let answers = pretend_ai::start(DRONGO, KEY);
    let (_tmp, mut h) = app(None);
    choose(&mut h, &refuses);
    let s = &mut h.state_mut().settings;
    s.ai_backup = s.ai.clone();
    s.ai_backup.address.clone_from(&answers.address);
    s.ai_backup.on = false;
    let second = s.ai_backup.key_id();
    h.state().keys().set(&second, Some(KEY)).unwrap();

    name_picks(&mut h);
    let problem = h.state().viewer.as_ref().unwrap().names.problem.clone();
    assert!(problem.unwrap().contains("wrong key"));
    assert_eq!(
        answers.asked.lock().unwrap().len(),
        0,
        "not chosen: not asked"
    );

    h.state_mut().settings.ai_backup.on = true;
    name_picks(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.names.problem, None);
    assert_eq!(answers.asked.lock().unwrap().len(), 1);
    let e = v.names.get(&photo_id(&v.lib.photos[1])).unwrap();
    assert_eq!(e.guesses[1].name.common, DRONGO);
}
