// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer, headless (no GPU needed): open a generated folder, navigate, decide, zoom, save,
//! and check that panel positions and settings persist.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{harness, make_folder, pump, wait_ready};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use imai_app::session::Decision;

/// The tests in this file run one at a time: two of them measure frame times, which other tests
/// running alongside would distort.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The median of some durations.
fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

#[test]
fn opens_a_folder_lists_photos_and_reports_skipped_files() {
    let _serial = serial();
    let f = make_folder(100);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.len(), f.photos, "RAWs and standalone JPEGs, not sidecars");
    let skipped: Vec<_> = v.lib.skipped.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(skipped, vec!["clip.MOV", "DSC_9999.NEF"]);
    // Sidecars (every fifth NEF that is not a tenth) are hidden but known.
    assert_eq!(
        v.lib.photos.iter().filter(|p| p.sidecar.is_some()).count(),
        10
    );
    // Pre-capture JPEGs carry their flag.
    let pre = v
        .lib
        .photos
        .iter()
        .filter(|p| p.meta.as_ref().is_some_and(|m| m.pre_capture))
        .count();
    assert_eq!(pre, f.pre_capture);
    // The skipped-files pop-up.
    assert!(h.query_all_by_label("2 files were skipped").count() >= 1);
    h.get_by_label("clip.MOV: video");
}

#[test]
fn standalone_jpeg_setting_filters_the_filmstrip() {
    let _serial = serial();
    let f = make_folder(50);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let all = h.state().viewer.as_ref().unwrap().len();
    h.state_mut()
        .viewer
        .as_mut()
        .unwrap()
        .set_standalone(imai_app::library::StandaloneJpegs::Off);
    assert_eq!(
        h.state().viewer.as_ref().unwrap().len(),
        all - f.pre_capture
    );
    h.state_mut()
        .viewer
        .as_mut()
        .unwrap()
        .set_standalone(imai_app::library::StandaloneJpegs::PreCaptureOnly);
    assert_eq!(h.state().viewer.as_ref().unwrap().len(), all);
}

#[test]
fn keyboard_navigation_decisions_undo_and_auto_advance() {
    let _serial = serial();
    let f = make_folder(30);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::ArrowRight);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 1);
    h.key_press(egui::Key::P); // pick photo 1, move to 2
    h.step();
    h.step();
    // The first decision asks where keepers go; closing it keeps the marks.
    assert_eq!(
        h.state().picker_purpose(),
        Some(imai_app::picker::Purpose::Save)
    );
    h.key_press(egui::Key::Escape);
    h.step();
    assert_eq!(h.state().picker_purpose(), None);
    h.get_by_label_contains("Marks are kept but not copied yet");
    h.key_press(egui::Key::X); // reject photo 2, move to 3
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cur, 3);
    assert_eq!(v.cull.decision(&v.lib.photos[1]), Some(Decision::Pick));
    assert_eq!(v.cull.decision(&v.lib.photos[2]), Some(Decision::Reject));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cur, 2, "undo shows the photo it changed");
    assert_eq!(v.cull.decision(&v.lib.photos[2]), None);
    h.key_press(egui::Key::End);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 29);
    h.key_press(egui::Key::Home);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 0);
    let c = h.state_mut().viewer.as_mut().unwrap().counts();
    assert_eq!((c.picks, c.rejects, c.unmarked), (1, 0, 29));
    h.get_by_label("All 30…");
    // Redo puts the reject back.
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::Z,
    );
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.decision(&v.lib.photos[2]), Some(Decision::Reject));
}

#[test]
fn read_ahead_shows_the_next_photo_in_under_50_ms() {
    let _serial = serial();
    let f = make_folder(40);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let mut times = Vec::new();
    for _ in 0..7 {
        // Read-ahead has run: the next photo's screen preview is on the GPU already, so the
        // first frame after the key press shows it.
        let t = Instant::now();
        h.key_press(egui::Key::ArrowRight);
        h.step();
        times.push(t.elapsed());
        assert!(
            h.state_mut()
                .viewer
                .as_mut()
                .unwrap()
                .current_screen_ready(),
            "next photo shown at screen quality in the first frame"
        );
        pump(&mut h, |h| h.state().viewer.as_ref().unwrap().busy() == 0);
    }
    let m = median(times.clone());
    assert!(m < Duration::from_millis(50), "median {m:?} of {times:?}");
}

