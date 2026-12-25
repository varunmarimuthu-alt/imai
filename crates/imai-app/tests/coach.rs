// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Coach page: photos of a pretend animal, sharp or spoiled on purpose, are measured,
//! explained and remembered, and never changed.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::models::{Fake, from};
use common::{harness_with, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::coach::report::Kind;
use imai_app::session::Decision;

const W: usize = 640;
const H: usize = 480;

/// Slanted blocks of random grey; the middle half, where the pretend animal is found, smeared
/// or out of focus.
fn photo(spoil: &str, seed: u32) -> Vec<u8> {
    let mut s = seed;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f32::from(u8::try_from(s >> 24).unwrap()) * 0.8 + 20.0
    };
    let cells: Vec<f32> = (0..W / 16 * (H / 16)).map(|_| next()).collect();
    let at = |x: usize, y: usize| {
        let (u, v) = ((x + y / 2) % W, (y + (W - x) / 2) % H);
        cells[v / 16 * (W / 16) + u / 16]
    };
    let around: Vec<(isize, isize)> = match spoil {
        "smeared" => (-8..=8).map(|d| (d, 0)).collect(),
        "soft" => (-6isize..=6)
            .flat_map(|y| (-6isize..=6).map(move |x| (x, y)))
            .filter(|(x, y)| x * x + y * y <= 36)
            .collect(),
        _ => vec![(0, 0)],
    };
    let mut rgb = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for x in 0..W {
            let animal = (W / 4..W * 3 / 4).contains(&x) && (H / 4..H * 3 / 4).contains(&y);
            let v = if animal {
                let sum: f32 = around
                    .iter()
                    .map(|(dx, dy)| at(x.saturating_add_signed(*dx), y.saturating_add_signed(*dy)))
                    .sum();
                #[allow(clippy::cast_precision_loss)]
                let n = around.len() as f32;
                sum / n
            } else {
                at(x, y)
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            rgb.extend([v as u8; 3]);
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
        .encode(
            &rgb,
            u32::try_from(W).unwrap(),
            u32::try_from(H).unwrap(),
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    out.into_inner()
}

/// 22 sharp, 6 smeared, 12 out of focus.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..40u32 {
        let spoil = match i {
            0..22 => "sharp",
            22..28 => "smeared",
            _ => "soft",
        };
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), photo(spoil, i + 1)).unwrap();
    }
    (tmp, root)
}

fn bytes_of(root: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut v: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap().modified().unwrap();
            (p.clone(), std::fs::read(&p).unwrap(), m)
        })
        .collect();
    v.sort();
    v
}

fn open(root: &Path, settings: &Path) -> Harness<'static, ImaiApp> {
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(root),
        Some(settings),
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    h
}

fn cull(h: &mut Harness<'_, ImaiApp>) {
    for i in 0..40 {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        let d = if i < 20 {
            Decision::Pick
        } else {
            Decision::Reject
        };
        v.decide(Some(d), false);
    }
    h.step();
    h.key_press(Key::Escape);
    h.step();
}

fn measured(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.coach.is_ready() && v.coach.progress().is_none() && v.coach_jobs().is_empty()
    });
    h.step();
}

#[test]
fn the_coach_measures_explains_and_remembers() {
    let (_tmp, root) = folder();
    let before = bytes_of(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    // Nothing decided yet: it says so.
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.step();
    h.step();
    h.get_by_label_contains("Pick or reject some photos first");
    h.key_press(Key::Escape);
    h.step();
    assert!(!h.state().is_coach_open());

    cull(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    measured(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    let r = v.coach_report();
    let kinds: std::collections::BTreeMap<_, _> = r.kinds.iter().copied().collect();
    assert_eq!(kinds[&Kind::Kept], 20);
    assert_eq!(kinds[&Kind::Other], 2, "sharp, but rejected");
    assert_eq!(kinds[&Kind::Movement], 6);
    assert_eq!(kinds[&Kind::Focus], 12);
    assert_eq!(r.lessons[0].title, "Work on focus");
    assert!(r.lessons[0].examples.iter().all(|i| *i >= 28));
    h.get_by_label_contains("All 40 decided photos");
    h.get_by_label("1. Work on focus");
    // It stays inside the window, frame after frame.
    let rect = |h: &Harness<'_, ImaiApp>| {
        h.ctx
            .memory(|m| m.area_rect(imai_app::app::window_id("Coach")))
            .unwrap()
    };
    for _ in 0..20 {
        h.step();
    }
    assert!(rect(&h).width() < 900.0, "{:?}", rect(&h));
    assert!(
        h.ctx.content_rect().contains_rect(rect(&h)),
        "{:?}",
        rect(&h)
    );
    h.get_by_label_contains("12 of 40 (30 %) are out of focus");

    // Its examples are pictures that lead to the photo.
    pump(&mut h, |h| {
        let c = &h.state().viewer.as_ref().unwrap().coach;
        r.lessons[0]
            .examples
            .iter()
            .all(|i| matches!(c.pictures.get(i), Some(Some(_))))
    });
    let first = r.lessons[0].examples[0];
    h.step();
    let name = format!("DSC_{first:04}.JPG");
    h.get_by_role_and_label(Role::Button, &name)
        .click_accesskit();
    h.step();
    h.step();
    assert!(!h.state().is_coach_open());
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, first);
    h.state_mut().finish();
    drop(h);

    // The next time nothing is measured again.
    let mut h = open(&root, settings.path());
    h.state_mut().open_coach();
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().coach.is_ready()
    });
    assert_eq!(h.state().viewer.as_ref().unwrap().coach_jobs().len(), 0);
    h.state_mut().finish();
    assert_eq!(bytes_of(&root), before, "the photos are untouched");
}

