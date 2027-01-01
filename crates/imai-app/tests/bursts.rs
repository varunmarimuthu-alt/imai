// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a burst is looked at with: a burst of four, a single shot, and a burst of three.

#![allow(clippy::unwrap_used)]

mod common;

use common::models::{Fake, from};
use common::scene::{photo, taken_at};
use common::{harness_with, pump, wait_ready};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::session::{Decision, Filter};
use imai_app::settings::{BurstView, CullBy};
use imai_app::viewer::keep::Suggestion;

fn open(view: BurstView) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
    let tmp = tempfile::tempdir().unwrap();
    let shots = [0, 100, 200, 300, 20_000, 40_000, 40_100, 40_200];
    for (i, ms) in shots.into_iter().enumerate() {
        let jpeg = taken_at(&photo(if i % 4 == 2 { "" } else { "soft" }, 7), ms);
        std::fs::write(tmp.path().join(format!("DSC_{:04}.JPG", i + 1)), jpeg).unwrap();
    }
    let models = from(&std::sync::Arc::new(Fake {
        head: true,
        ..Fake::default()
    }));
    let mut h = harness_with(egui::Theme::Dark, Some(tmp.path()), None, models);
    let s = &mut h.state_mut().settings;
    s.cull_by = Some(CullBy::Groups);
    s.burst_view = Some(view);
    s.keepers_home = Some(tmp.path().join("away").to_string_lossy().into());
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().scores_complete()
    });
    h.step();
    (tmp, h)
}

fn v<'a>(h: &'a mut Harness<'_, ImaiApp>) -> &'a mut imai_app::viewer::Viewer {
    h.state_mut().viewer.as_mut().unwrap()
}

fn press(h: &mut Harness<'_, ImaiApp>, key: Key) {
    h.key_press(key);
    h.step();
    h.step();
}

fn click(h: &mut Harness<'_, ImaiApp>, label: &str) {
    // A click just after the pictures changed is not one on them.
    std::thread::sleep(std::time::Duration::from_millis(160));
    h.get_by_label(label).click();
    h.step();
    h.step();
}

fn decisions(h: &mut Harness<'_, ImaiApp>) -> String {
    let v = v(h);
    let of = |p| match v.cull.decision(p) {
        Some(Decision::Pick) => 'P',
        Some(Decision::Reject) => 'X',
        None => '-',
    };
    v.lib.photos.iter().map(of).collect()
}

#[test]
fn the_faces_before_and_next_are_beside_the_photo_only_in_a_burst() {
    let (_tmp, mut h) = open(BurstView::Neighbours);
    assert!(v(&mut h).neighbours_on());
    assert!(h.query_by_label("Before: photo 1 of 4").is_none());
    click(&mut h, "Next: photo 2 of 4");
    assert_eq!(v(&mut h).cur, 1);
    h.get_by_label("Before: photo 1 of 4");
    h.get_by_label("Next: photo 3 of 4");
    // The next one's picture is there before it is turned to, and the one before stays.
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.closeup_shows_current() && v.closeup_is_ready(2) && v.closeup_is_ready(0)
    });
    // Culling is as always, and at a single shot so is the window.
    for _ in 0..4 {
        press(&mut h, Key::X);
    }
    assert_eq!((decisions(&mut h).as_str(), v(&mut h).cur), ("XXXX----", 4));
    assert!(!v(&mut h).neighbours_on());
    assert!(h.query_by_label("Info").is_some());
    press(&mut h, Key::P);
    assert!(v(&mut h).neighbours_on());
    assert!(h.query_by_label("Info").is_none());
}

#[test]
fn the_row_of_faces_takes_the_place_of_the_filmstrip_in_a_burst() {
    let (_tmp, mut h) = open(BurstView::Ribbon);
    for n in 1..=4 {
        h.get_by_label(&format!("Photo {n} of 4"));
    }
    click(&mut h, "Photo 3 of 4");
    assert_eq!(v(&mut h).cur, 2);
    press(&mut h, Key::P);
    press(&mut h, Key::X);
    press(&mut h, Key::X);
    press(&mut h, Key::X);
    assert_eq!((decisions(&mut h).as_str(), v(&mut h).cur), ("XXPX----", 4));
    assert!(!v(&mut h).ribbon_on());
    assert!(h.query_by_label("Photo 1 of 4").is_none());
    press(&mut h, Key::PageDown);
    h.get_by_label("Photo 1 of 3");
}