#[test]
fn zoom_toggles_and_space_peeks_at_100_percent() {
    let _serial = serial();
    let f = make_folder(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Z);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, Some(1.0));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Equals);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, Some(2.0));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num0);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, None);
    // Hold Space: a peek at 100 %, released back to fit.
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert!(h.state().viewer.as_ref().unwrap().peeking);
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert!(!h.state().viewer.as_ref().unwrap().peeking);
}

#[test]
fn panels_show_info_and_toggle_from_the_keyboard() {
    let _serial = serial();
    let f = make_folder(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.get_by_label("Camera");
    h.get_by_label("Exposure");
    h.key_press(egui::Key::I);
    h.step();
    h.step();
    assert!(h.query_by_label("Camera").is_none(), "Info closed");
    assert!(!h.state().settings.panel("info").open);
}

#[test]
fn panel_positions_and_settings_persist_across_runs() {
    let _serial = serial();
    let f = make_folder(10);
    let settings = tempfile::tempdir().unwrap();
    {
        let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
        wait_ready(&mut h);
        h.key_press(egui::Key::Escape); // the skipped-files pop-up
        h.step();
        // Move the Info panel by dragging its title.
        let by = egui_kittest::kittest::by().label("Info").role(Role::Label);
        let title = h.get(by).rect();
        let from = title.center();
        let to = egui::pos2(from.x - 300.0, from.y - 120.0);
        let e = |pressed: bool, pos: egui::Pos2| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.input_mut().events.push(egui::Event::PointerMoved(from));
        h.input_mut().events.push(e(true, from));
        h.step();
        for k in 1..=10u8 {
            let t = f32::from(k) / 10.0;
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(from + (to - from) * t));
            h.step();
        }
        h.input_mut().events.push(e(false, to));
        h.step();
        h.step();
        let moved = h.state().settings.panel("info").pos.unwrap();
        assert!(
            moved[0] < (title.min.x - 200.0) as f32,
            "{moved:?} {title:?}"
        );
        h.state_mut().settings.read_ahead = 5;
        h.state_mut().finish();
    }
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let saved = h.state().settings.panel("info").pos.unwrap();
    assert_eq!(h.state().settings.read_ahead, 5);
    let ctx = h.ctx.clone();
    let rect = h.state().panel_rect(&ctx, "info").unwrap();
    assert!((rect.min.x - saved[0]).abs() < 1.0 && (rect.min.y - saved[1]).abs() < 1.0);
}

#[test]
fn choosing_the_output_copies_picks_with_sidecars_into_picks() {
    let _serial = serial();
    let f = make_folder(10);
    let out = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    // Saved through a symlink, the folder as chosen differs from the writer's resolved root
    // (as every folder does on Windows, where it resolves to `\\?\D:\...`).
    #[cfg(unix)]
    let chosen = {
        let link = out.path().with_extension("link");
        std::os::unix::fs::symlink(out.path(), &link).unwrap();
        link
    };
    #[cfg(not(unix))]
    let chosen = out.path().to_path_buf();
    // Pick photo 5 (DSC_0005.NEF has a JPEG sidecar) and the pre-capture JPEG (PRE_0010).
    let v = h.state_mut().viewer.as_mut().unwrap();
    let i5 = v
        .lib
        .photos
        .iter()
        .position(|p| p.name == "DSC_0005.NEF")
        .unwrap();
    v.go(i5);
    v.decide(Some(Decision::Pick), false);
    let i10 = v
        .lib
        .photos
        .iter()
        .position(|p| p.name == "PRE_0010.JPG")
        .unwrap();
    v.go(i10);
    v.decide(Some(Decision::Pick), false);
    let ctx = h.ctx.clone();
    // Live mode (the default): choosing the output copies the picks made so far.
    h.state_mut().start_save(&ctx, &chosen);
    h.state_mut()
        .wait_writes(std::time::Duration::from_secs(30));
    let picks = out.path().join("Picks");
    for name in ["DSC_0005.NEF", "DSC_0005.JPG", "PRE_0010.JPG"] {
        assert_eq!(
            std::fs::read(picks.join(name)).unwrap(),
            std::fs::read(f.root.join(name)).unwrap(),
            "{name}"
        );
    }
    let list = std::fs::read_to_string(out.path().join("imai-checksums.csv")).unwrap();
    assert_eq!(list.lines().count(), 4);
    // The receipts are in the output folder's session, by photo.
    let doc = imai_cull::ledger::SessionDoc::load(out.path())
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(doc.photos["DSC_0005.NEF"].files.len(), 2);
    assert_eq!(doc.photos["PRE_0010.JPG"].files.len(), 1);
    // Every write was reported on the status line.
    let v = h.state().viewer.as_ref().unwrap();
    let copied = v
        .cull
        .status
        .iter()
        .filter(|l| l.text.starts_with("Copied "))
        .count();
    assert_eq!(copied, 3);
    assert!(v.cull.failures.is_empty(), "{:?}", v.cull.failures);
    // Saving now (Ctrl+S) finds everything there and shows the summary.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    pump(&mut h, |h| {
        !h.state().is_saving() && h.state().summary().is_some()
    });
    let s = h.state().summary().unwrap().clone();
    assert!(s.failed.is_empty(), "{}", s.headline());
    h.get_by_label_contains("copied and verified to");
    #[cfg(unix)]
    std::fs::remove_file(&chosen).unwrap();
}

