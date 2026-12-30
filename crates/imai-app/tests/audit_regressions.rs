// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Regression tests from the independent audit of Part 4's app (each failed before its fix).

#![allow(clippy::unwrap_used, clippy::panic, missing_docs)]

mod common;

use std::time::{Duration, Instant};

use common::{harness, make_folder, wait_ready};
use egui::{Key, Modifiers};
use imai_app::session::{Decision, SaveMode};
use imai_cull::book::Edit;

fn setup(n: usize) -> (common::Folder, tempfile::TempDir, tempfile::TempDir) {
    let f = make_folder(n);
    (
        f,
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    )
}

/// A1: Stop during a batch save leaves the save "running" for ever.
#[test]
fn a1_stop_save_never_clears() {
    let (f, settings, out_tmp) = setup(400);
    let out = out_tmp.path().join("Out");
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        let all = v.all_photos();
        v.cull.set_mode(SaveMode::Batch, false, &all);
        v.mark_shown(Edit::Decide(Some(Decision::Pick)));
    }
    h.state_mut().start_save(&ctx, &out);
    h.state_mut().wait_writes(Duration::from_secs(10));
    h.state_mut().save_now();
    // Wait for the save to start, then press Stop.
    let t = Instant::now();
    loop {
        let p = h.state().viewer.as_ref().unwrap().cull.save_progress();
        if let Some((d, _)) = p
            && d > 0
        {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
    h.state().viewer.as_ref().unwrap().cull.stop_save();
    h.state_mut().wait_writes(Duration::from_secs(20));
    for _ in 0..5 {
        h.step();
    }
    let v = h.state().viewer.as_ref().unwrap();
    eprintln!(
        "pending {} progress {:?} summary {:?}",
        v.cull.pending(),
        v.cull.save_progress(),
        h.state()
            .summary()
            .map(imai_app::session::Summary::headline)
    );
    assert!(
        !h.state().is_saving(),
        "is_saving stuck after Stop: progress {:?}",
        v.cull.save_progress()
    );
}

/// A2: Undo right after the first decision (which opens the output) does nothing.
#[test]
fn a2_undo_lost_when_output_attached() {
    let (f, settings, out_tmp) = setup(20);
    let out = out_tmp.path().join("Out");
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.key_press(Key::P);
    h.step();
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out);
    h.step();
    {
        let v = h.state().viewer.as_ref().unwrap();
        assert!(v.cull.book.can_undo(), "undo history wiped by attach");
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.decision(&v.lib.photos[0]), None);
}

/// A3: An unmark made while the output drive is away comes back when it is attached again.
#[test]
fn a3_unmark_while_output_away_is_reverted() {
    let (f, settings, out_tmp) = setup(20);
    let out = out_tmp.path().join("Out");
    let away = out_tmp.path().join("Away");
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out);
    h.key_press(Key::P);
    h.step();
    h.state_mut().wait_writes(Duration::from_secs(10));
    let rel = h.state().viewer.as_ref().unwrap().lib.photos[0].rel.clone();
    // The drive goes away; the folder is reopened.
    std::fs::rename(&out, &away).unwrap();
    let root = f.root.clone();
    h.state_mut().open_path(root);
    wait_ready(&mut h);
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        assert!(v.cull.output().is_none());
        let i = v.lib.photos.iter().position(|p| p.rel == rel).unwrap();
        v.go(i);
        v.decide(None, false);
        assert_eq!(v.cull.decision(&v.lib.photos[i]), None);
    }
    h.step();
    // The drive is back; the user chooses it again.
    std::fs::rename(&away, &out).unwrap();
    h.state_mut().start_save(&ctx, &out);
    h.state_mut().wait_writes(Duration::from_secs(10));
    let v = h.state().viewer.as_ref().unwrap();
    let p = v.lib.photos.iter().find(|p| p.rel == rel).unwrap();
    assert_eq!(
        v.cull.decision(p),
        None,
        "unmark lost; copy still present: {}",
        out.join("Picks").join(&rel).exists()
    );
}