#[test]
fn the_better_one_stays_and_the_burst_is_decided_in_one_step() {
    let (_tmp, mut h) = open(BurstView::Winner);
    assert_eq!(v(&mut h).the_two(), Some((0, 1)));
    press(&mut h, Key::ArrowRight);
    assert_eq!(v(&mut h).the_two(), Some((1, 2)));
    press(&mut h, Key::ArrowRight);
    assert_eq!(v(&mut h).the_two(), Some((2, 3)));
    assert_eq!(v(&mut h).compared(), (2, 3));
    // Back, by the key and by Ctrl+Z: nothing was decided yet.
    press(&mut h, Key::Backspace);
    assert_eq!(v(&mut h).the_two(), Some((1, 2)));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    h.step();
    assert_eq!(v(&mut h).the_two(), Some((0, 1)));
    assert_eq!(decisions(&mut h), "--------");
    // P, X and the rest decide nothing about a single photo here.
    press(&mut h, Key::P);
    press(&mut h, Key::Space);
    press(&mut h, Key::K);
    assert_eq!(
        (decisions(&mut h).as_str(), v(&mut h).the_two()),
        ("--------", Some((0, 1)))
    );
    press(&mut h, Key::ArrowRight);
    click(&mut h, "The next, picture");
    click(&mut h, "The best so far, picture");
    assert_eq!(decisions(&mut h), "XXPX----");
    assert_eq!(v(&mut h).flashes(), Some("Kept 1, rejected 3"));
    assert_eq!((v(&mut h).cur, v(&mut h).shows_winner()), (4, false));
    // One step back takes all of it back.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    h.step();
    assert_eq!(decisions(&mut h), "--------");
    assert!(v(&mut h).shows_winner());
}

#[test]
fn two_can_be_kept_none_can_win_and_what_was_decided_before_stays() {
    let (_tmp, mut h) = open(BurstView::Winner);
    press(&mut h, Key::Escape);
    assert!(!v(&mut h).shows_winner(), "one by one");
    // The second is decided by itself; the rest of the burst is then between three.
    press(&mut h, Key::P);
    assert_eq!(decisions(&mut h), "-P------");
    // It stays so until another burst was looked at.
    for key in [Key::PageDown, Key::PageDown, Key::PageUp, Key::PageUp] {
        press(&mut h, key);
    }
    assert_eq!(v(&mut h).the_two(), Some((0, 2)));
    press(&mut h, Key::ArrowUp);
    assert_eq!(v(&mut h).the_two(), Some((2, 3)));
    press(&mut h, Key::ArrowLeft);
    assert_eq!(decisions(&mut h), "PPPX----");
    press(&mut h, Key::X);
    // X asks before it rejects a whole burst.
    assert!(v(&mut h).shows_winner());
    press(&mut h, Key::X);
    assert_eq!(decisions(&mut h), "PPPXX---");
    h.get_by_label("Reject all? X again");
    press(&mut h, Key::X);
    assert_eq!(decisions(&mut h), "PPPXXXXX");
}

#[test]
fn a_photo_clicked_in_the_filmstrip_or_hidden_by_a_filter_confuses_no_comparison() {
    let (_tmp, mut h) = open(BurstView::Winner);
    // The last one first; then the others still come, each once.
    v(&mut h).go(3);
    h.step();
    assert_eq!(v(&mut h).the_two(), Some((0, 3)));
    press(&mut h, Key::ArrowRight);
    assert_eq!(v(&mut h).the_two(), Some((3, 1)));
    // To the best one itself: it is not compared with itself.
    v(&mut h).go(3);
    h.step();
    assert_eq!(v(&mut h).the_two(), Some((3, 1)));
    press(&mut h, Key::ArrowLeft);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(decisions(&mut h), "XXXP----");
    // Only the picks are shown: a burst of one is no burst.
    v(&mut h).set_filter(Filter::Picks);
    for view in [BurstView::Neighbours, BurstView::Ribbon, BurstView::Winner] {
        h.state_mut().settings.burst_view = Some(view);
        h.step();
        h.step();
        let v = v(&mut h);
        assert!(!v.neighbours_on() && !v.ribbon_on() && !v.shows_winner());
    }
}

#[test]
fn the_view_can_be_changed_in_a_burst() {
    let (_tmp, mut h) = open(BurstView::Filmstrip);
    let on = |h: &mut Harness<'_, ImaiApp>| {
        let v = v(h);
        [
            v.neighbours_on(),
            v.ribbon_on(),
            v.shows_winner(),
            v.shows_faces(),
        ]
    };
    assert_eq!(on(&mut h), [false; 4]);
    for n in 0..4 {
        press(&mut h, Key::W);
        let mut only = [false; 4];
        only[n] = true;
        assert_eq!(on(&mut h), only);
    }
    press(&mut h, Key::W);
    assert_eq!(on(&mut h), [false; 4]);
}

#[test]
fn the_shortlist_shows_those_marked_large() {
    let (_tmp, mut h) = open(BurstView::Shortlist);
    click(&mut h, "Do not keep DSC_0002.JPG");
    click(&mut h, "Do not keep DSC_0003.JPG");
    pump(&mut h, |h| h.state().viewer.as_ref().unwrap().faces_ready());
    click(&mut h, "Take DSC_0002.JPG off the shortlist");
    press(&mut h, Key::Enter);
    assert_eq!(decisions(&mut h), "XXPX----");
}

