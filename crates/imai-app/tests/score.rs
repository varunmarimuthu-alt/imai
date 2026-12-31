// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Quality scores in the background, the best frame of a burst in focus, and Autopick, which
//! does nothing until it is turned on and asked.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::models::{Fake, from};
use common::scene::{photo, taken_at};
use common::{harness_with, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::session::Decision;

/// Three bursts of four, ten seconds apart: in the first the third frame is the sharp one, in
/// the second all are sharp, in the third none is.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..12u32 {
        let spoil = match i {
            2 | 4..=7 => "sharp",
            1 | 9 => "smeared",
            _ => "soft",
        };
        let ms = i / 4 * 10_000 + i % 4 * 100;
        let bytes = taken_at(&photo(spoil, i / 4 + 1), ms);
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), bytes).unwrap();
    }
    (tmp, root)
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
    std::fs::read_dir(root)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap().modified().unwrap();
            (p.clone(), (std::fs::read(&p).unwrap(), m))
        })
        .collect()
}

fn open(root: &Path, settings: &Path, change: impl Fn(&mut ImaiApp)) -> Harness<'static, ImaiApp> {
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(root),
        Some(settings),
        from(&Arc::new(Fake {
            head: true,
            ..Fake::default()
        })),
    );
    change(h.state_mut());
    wait_ready(&mut h);
    h
}

fn scored(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.scores_complete() && !v.notes.is_running()
    });
    for _ in 0..3 {
        h.step();
    }
}

fn decisions(h: &Harness<'_, ImaiApp>) -> Vec<Option<Decision>> {
    let v = h.state().viewer.as_ref().unwrap();
    v.lib.photos.iter().map(|p| v.cull.decision(p)).collect()
}

#[test]
fn every_photo_is_scored_while_culling_and_the_best_in_focus_is_marked() {
    let (_tmp, root) = folder();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path(), |_| {});
    scored(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    let of: Vec<u8> = (0..12).map(|i| v.quality(i).unwrap().0).collect();
    assert!(of[2] > 75 && of[4..8].iter().all(|s| *s > 75), "{of:?}");
    assert!(of[0] < 60 && of[8] < 60 && of[1] < 70, "{of:?}");
    // The third frame is the one in focus, for its moment and its burst.
    assert_eq!(v.analysis.suggested_in(0), Some(2));
    assert_eq!(v.best_of_burst(0), Some(2));
    let row = |h: &Harness<'_, ImaiApp>, name: &str| {
        let v = h.state().viewer.as_ref().unwrap();
        let rows = v.info_rows();
        rows.into_iter().find(|r| r.0 == name).unwrap().1
    };
    assert!(row(&h, "Burst").contains("best in focus: DSC_0002.JPG"));
    assert!(row(&h, "Score").contains("/ 100 (on the face) · sharpness"));
    h.key_press(Key::J);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 2);
    assert!(row(&h, "Moment").contains("the sharpest · best in focus"));
    // Nothing was decided, and nothing is measured again next time.
    assert_eq!(decisions(&h), [None; 12]);
    h.state_mut().finish();
    drop(h);
    let mut h = open(&root, settings.path(), |_| {});
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().notes.is_ready()
    });
    assert_eq!(h.state().viewer.as_ref().unwrap().scored(), (12, 12));
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before);
}

#[test]
fn autopick_is_not_there_until_it_is_turned_on() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path(), |_| {});
    scored(&mut h);
    assert!(!h.state().settings.autopick);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.state_mut().open_autopick();
    h.step();
    assert!(h.query_by_label("Pick and reject").is_none());
    h.state_mut().autopick();
    assert_eq!(decisions(&h), [None; 12]);
}

#[test]
fn autopick_shows_what_it_will_do_leaves_the_users_moments_alone_and_is_undone_at_once() {
    use Decision::{Pick, Reject};
    let (_tmp, root) = folder();
    let before = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path(), |a| a.settings.autopick = true);
    // The user began the second burst.
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(5);
    v.decide(Some(Reject), false);
    h.step();
    h.key_press(Key::Escape);
    h.step();
    scored(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.step();
    h.get_by_label("1 will be picked");
    h.get_by_label("6 will be rejected");
    h.get_by_label_contains("4 are left for you");
    h.get_by_role_and_label(Role::Button, "Pick and reject")
        .click_accesskit();
    h.step();
    h.step();
    let d = decisions(&h);
    assert_eq!(
        d[..4],
        [Some(Reject), Some(Reject), Some(Pick), Some(Reject)]
    );
    assert_eq!(d[4..8], [None, Some(Reject), None, None]);
    // No good frame: the best of them waits for the user.
    assert_eq!(d[8..].iter().filter(|x| x.is_none()).count(), 1);
    assert!(!d[8..].contains(&Some(Pick)));
    let auto = |h: &Harness<'_, ImaiApp>, i| h.state().viewer.as_ref().unwrap().is_auto(i);
    assert!(auto(&h, 2) && auto(&h, 0) && !auto(&h, 5) && !auto(&h, 4));

    // One step back, and forth.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    let mut only_mine = [None; 12];
    only_mine[5] = Some(Reject);
    assert_eq!(decisions(&h), only_mine);
    assert!(!auto(&h, 2));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    h.step();
    assert_eq!(decisions(&h), d);
    // The user's word is the last.
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(0);
    v.decide(Some(Reject), false);
    assert!(!auto(&h, 0) && auto(&h, 2));
    h.state_mut().finish();
    drop(h);
    let mut h = open(&root, settings.path(), |_| {});
    scored(&mut h);
    assert_eq!(decisions(&h), d);
    assert!(auto(&h, 2) && !auto(&h, 0), "remembered");
    h.state_mut().finish();
    assert_eq!(snapshot(&root), before);
}

