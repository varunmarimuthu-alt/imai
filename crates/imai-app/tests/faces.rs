// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The face grid, the zoom to the face, and what is told after a decision: a burst of four, a
//! single shot, and a burst of three.

#![allow(clippy::unwrap_used)]

mod common;

use common::models::{Fake, from};
use common::scene::{photo, taken_at};
use common::{harness_with, pump, wait_ready};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::session::Decision;
use imai_app::settings::{BurstView, CullBy};

fn open(grid: bool) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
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
    s.burst_view = grid.then_some(BurstView::Shortlist);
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
fn each_burst_opens_as_faces_and_enter_decides_it() {
    let (_tmp, mut h) = open(true);
    assert!(v(&mut h).shows_faces());
    assert_eq!(v(&mut h).view_rects().len(), 4);
    // A click marks and decides nothing yet; a second click takes the mark away.
    let click = |h: &mut Harness<'_, ImaiApp>, name: &str| {
        h.get_by_label(name).click();
        h.step();
        h.step();
    };
    click(&mut h, "Do not keep DSC_0002.JPG");
    click(&mut h, "Do not keep DSC_0003.JPG");
    click(&mut h, "Keep DSC_0002.JPG");
    assert_eq!(v(&mut h).faces_chosen(), (1, 4));
    assert_eq!(decisions(&mut h), "--------");
    assert!(h.query_by_label("Keep 1, reject 3  (Enter)").is_some());
    press(&mut h, Key::Enter);
    assert_eq!(decisions(&mut h), "XXPX----");
    assert_eq!(v(&mut h).flashes(), Some("Kept 1, rejected 3"));
    // A single shot is a photo as before; the next burst opens as faces again.
    assert_eq!((v(&mut h).cur, v(&mut h).shows_faces()), (4, false));
    press(&mut h, Key::X);
    assert_eq!(v(&mut h).flashes(), Some("Rejected DSC_0005.JPG"));
    assert_eq!((v(&mut h).cur, v(&mut h).shows_faces()), (5, true));
    // The keyboard does it all too. Nothing marked: Enter asks before it rejects them all.
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::P);
    assert_eq!(v(&mut h).faces_chosen(), (1, 3));
    press(&mut h, Key::X);
    assert_eq!(v(&mut h).faces_chosen(), (0, 3));
    press(&mut h, Key::Enter);
    assert_eq!(decisions(&mut h), "XXPXX---");
    assert!(h.query_by_label("Reject all 3? Enter again").is_some());
    press(&mut h, Key::Enter);
    assert_eq!(decisions(&mut h), "XXPXXXXX");
    // One step back takes the whole burst back.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    h.step();
    assert_eq!(decisions(&mut h), "XXPXX---");
}

#[test]
fn the_grid_is_an_option_and_can_be_left() {
    let (_tmp, mut h) = open(false);
    assert!(!v(&mut h).shows_faces(), "off, unless asked for");
    press(&mut h, Key::T);
    assert!(v(&mut h).shows_faces());
    press(&mut h, Key::Escape);
    assert!(!v(&mut h).shows_faces());
    // With the option on, a burst left for its photos stays that way.
    h.state_mut().settings.burst_view = Some(BurstView::Shortlist);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::Escape);
    press(&mut h, Key::ArrowRight);
    assert!(!v(&mut h).shows_faces());
    press(&mut h, Key::PageDown);
    press(&mut h, Key::PageDown);
    assert!(v(&mut h).shows_faces());
    // The faces come in full detail, and go again with the grid.
    pump(&mut h, |h| h.state().viewer.as_ref().unwrap().faces_ready());
    press(&mut h, Key::T);
    assert!(!v(&mut h).shows_faces() && !v(&mut h).faces_ready());
    // Those kept already are marked when the grid opens again.
    press(&mut h, Key::P);
    press(&mut h, Key::T);
    assert_eq!(v(&mut h).faces_chosen(), (1, 3));
}

#[test]
fn the_zoom_stays_on_the_face_from_photo_to_photo() {
    let (_tmp, mut h) = open(false);
    press(&mut h, Key::D);
    let first = v(&mut h).zoom;
    assert!(first.scale.is_some(), "{first:?}");
    press(&mut h, Key::ArrowRight);
    let next = v(&mut h).zoom;
    assert!(next.scale.is_some(), "{next:?}");
    // F shows this photo whole; the next one is at the face again.
    press(&mut h, Key::F);
    assert!(v(&mut h).zoom.scale.is_none());
    press(&mut h, Key::X);
    assert!(v(&mut h).zoom.scale.is_some());
    press(&mut h, Key::D);
    assert!(v(&mut h).zoom.scale.is_none());
    press(&mut h, Key::ArrowRight);
    assert!(v(&mut h).zoom.scale.is_none());
}

#[test]
fn the_status_bar_says_what_is_left() {
    let (_tmp, mut h) = open(false);
    assert!(h.query_by_label("8 left").is_some());
    press(&mut h, Key::X);
    assert!(h.query_by_label("7 left").is_some());
    for _ in 0..7 {
        press(&mut h, Key::X);
    }
    assert!(h.query_by_label("All decided").is_some());
}