#[test]
fn folder_chooser_opens_a_typed_folder() {
    let _serial = serial();
    let f = make_folder(5);
    let mut h = harness(egui::Theme::Light, None, None);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.step();
    h.step();
    let field = h.get_by_role(Role::TextInput);
    field.click();
    h.step();
    // Replace the suggested path with the folder's.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.get_by_role(Role::TextInput)
        .type_text(&f.root.to_string_lossy());
    h.step();
    h.key_press(egui::Key::Enter);
    h.step();
    // Four NEFs, DSC_0005.NEF and its JPEG, and the broken NEF: seven photo-like files.
    pump(&mut h, |h| {
        h.query_by_label("7 photos directly in this folder")
            .is_some()
    });
    h.get_by_role_and_label(Role::Button, "Open").click();
    wait_ready(&mut h);
    assert_eq!(h.state().viewer.as_ref().unwrap().len(), 5);
}

#[test]
fn a_thousand_photos_scroll_through_the_virtualised_filmstrip() {
    let _serial = serial();
    // Frame time per step while scrolling: the filmstrip draws and decodes only the visible
    // cells, so 1,000 photos must cost about what 50 do. Medians, so a busy CI machine's odd
    // slow frame does not decide.
    let per_frame = |n: usize| {
        let f = make_folder(n);
        let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
        wait_ready(&mut h);
        assert_eq!(h.state().viewer.as_ref().unwrap().len(), n);
        let mut times = Vec::new();
        for _ in 0..40 {
            let t = Instant::now();
            h.key_press(egui::Key::ArrowRight);
            h.step();
            times.push(t.elapsed());
        }
        assert_eq!(h.state().viewer.as_ref().unwrap().cur, 40);
        h.key_press(egui::Key::End);
        h.step();
        assert_eq!(h.state().viewer.as_ref().unwrap().cur, n - 1);
        median(times)
    };
    // Alternate the runs: a later run in the same process is slower whatever its size, so the
    // order must not decide. The fastest median of each size is compared.
    let mut smalls = Vec::new();
    let mut larges = Vec::new();
    for _ in 0..2 {
        smalls.push(per_frame(50));
        larges.push(per_frame(1000));
    }
    let small = smalls.iter().copied().min().unwrap();
    let large = larges.iter().copied().min().unwrap();
    eprintln!("median frame: 50 photos {smalls:?}, 1,000 photos {larges:?}");
    // Smooth: under two 60 Hz frames even in a debug build on a shared CI machine.
    assert!(large < Duration::from_millis(33), "{large:?} per frame");
    assert!(
        large < small * 3 / 2 + Duration::from_millis(3),
        "frame time grows with the folder: {small:?} vs {large:?}"
    );
}

/// Drags the Info panel by its title by `by`.
fn drag_info_panel(h: &mut egui_kittest::Harness<'_, imai_app::ImaiApp>, by: egui::Vec2) {
    let title = h
        .get(egui_kittest::kittest::by().label("Info").role(Role::Label))
        .rect();
    let from = title.center();
    let to = from + by;
    let e = |pressed: bool, pos: egui::Pos2| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.input_mut().events.push(egui::Event::PointerMoved(from));
    h.input_mut().events.push(e(true, from));
    h.step();
    for k in 1..=10u8 {
        let t = f32::from(k) / 10.0;
        h.input_mut()
            .events
            .push(egui::Event::PointerMoved(from + (to - from) * t));
        h.step();
    }
    h.input_mut().events.push(e(false, to));
    h.step();
    h.step();
}