#[test]
fn the_notes_only_adds_what_the_scores_left_out() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path(), |a| a.settings.autopick = true);
    scored(&mut h);
    h.state_mut().autopick();
    h.step();
    h.key_press(Key::Escape);
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    let (jobs, _) = v.notes_jobs();
    assert!(!jobs.is_empty() && jobs.iter().all(|j| j.more.is_some()));
    let best = v.analysis.suggested_in(4);
    let scores: Vec<_> = (0..12).map(|i| v.quality(i)).collect();
    h.state_mut().open_notes();
    pump(&mut h, |h| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.notes_jobs().0.is_empty() && !v.notes.is_running()
    });
    h.get_by_label_contains("decided by Imai, not by you");
    h.key_press(Key::Escape);
    scored(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert!((0..12).all(|i| v.quality(i) == scores[i]));
    assert_eq!(v.analysis.suggested_in(4), best);
}

#[test]
fn a_photo_that_cannot_be_read_again_does_not_hold_up_the_scores() {
    use imai_app::notes::assess::{Job, More, assess};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("DSC_0001.JPG");
    std::fs::write(&path, photo("sharp", 1)).unwrap();
    let bytes = imai_app::decoder::CardBytes::new(1 << 20);
    let mode = imai_raw::ReadMode::Mapped;
    let mut job = Job {
        id: "one".into(),
        path: path.clone(),
        moment: 0,
        focus: Some((0.5, 0.5)),
        raw: false,
        told: None,
        quick: false,
        more: None,
    };
    let seen = assess(&bytes, mode, &job, None, None).unwrap();
    assert!(seen.parts().score().is_some_and(|s| s > 75));
    std::fs::remove_file(&path).unwrap();
    // Not written down as tried: it is tried again when the card is back.
    for more in [More::Closer, More::Room] {
        let mut seen = seen;
        seen.animal = Some([0.2, 0.2, 0.8, 0.8]);
        seen.head = Some([0.5, 0.5, 0.1]);
        job.more = Some((seen, more));
        assert_eq!(assess(&bytes, mode, &job, None, None), None);
    }
}

#[test]
fn a_face_shown_by_the_user_is_measured_there_and_can_be_taken_back() {
    use egui::Vec2;
    let (_tmp, root) = folder();
    let card = snapshot(&root);
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path(), |a| a.settings.score = true);
    scored(&mut h);
    let heads = |h: &Harness<'_, ImaiApp>| -> Vec<[f32; 3]> {
        let v = h.state().viewer.as_ref().unwrap();
        let head = |i| v.assessed(i).unwrap().head.unwrap();
        (0..12).map(head).collect()
    };
    let before = heads(&h);
    h.state_mut().viewer.as_mut().unwrap().go(1);
    h.step();
    h.state_mut()
        .viewer
        .as_mut()
        .unwrap()
        .put_closeup(Vec2::new(0.6, 0.55));
    pump(&mut h, |h| h.query_by_label("This is the face").is_some());
    h.get_by_label("This is the face").click();
    h.step();
    h.step();
    assert!(h.query_by_label("This is the face").is_none());
    scored(&mut h);
    let after = heads(&h);
    let near = |a: [f32; 3], x: f32, y: f32| (a[0] - x).hypot(a[1] - y);
    assert!(near(after[1], 0.6, 0.55) < 0.01, "{:?}", after[1]);
    let v = h.state().viewer.as_ref().unwrap();
    assert!(v.assessed(1).unwrap().face().is_some(), "it is believed");
    assert_eq!(after[4..], before[4..], "other bursts are left alone");
    // Kept with what was measured, and taken back by a double click.
    h.state_mut().viewer.as_mut().unwrap().free_closeup();
    h.step();
    scored(&mut h);
    let again = heads(&h);
    assert!(
        near(again[1], before[1][0], before[1][1]) < 0.1,
        "{again:?}"
    );
    h.state_mut().finish();
    drop(h);
    assert_eq!(snapshot(&root), card);
}
