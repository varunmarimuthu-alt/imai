// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Quit asks first when keepers have not been copied or are still being copied, however the
//! window is closed; and the Settings and About windows do not cover each other.

#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::{harness, make_folder, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::session::SaveMode;

/// The commands the last frame sent to the window.
fn sent(h: &Harness<'_, ImaiApp>) -> Vec<ViewportCommand> {
    h.output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .map(|v| v.commands.clone())
        .unwrap_or_default()
}

/// The window's own close button: the system asks, for one frame.
fn close_window(h: &mut Harness<'_, ImaiApp>) -> Vec<ViewportCommand> {
    let events = |h: &mut Harness<'_, ImaiApp>, e: Vec<ViewportEvent>| {
        h.input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .events = e;
    };
    events(h, vec![ViewportEvent::Close]);
    h.step();
    let out = sent(h);
    events(h, Vec::new());
    out
}

fn cancelled(c: &[ViewportCommand]) -> bool {
    c.contains(&ViewportCommand::CancelClose)
}

#[test]
fn with_nothing_to_lose_quit_just_quits() {
    let f = make_folder(12);
    let settings = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    assert!(!cancelled(&close_window(&mut h)));
    // A reject alone is nothing to copy.
    h.key_press(Key::X);
    h.step();
    assert!(!cancelled(&close_window(&mut h)));
    assert!(!h.state().is_asking_to_quit());
}

#[test]
fn picks_that_were_not_copied_are_asked_about_and_stay_keeps_imai_open() {
    let f = make_folder(12);
    let settings = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.state_mut()
        .viewer
        .as_mut()
        .unwrap()
        .decide(Some(imai_app::session::Decision::Pick), false);
    h.step();
    // The output chooser it offers is closed without choosing.
    h.key_press(Key::Escape);
    h.step();
    assert!(cancelled(&close_window(&mut h)));
    h.step();
    h.get_by_label_contains("1 pick has not been copied");
    h.get_by_role_and_label(Role::Button, "Stay").click();
    h.step();
    h.step();
    assert!(!h.state().is_asking_to_quit());

    // Escape stays too.
    assert!(cancelled(&close_window(&mut h)));
    h.key_press(Key::Escape);
    h.step();
    assert!(!h.state().is_asking_to_quit());

    // "Quit anyway" closes, and the second close request is let through.
    close_window(&mut h);
    h.step();
    h.get_by_role_and_label(Role::Button, "Quit anyway").click();
    let mut closing = false;
    for _ in 0..3 {
        h.step();
        closing |= sent(&h).contains(&ViewportCommand::Close);
    }
    assert!(closing);
    assert!(!cancelled(&close_window(&mut h)));
}

#[test]
fn copied_picks_are_not_asked_about_but_batch_ones_are_until_saved() {
    let f = make_folder(12);
    let settings = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out.path().join("Out"));
    h.key_press(Key::P);
    h.step();
    h.state_mut().wait_writes(Duration::from_secs(20));
    assert_eq!(h.state().quit_reason(), None, "live copying has saved it");

    let v = h.state_mut().viewer.as_mut().unwrap();
    v.cull.mode = SaveMode::Batch;
    v.cull.set_mode(SaveMode::Batch, false, &[]);
    h.key_press(Key::P);
    h.step();
    assert!(h.state().quit_reason().is_some());
    h.state_mut().save_now();
    h.state_mut().wait_writes(Duration::from_secs(20));
    assert_eq!(h.state().quit_reason(), None, "saved now");
}

#[test]
fn settings_and_about_do_not_cover_each_other() {
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    h.get_by_label("About Imai").click();
    h.run();
    let rect = |t: &str| {
        h.ctx
            .memory(|m| m.area_rect(imai_app::app::window_id(t)))
            .unwrap()
    };
    let (settings, about) = (rect("Settings"), rect("About Imai"));
    assert!(!settings.intersects(about), "{settings:?} {about:?}");
    let screen = h.ctx.content_rect();
    assert!(screen.contains_rect(settings) && screen.contains_rect(about));
}

/// Audit: marks already copied live are not "not copied" after a change to saving on request.
#[test]
fn copied_marks_stay_copied_when_the_saving_mode_changes() {
    let f = make_folder(6);
    let out = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out.path().join("Out"));
    h.state_mut().wait_writes(Duration::from_secs(20));
    h.key_press(Key::P);
    h.step();
    h.state_mut().wait_writes(Duration::from_secs(20));
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.cull.set_mode(SaveMode::Batch, false, &[]);
    assert_eq!(h.state().quit_reason(), None);
}

/// Audit: a pick made while the chosen output folder is still opening does not ask for one
/// again (a slow drive; seen on Windows in CI).
#[test]
fn an_output_folder_being_opened_is_not_asked_for_again() {
    let f = make_folder(6);
    let out = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out.path().join("Out"));
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert!(v.cull.is_attaching());
    v.decide(Some(imai_app::session::Decision::Pick), true);
    // What the next frame decides, before the folder has opened.
    assert!(v.cull.needs_output && !v.cull.asks_for_output());
    h.step();
    h.state_mut().wait_writes(Duration::from_secs(20));
    h.step();
    assert_eq!(h.state().picker_purpose(), None);
    assert_eq!(h.state().viewer.as_ref().unwrap().cull.pending(), 0);
}
