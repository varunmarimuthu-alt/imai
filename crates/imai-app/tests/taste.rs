// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Learning from the user's picks and rejects while they cull.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;

use common::models::{Fake, from};
use common::scene::{photo, taken_at};
use common::{harness_with, pump, wait_ready};
use egui_kittest::Harness;
use imai_app::ImaiApp;
use imai_app::session::Decision;

fn open(settings: &std::path::Path) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
    let tmp = tempfile::tempdir().unwrap();
    for (i, (ms, spoil)) in [(0, "soft"), (100, ""), (200, "soft"), (20_000, "")]
        .into_iter()
        .enumerate()
    {
        let jpeg = taken_at(&photo(spoil, 7), ms);
        std::fs::write(tmp.path().join(format!("DSC_{:04}.JPG", i + 1)), jpeg).unwrap();
    }
    let models = from(&Arc::new(Fake {
        head: true,
        ..Fake::default()
    }));
    let mut h = harness_with(egui::Theme::Dark, Some(tmp.path()), Some(settings), models);
    h.state_mut().settings.keepers_home = Some(tmp.path().join("away").to_string_lossy().into());
    h.state_mut().settings.finish_by_itself = false;
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().scores_complete()
    });
    (tmp, h)
}

fn decide(h: &mut Harness<'_, ImaiApp>, i: usize, d: Option<Decision>) {
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(i);
    v.decide(d, false);
}

fn heard(h: &mut Harness<'_, ImaiApp>, kept: usize, all: usize) {
    // It listens in a moment of rest, every few seconds.
    pump(h, |h| h.state().tastes().known() == (kept, all));
}

#[test]
fn every_decision_of_the_users_is_learned_from_and_only_theirs() {
    let settings = tempfile::tempdir().unwrap();
    let (_tmp, mut h) = open(settings.path());
    // Autopick's own choices teach nothing.
    h.state_mut().settings.autopick = true;
    h.state_mut().autopick();
    assert!(h.state().viewer.as_ref().unwrap().autopicked() > 0);
    decide(&mut h, 1, Some(Decision::Pick));
    decide(&mut h, 0, Some(Decision::Reject));
    heard(&mut h, 1, 2);
    // Changed and taken back: as it stands now.
    decide(&mut h, 0, Some(Decision::Pick));
    decide(&mut h, 1, None);
    heard(&mut h, 1, 1);

    // Off: nothing more is learned, and what was learned stays.
    h.state_mut().settings.learn_culling = false;
    decide(&mut h, 2, Some(Decision::Reject));
    h.state_mut().finish();
    assert_eq!(h.state().tastes().known(), (1, 1));
    let kept = std::fs::read_to_string(settings.path().join("learned/culling.json")).unwrap();
    assert!(!kept.contains("DSC_") && !kept.contains(".JPG"), "{kept}");
}