/// A4: Switching the output while writes are queued leaves `pending` above zero for ever.
#[test]
fn a4_pending_stuck_after_switching_output() {
    let (f, settings, out_tmp) = setup(200);
    let a = out_tmp.path().join("A");
    let b = out_tmp.path().join("B");
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &a);
    h.state_mut()
        .viewer
        .as_mut()
        .unwrap()
        .mark_shown(Edit::Decide(Some(Decision::Pick)));
    h.state_mut().start_save(&ctx, &b);
    // Two hundred copies, each forced to the disk: a slow disk needs its time. It returns as
    // soon as nothing is left, so only a count that is truly stuck waits this long.
    h.state_mut().wait_writes(Duration::from_secs(120));
    for _ in 0..5 {
        h.step();
    }
    let pending = h.state().viewer.as_ref().unwrap().cull.pending();
    assert_eq!(pending, 0, "status bar would say 'copying…' for ever");
}

/// A5: Filter read-ahead and thumbnails follow photo indices, not the filtered order.
#[test]
fn a5_filter_visible_range_spans_hidden_photos() {
    let (f, settings, _o) = setup(300);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(0);
        v.decide(Some(Decision::Pick), false);
        v.go(299);
        v.decide(Some(Decision::Pick), false);
        v.go(0);
        v.set_filter(imai_app::session::Filter::Picks);
    }
    h.step();
    h.step();
    let busy = h.state().viewer.as_ref().unwrap().busy();
    eprintln!("decodes queued with 2 photos shown: {busy}");
    assert!(busy < 10, "{busy} decodes queued for a 2-photo filter");
}

/// A6: Digits typed in a text field of the folder chooser must not rate the photo.
#[test]
fn a6_typing_in_picker_does_not_mark() {
    let (f, settings, _o) = setup(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.step();
    h.step();
    h.key_press(Key::Num3);
    h.key_press(Key::P);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert!(v.cull.marks(&v.lib.photos[0]).is_empty());
}

/// A7: Reusing one output folder for a second card with the same file names removes the first
/// card's copies.
#[test]
fn a7_second_card_same_output_removes_first_cards_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("A/DCIM");
    let b = tmp.path().join("B/DCIM");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let na = imai_raw::fixtures::nef(1, 0);
    let mut nb = imai_raw::fixtures::nef(6, 0);
    if nb.len() == na.len() {
        nb.extend_from_slice(&[0u8; 4096]);
    }
    std::fs::write(a.join("DSC_0001.NEF"), &na).unwrap();
    std::fs::write(b.join("DSC_0001.NEF"), &nb).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let out = tmp.path().join("Culled");
    let mut h = harness(egui::Theme::Dark, Some(&a), Some(settings.path()));
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out);
    h.key_press(Key::P);
    h.step();
    h.state_mut().wait_writes(Duration::from_secs(10));
    let copy = out.join("Picks/DSC_0001.NEF");
    assert!(copy.exists());
    // Card B, same output folder (offered first by the chooser).
    h.state_mut().open_path(b.clone());
    wait_ready(&mut h);
    h.state_mut().start_save(&ctx, &out);
    h.state_mut().wait_writes(Duration::from_secs(10));
    for _ in 0..3 {
        h.step();
    }
    let st: Vec<String> = h
        .state()
        .viewer
        .as_ref()
        .unwrap()
        .cull
        .status
        .iter()
        .map(|s| s.text.clone())
        .collect();
    eprintln!("status: {st:?}");
    assert!(
        copy.exists(),
        "card A's pick was removed from the output: {st:?}"
    );
}

/// A8: The toolbar's label and star controls have accessible names.
#[test]
fn a8_marks_row_accessible_names() {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let (f, settings, _o) = setup(5);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.step();
    let red = h.query_by_label_contains("Red").is_some();
    let star3 =
        h.query_by_label_contains("★★★").is_some() || h.query_by_label_contains("3 star").is_some();
    for n in h.query_all_by_label_contains("Red") {
        eprintln!(
            "RED node: {:?} {:?}",
            n.accesskit_node().role(),
            n.accesskit_node().label()
        );
    }
    for n in h.query_all_by_label_contains("☆") {
        eprintln!(
            "STAR node: {:?} {:?}",
            n.accesskit_node().role(),
            n.accesskit_node().label()
        );
    }
    for n in h.query_all_by_label_contains("★") {
        eprintln!(
            "STAR node: {:?} {:?}",
            n.accesskit_node().role(),
            n.accesskit_node().label()
        );
    }
    eprintln!("red label named: {red}, 3-star named: {star3}");
    assert!(red && star3);
}