/// Eight photos measured as `eyes` say (how clear the eye is; 0 for none seen), the faces all
/// sharp, and known before their folder is opened.
fn measured(view: BurstView, eyes: [f32; 8]) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("photos");
    std::fs::create_dir(&dir).unwrap();
    let shots = [0, 100, 200, 300, 20_000, 40_000, 40_100, 40_200];
    let mut known = Vec::new();
    for (i, (ms, eye)) in shots.into_iter().zip(eyes).enumerate() {
        let path = dir.join(format!("DSC_{:04}.JPG", i + 1));
        let jpeg = taken_at(&photo("", 7), ms);
        std::fs::write(&path, &jpeg).unwrap();
        known.push((path, eye));
    }
    let home = tmp.path().join("settings");
    common::models::known_before(&home, &known);
    let fake = std::sync::Arc::new(Fake {
        head: true,
        ..Fake::default()
    });
    let mut h = harness_with(egui::Theme::Dark, None, Some(&home), from(&fake));
    let s = &mut h.state_mut().settings;
    s.cull_by = Some(CullBy::Groups);
    s.burst_view = Some(view);
    s.suggest_keepers = Some(true);
    s.keepers_home = Some(tmp.path().join("away").to_string_lossy().into());
    // What is known is read at the start.
    for _ in 0..20 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.state_mut().open_path(dir);
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().scores_complete()
    });
    h.step();
    h.step();
    (tmp, h)
}

#[test]
fn the_clearest_eye_is_suggested_and_kept_only_when_the_user_says_so() {
    let eyes = [0.52, 0.0, 0.70, 0.40, 0.6, 0.3, 0.0, 0.49];
    for view in [
        BurstView::Filmstrip,
        BurstView::Neighbours,
        BurstView::Ribbon,
        BurstView::Winner,
    ] {
        let (_tmp, mut h) = measured(view, eyes);
        assert_eq!(
            v(&mut h).suggestion(),
            Some(Suggestion::Keep(2)),
            "{view:?}"
        );
        h.get_by_label("Suggested: photo 3 of 4");
        // It stays there while the burst is gone through, and decides nothing.
        v(&mut h).go(3);
        h.step();
        h.step();
        h.get_by_label("Suggested: photo 3 of 4");
        assert_eq!(decisions(&mut h), "--------");
        pump(&mut h, |h| {
            h.state().viewer.as_ref().unwrap().keeper_shown()
        });
        press(&mut h, Key::Enter);
        assert_eq!(decisions(&mut h), "XXPX----", "{view:?}");
        assert_eq!(v(&mut h).cur, 4);
        // A single shot has none; the next burst has no clear eye, and Enter does nothing.
        assert_eq!(v(&mut h).suggestion(), None);
        press(&mut h, Key::Enter);
        press(&mut h, Key::P);
        h.get_by_label("No suggestion");
        press(&mut h, Key::Enter);
        assert_eq!(decisions(&mut h), "XXPXP---", "{view:?}");
        // One step to take back.
        for _ in 0..2 {
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.step();
            h.step();
        }
        assert_eq!(decisions(&mut h), "--------", "{view:?}");
    }
}

#[test]
fn a_suggestion_follows_what_the_user_says() {
    let (_tmp, mut h) = measured(
        BurstView::Filmstrip,
        [0.52, 0.0, 0.70, 0.40, 0.6, 0.3, 0.0, 0.49],
    );
    // Rejected, it is not suggested again; the next best is.
    v(&mut h).go(2);
    h.step();
    press(&mut h, Key::X);
    assert_eq!(decisions(&mut h), "--X-----");
    assert_eq!(v(&mut h).suggestion(), Some(Suggestion::Keep(0)));
    // One picked by the user stays picked beside it.
    v(&mut h).go(3);
    h.step();
    press(&mut h, Key::P);
    v(&mut h).go(1);
    h.step();
    click(&mut h, "Keep it  (Enter)");
    assert_eq!(decisions(&mut h), "PXXP----");
    // Switched off, there is none.
    h.state_mut().settings.suggest_keepers = Some(false);
    v(&mut h).go(5);
    h.step();
    h.step();
    assert_eq!(v(&mut h).suggestion(), None);
    assert!(h.query_by_label("No suggestion").is_none());
}

/// In the smallest window the suggestion, its button and all of Info are still on screen.
#[test]
fn the_suggestion_has_room_in_the_smallest_window() {
    let (_tmp, mut h) = measured(
        BurstView::Filmstrip,
        [0.52, 0.0, 0.70, 0.40, 0.6, 0.3, 0.0, 0.49],
    );
    h.set_size(egui::vec2(960.0, 600.0));
    for view in [BurstView::Filmstrip, BurstView::Neighbours] {
        h.state_mut().set_burst_view(view);
        v(&mut h).go(1);
        for _ in 0..5 {
            h.step();
        }
        let keep = h.get_by_label("Keep it  (Enter)").rect();
        assert!(
            keep.max.x <= 960.0 && keep.max.y <= 600.0,
            "{view:?} {keep:?}"
        );
        if view == BurstView::Filmstrip {
            let info = h.get_by_label("Info").rect();
            assert!(info.min.y >= keep.max.y, "{info:?} {keep:?}");
            let last = h.get_by_label("Preview").rect();
            assert!(last.max.y <= 600.0, "{last:?}");
        }
    }
}