#[test]
fn it_can_be_stopped_and_gone_on_with_and_closed_in_the_middle() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    cull(&mut h);
    h.state_mut().open_coach();
    pump(&mut h, |h| {
        h.state()
            .viewer
            .as_ref()
            .unwrap()
            .coach
            .progress()
            .is_some_and(|p| p.0 > 1)
    });
    h.get_by_role_and_label(Role::Button, "Stop")
        .click_accesskit();
    h.step();
    pump(&mut h, |h| {
        h.state()
            .viewer
            .as_ref()
            .unwrap()
            .coach
            .progress()
            .is_none()
    });
    let left = h.state().viewer.as_ref().unwrap().coach_jobs().len();
    assert!(left > 0 && left < 40, "{left}");
    h.step();
    h.get_by_label("Go on").click_accesskit();
    h.step();
    h.step();
    let t = std::time::Instant::now();
    h.state_mut().finish();
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

/// Species models that were never downloaded.
struct Missing;

impl imai_app::naming::Models for Missing {
    fn engine(&self) -> Result<(imai_id::engine::Engine, imai_id::locality::Locality), String> {
        Err("no models".into())
    }

    fn species(&self) -> Result<imai_app::naming::SpeciesList, String> {
        Err("no models".into())
    }

    fn finder(&self) -> Result<imai_id::detector::Finder, String> {
        Err("no models".into())
    }
}

fn stored(settings: &Path) -> usize {
    std::fs::read_dir(settings.join("coach")).map_or(0, |d| {
        d.filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("coach-")
        })
        .count()
    })
}

#[test]
fn what_was_measured_without_the_models_does_not_stand_in_the_way_later() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        Some(settings.path()),
        imai_app::naming::ModelsFrom(Arc::new(Missing)),
    );
    wait_ready(&mut h);
    cull(&mut h);
    h.state_mut().open_coach();
    measured(&mut h);
    h.get_by_label_contains("Looked at the focus point instead of the animal");
    h.state_mut().finish();
    drop(h);
    assert_eq!(stored(settings.path()), 0);
    let mut h = open(&root, settings.path());
    h.state_mut().open_coach();
    measured(&mut h);
    let r = h.state_mut().viewer.as_mut().unwrap().coach_report();
    assert_eq!(r.summary.told, 40);
}

#[test]
fn a_photo_behind_the_page_is_not_decided_on() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    cull(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(0);
    h.state_mut().open_coach();
    h.step();
    h.key_press(Key::X);
    h.key_press(Key::ArrowRight);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cur, 0);
    assert_eq!(v.cull.decision(&v.lib.photos[0]), Some(Decision::Pick));
    h.key_press(Key::Escape);
    h.step();
    h.key_press(Key::X);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.decision(&v.lib.photos[0]), Some(Decision::Reject));
}

#[test]
fn opening_another_folder_keeps_what_was_measured_so_far() {
    let (tmp, root) = folder();
    let other = tmp.path().join("Other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("DSC_9000.JPG"), photo("sharp", 7)).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    cull(&mut h);
    h.state_mut().open_coach();
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.coach.progress().is_some_and(|p| p.0 > 3)
    });
    h.state_mut().open_path(other);
    wait_ready(&mut h);
    h.state_mut().finish();
    assert_eq!(stored(settings.path()), 1);
}