#[test]
fn reset_panel_positions_moves_a_moved_panel_back() {
    // Regression: Settings → Reset panel positions cleared the saved place, but egui kept the
    // window where it was and the next frame saved that place again.
    let _serial = serial();
    let f = make_folder(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape); // the skipped-files pop-up
    h.step();
    let ctx = h.ctx.clone();
    let before = h.state().panel_rect(&ctx, "info").unwrap();
    drag_info_panel(&mut h, egui::vec2(-300.0, -120.0));
    let moved = h.state().panel_rect(&ctx, "info").unwrap();
    assert!(moved.min.x < before.min.x - 200.0, "{moved:?} {before:?}");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    h.step();
    h.get_by_label("Reset panel positions").click();
    h.step();
    h.step();
    h.step();
    let after = h.state().panel_rect(&ctx, "info").unwrap();
    // Info's default place: 45 grid units from the right edge, 56 from the bottom.
    let screen = ctx.content_rect();
    let default = egui::pos2(screen.max.x - 45.0 * 8.0, screen.max.y - 56.0 * 8.0);
    assert!(
        (after.min - default).length() < 1.0,
        "{after:?} vs default {default:?}"
    );
    assert_eq!(h.state().settings.panel("info").pos, None);
}

#[test]
fn decisions_survive_reopening_the_same_folder_at_once() {
    // The session record is written on the store's thread and read back for the reopened
    // folder on a worker, in that order, so nothing decided a moment ago is lost.
    let _serial = serial();
    let f = make_folder(10);
    let settings = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.key_press(egui::Key::P);
    h.step();
    let first = h.state().viewer.as_ref().unwrap().lib.photos[0].clone();
    h.state_mut().open_path(f.root.clone());
    wait_ready(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.decision(&first), Some(Decision::Pick));
}

#[test]
fn ctrl_wheel_zooms_one_step_per_notch() {
    // Regression: egui turns Ctrl + wheel into a zoom factor, not a scroll, so the loupe's
    // Ctrl + wheel zoom never fired.
    let _serial = serial();
    let f = make_folder(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape); // the skipped-files pop-up
    h.step();
    let centre = egui::pos2(640.0, 330.0);
    h.input_mut().events.push(egui::Event::PointerMoved(centre));
    h.step();
    h.input_mut().events.push(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::COMMAND,
    });
    h.step();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, Some(1.0));
    // The interface itself is not scaled.
    assert!((h.ctx.zoom_factor() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn space_peek_ends_when_something_else_takes_the_keyboard() {
    let _serial = serial();
    let f = make_folder(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert!(h.state().viewer.as_ref().unwrap().peeking);
    // The folder chooser opens while Space is still held: the peek ends.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.step();
    h.step();
    assert!(!h.state().viewer.as_ref().unwrap().peeking);
}

#[test]
fn ctrl_plus_without_a_folder_does_not_scale_the_interface() {
    let _serial = serial();
    let mut h = harness(egui::Theme::Dark, None, None);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Equals);
    h.step();
    h.step();
    assert!((h.ctx.zoom_factor() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn another_folder_does_not_open_while_keepers_are_being_saved() {
    // Regression: opening a folder mid-save replaced the viewer, and when the save finished
    // its receipts and summary were recorded against the new folder's photos.
    let _serial = serial();
    let f = make_folder(10);
    let other = make_folder(5);
    let out = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        let all = v.all_photos();
        v.cull
            .set_mode(imai_app::session::SaveMode::Batch, false, &all);
        v.decide(Some(Decision::Pick), false);
    }
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, out.path());
    h.step();
    assert!(
        !out.path().join("Picks").exists(),
        "batch mode copies nothing until Save"
    );
    // Save starts the batch save; until its report is read, the folder stays open.
    h.state_mut().save_now();
    assert!(h.state().is_saving());
    h.state_mut().open_path(other.root.clone());
    assert!(!h.state().is_opening(), "refused while saving");
    assert_eq!(h.state().viewer.as_ref().unwrap().lib.root, f.root);
    pump(&mut h, |h| {
        !h.state().is_saving() && h.state().summary().is_some()
    });
    h.state_mut().open_path(other.root.clone());
    assert!(h.state().is_opening(), "opens once the save is done");
}
