// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer, headless (no GPU needed): open a generated folder, navigate, decide, zoom, save,
//! and check that panel positions and settings persist.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{harness, make_folder, pump, wait_read, wait_ready};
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
    wait_read(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.len(), f.photos, "RAWs and standalone JPEGs, not sidecars");
    let skipped: Vec<_> = v.lib.skipped.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(skipped, vec!["DSC_9999.NEF"], "the video is not mentioned");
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
    assert!(h.query_all_by_label("1 file was skipped").count() >= 1);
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
        Some(imai_app::picker::Purpose::Home)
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
    h.get_by_label("All 30");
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
    // Hold Space (chosen in Settings): a peek at 100 %, released back to fit.
    h.state_mut().settings.space_peek = true;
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
fn panels_sit_beside_the_photo_in_order_and_their_state_persists() {
    let _serial = serial();
    let f = make_folder(10);
    let settings = tempfile::tempdir().unwrap();
    {
        let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
        wait_ready(&mut h);
        h.key_press(egui::Key::Escape); // the skipped-files pop-up
        h.step();
        h.step();
        // The right-hand panel holds the Close-up (the face), then Histogram, then Info.
        let side = h.state().side_panel_rect().unwrap();
        let ctx = h.ctx.clone();
        let screen = ctx.content_rect();
        assert!(
            (side.max.x - screen.max.x).abs() < 1.0,
            "{side:?} {screen:?}"
        );
        let y = |t: &str| {
            h.get(egui_kittest::kittest::by().label(t).role(Role::Label))
                .rect()
                .min
                .y
        };
        let (hist, info, close) = (y("Histogram"), y("Info"), y("Close-up"));
        assert!(close < hist && hist < info, "{hist} {info} {close}");
        for t in ["Histogram", "Info", "Close-up"] {
            let r = h
                .get(egui_kittest::kittest::by().label(t).role(Role::Label))
                .rect();
            assert!(side.contains(r.center()), "{t} {r:?} outside {side:?}");
        }
        // The photo is drawn left of the panel, never under it.
        let loupe = h.state().viewer.as_ref().unwrap().loupe_rect().unwrap();
        assert!(loupe.max.x <= side.min.x + 0.5, "{loupe:?} {side:?}");
        // Fold the first, the Close-up; it stays folded in the next run.
        h.get_all_by_label("Collapse").next().unwrap().click();
        h.step();
        h.step();
        h.state_mut().settings.read_ahead = 5;
        h.state_mut().finish();
    }
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    assert_eq!(h.state().settings.read_ahead, 5);
    assert!(h.state().settings.panel("close-up").collapsed);
    assert!(!h.state().settings.panel("info").collapsed);
}

#[test]
fn settings_from_floating_panels_still_load() {
    // Earlier versions saved `docked` and `pos` for each panel; they are ignored.
    let s = imai_app::settings::Settings::from_json(
        br#"{"panels":{"info":{"open":false,"collapsed":true,"docked":false,"pos":[10.0,20.0]}}}"#,
    );
    let info = s.panel("info");
    assert!(!info.open && info.collapsed);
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
    // The RAW is what was picked: its JPEG is not copied unless Settings says so.
    assert!(!picks.join("DSC_0005.JPG").exists());
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        let all = v.all_photos();
        v.cull.set_copy_jpegs(true, &all);
    }
    h.state_mut()
        .wait_writes(std::time::Duration::from_secs(30));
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
    // Filed by photo id (path and size).
    let files_of = |rel: &str| {
        doc.photos
            .iter()
            .find(|(id, _)| imai_cull::book::rel_of(id) == rel)
            .map_or(0, |(_, p)| p.files.len())
    };
    assert_eq!(files_of("DSC_0005.NEF"), 2);
    assert_eq!(files_of("PRE_0010.JPG"), 1);
    // Every write was reported on the status line.
    let v = h.state().viewer.as_ref().unwrap();
    let copied = v
        .cull
        .status
        .iter()
        .filter(|l| l.text.starts_with("Copied "))
        .count();
    assert_eq!(copied, 3);
    assert_eq!(v.cull.failures, Vec::<String>::new());
    h.state_mut().settings.finish_by_itself = false;
    // Saving now (Ctrl+S) finds everything there and shows the summary.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    pump(&mut h, |h| {
        !h.state().is_saving() && h.state().summary().is_some()
    });
    let s = h.state().summary().unwrap().clone();
    assert_eq!(s.failed, Vec::new(), "{}", s.headline());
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
    h.get_by_role_and_label(Role::Button, "Cull this folder")
        .click();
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
    // …and it opens at the first undecided photo, as Imai 1 did.
    assert_eq!(v.cur, 1);
}

#[test]
fn ctrl_wheel_zooms_like_the_wheel_alone() {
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
    assert!(h.state().viewer.as_ref().unwrap().zoom.scale.is_some());
    // The interface itself is not scaled.
    assert!((h.ctx.zoom_factor() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn space_peek_ends_when_something_else_takes_the_keyboard() {
    let _serial = serial();
    let f = make_folder(10);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.state_mut().settings.space_peek = true;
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
    h.state_mut()
        .wait_writes(std::time::Duration::from_secs(30));
    h.step();
    assert!(
        !out.path().join("Picks").exists(),
        "batch mode copies nothing until Save"
    );
    h.state_mut().settings.finish_by_itself = false;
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

#[test]
fn every_photo_gets_a_score_a_moment_and_each_moment_one_suggestion() {
    let _serial = serial();
    // Six frames: the seventh would be a portrait frame, whose focus point sits elsewhere
    // and starts a moment of its own.
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape); // the skipped-files pop-up
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        // Without the animal models, the sharpest part of the frame has to do.
        (0..v.lib.photos.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.rank.is_some()))
            && v.analysis.suggested_in(0).is_some()
    });
    let v = h.state().viewer.as_ref().unwrap();
    // The generated photos share a camera and capture time: one burst, one moment.
    let n = v.lib.photos.len();
    assert_eq!(v.analysis.moment_frames(0).len(), n);
    assert_eq!(v.analysis.burst_frames(0).len(), n);
    let suggested: Vec<usize> = (0..n)
        .filter(|&i| v.analysis.place(i).unwrap().marks.suggested)
        .collect();
    assert_eq!(suggested.len(), 1);
    assert_eq!(v.analysis.place(suggested[0]).unwrap().rank, Some(1));
    assert!((0..n).all(|i| v.analysis.place(i).unwrap().score.is_some()));
    h.step();
    h.get_by_label("Sharpness");
    h.get_by_label("Moment");
    h.get_by_label("Burst");
}

#[test]
fn measurements_are_kept_and_not_measured_again() {
    let _serial = serial();
    let f = make_folder(6);
    let settings = tempfile::tempdir().unwrap();
    {
        let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
        wait_ready(&mut h);
        pump(&mut h, |h| {
            let v = h.state().viewer.as_ref().unwrap();
            (0..v.lib.photos.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.rank.is_some()))
        });
        h.state_mut().finish();
    }
    let saved = std::fs::read_dir(settings.path().join("analysis"))
        .unwrap()
        .count();
    assert_eq!(saved, 1);
    // Opened again: every score is there in the first frames, from the saved file.
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert!(
        (0..v.lib.photos.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.score.is_some()))
    );
}
#[allow(clippy::expect_used, clippy::unwrap_used)] // a test helper
fn assert_centred(h: &mut egui_kittest::Harness<'_, imai_app::ImaiApp>) {
    h.step();
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    let (strip, cell) = v.strip_rects().expect("a filmstrip");
    let cell = cell.expect("the shown photo's cell is drawn");
    let loupe = v.loupe_rect().expect("a photo area");
    assert!(
        (cell.center().x - strip.center().x).abs() < 1.0,
        "cell {cell:?} not centred in {strip:?}"
    );
    assert!(
        (strip.center().x - loupe.center().x).abs() < 1.0,
        "strip {strip:?} not under the photo {loupe:?}"
    );
}

fn drag(h: &mut egui_kittest::Harness<'_, imai_app::ImaiApp>, from: egui::Pos2, by: egui::Vec2) {
    let to = from + by;
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    for k in 1..=8 {
        #[allow(clippy::cast_precision_loss)]
        let p = from + by * (k as f32 / 8.0);
        h.event(egui::Event::PointerMoved(p));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    h.event(egui::Event::PointerGone);
    h.step();
}

#[test]
fn the_filmstrip_keeps_the_shown_photo_in_the_middle_under_the_photo() {
    let _serial = serial();
    let f = make_folder(30);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    assert_centred(&mut h); // the first photo
    for _ in 0..7 {
        h.key_press(egui::Key::ArrowRight);
    }
    assert_centred(&mut h);
    h.key_press(egui::Key::End);
    assert_centred(&mut h); // the last photo
    h.key_press(egui::Key::Home);
    assert_centred(&mut h);
    // Still centred after the window and the panels change size.
    h.set_size(egui::vec2(1000.0, 700.0));
    assert_centred(&mut h);
    let side = h.state().side_panel_rect().unwrap();
    drag(
        &mut h,
        egui::pos2(side.min.x, side.center().y),
        egui::vec2(-120.0, 0.0),
    );
    assert_centred(&mut h);
}

#[test]
fn the_filmstrip_and_the_right_panel_resize_by_their_edges_and_remember_it() {
    let _serial = serial();
    let f = make_folder(6);
    let settings = tempfile::tempdir().unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    h.step();
    let side = h.state().side_panel_rect().unwrap();
    let (strip, _) = h.state().viewer.as_ref().unwrap().strip_rects().unwrap();
    let (w0, h0) = (side.width(), strip.height());
    let cell0 = h
        .state()
        .viewer
        .as_ref()
        .unwrap()
        .strip_rects()
        .unwrap()
        .1
        .unwrap();

    drag(
        &mut h,
        egui::pos2(side.min.x, side.center().y),
        egui::vec2(-100.0, 0.0),
    );
    drag(
        &mut h,
        egui::pos2(strip.center().x - 200.0, strip.min.y),
        egui::vec2(0.0, -60.0),
    );
    h.step();
    let side = h.state().side_panel_rect().unwrap();
    let (strip, cell) = h.state().viewer.as_ref().unwrap().strip_rects().unwrap();
    assert!(
        side.width() > w0 + 80.0,
        "right panel {w0} -> {}",
        side.width()
    );
    assert!(
        strip.height() > h0 + 40.0,
        "filmstrip {h0} -> {}",
        strip.height()
    );
    // Thumbnails grow with the strip; the photo takes the rest.
    assert!(cell.unwrap().height() > cell0.height() + 40.0);
    let loupe = h.state().viewer.as_ref().unwrap().loupe_rect().unwrap();
    assert!(loupe.max.x <= side.min.x + 1.0 && loupe.max.y <= strip.min.y + 1.0);
    // Nothing large marks the edges: no widget for them in the accessibility tree.
    assert!(h.query_by_label_contains("resize").is_none());

    // Remembered as shares of the window, which hold when it changes size.
    let share = |h: &egui_kittest::Harness<'_, imai_app::ImaiApp>| {
        let side = h.state().side_panel_rect().unwrap();
        let (strip, _) = h.state().viewer.as_ref().unwrap().strip_rects().unwrap();
        let all = h.ctx.content_rect();
        (side.width() / all.width(), strip.height() / all.height())
    };
    let before = share(&h);
    let s = &h.state().settings;
    assert!((s.side_share - before.0).abs() < 0.005 && (s.strip_share - before.1).abs() < 0.005);
    h.set_size(egui::vec2(1900.0, 1050.0));
    h.step();
    h.step();
    let after = share(&h);
    assert!((after.0 - before.0).abs() < 0.005 && (after.1 - before.1).abs() < 0.005);
}

#[test]
fn everything_in_the_right_panel_is_shown_at_every_window_size() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    h.step();
    for (w, tall) in [
        (960.0, 600.0),
        (1092.0, 614.0),
        (1280.0, 800.0),
        (1920.0, 1080.0),
    ] {
        h.set_size(egui::vec2(w, tall));
        for _ in 0..3 {
            h.key_press(egui::Key::ArrowRight);
            h.step();
            h.step();
        }
        let side = h.state().side_panel_rect().unwrap();
        let rows = h.state().viewer.as_ref().unwrap().info_rows();
        assert!(rows.len() > 8, "{rows:?}");
        let mut last = side.min.y;
        for (_, value) in &rows {
            let r = h
                .get_all_by_label(value)
                .map(|n| n.rect())
                .find(|r| side.contains(r.center()))
                .unwrap_or_else(|| panic!("{value:?} at {w}"));
            assert!(side.contains_rect(r), "{value:?} at {w}: {r:?} in {side:?}");
            assert!(
                r.min.y >= last - 0.5,
                "{value:?} at {w} covers the row above"
            );
            last = r.max.y;
        }
        assert!(h.state().info_text() >= 7.0);
    }
}

#[test]
fn j_jumps_to_the_suggested_frame_and_k_keeps_it_and_rejects_the_rest_in_one_step() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    pump(&mut h, |h| {
        h.state()
            .viewer
            .as_ref()
            .unwrap()
            .analysis
            .suggested_in(0)
            .is_some()
    });
    let best = h
        .state()
        .viewer
        .as_ref()
        .unwrap()
        .analysis
        .suggested_in(0)
        .unwrap();
    // The user already picked another frame: it must stay picked.
    let other = usize::from(best == 0);
    h.state_mut().viewer.as_mut().unwrap().go(other);
    h.key_press(egui::Key::P);
    h.step();
    h.step();
    h.key_press(egui::Key::Escape); // the first decision asks where keepers go
    h.step();
    h.key_press(egui::Key::J);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, best);
    h.key_press(egui::Key::K);
    h.step();
    let decisions = |h: &egui_kittest::Harness<'_, imai_app::ImaiApp>| -> Vec<Option<Decision>> {
        let v = h.state().viewer.as_ref().unwrap();
        v.lib
            .photos
            .iter()
            .map(|p| v.cull.marks(p).decision)
            .collect()
    };
    for (i, d) in decisions(&h).iter().enumerate() {
        let want = if i == best || i == other {
            Some(Decision::Pick)
        } else {
            Some(Decision::Reject)
        };
        assert_eq!(*d, want, "photo {i}");
    }
    let note = h.state().viewer.as_ref().unwrap().note.clone().unwrap();
    assert!(note.contains("1 you picked stay picked"), "{note}");
    // One Ctrl+Z undoes the whole moment.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.step();
    for (i, d) in decisions(&h).iter().enumerate() {
        assert_eq!(
            *d,
            (i == other).then_some(Decision::Pick),
            "photo {i} after undo"
        );
    }
}

fn tiles(h: &egui_kittest::Harness<'_, imai_app::ImaiApp>) -> Vec<usize> {
    h.state()
        .viewer
        .as_ref()
        .unwrap()
        .view_rects()
        .iter()
        .map(|t| t.0)
        .collect()
}

fn click(h: &mut egui_kittest::Harness<'_, imai_app::ImaiApp>, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.step();
    h.step();
}

#[test]
#[allow(clippy::many_single_char_names)] // h, f, t, r, v
fn compare_pins_the_suggested_frame_first_and_survey_and_burst_show_them_all() {
    use imai_app::viewer::views::View;
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    pump(&mut h, |h| {
        h.state()
            .viewer
            .as_ref()
            .unwrap()
            .analysis
            .suggested_in(0)
            .is_some()
    });
    let best = h
        .state()
        .viewer
        .as_ref()
        .unwrap()
        .analysis
        .suggested_in(0)
        .unwrap();
    h.key_press(egui::Key::C);
    pump(&mut h, |h| tiles(h).len() == 4);
    let t = tiles(&h);
    assert_eq!(t[0], best, "the suggested frame is pinned first");
    assert!(t.contains(&0) || best == 0);
    // Inside the photo area and not overlapping.
    let rects = h.state().viewer.as_ref().unwrap().view_rects().to_vec();
    let loupe = h.state().viewer.as_ref().unwrap().loupe_rect().unwrap();
    for (a, (_, r)) in rects.iter().enumerate() {
        assert!(loupe.contains_rect(*r));
        for (_, q) in &rects[a + 1..] {
            assert!(!r.intersects(*q), "{r:?} overlaps {q:?}");
        }
    }
    // Click the last tile: it becomes the current photo.
    let (last, r) = *rects.last().unwrap();
    click(&mut h, r.center());
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, last);
    // Shift+C pins the current frame instead.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::C);
    h.step();
    h.step();
    assert_eq!(tiles(&h)[0], last);
    // Shift+X rejects the pinned frame without moving.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::X);
    h.step();
    h.key_press(egui::Key::Escape); // where keepers go: later
    h.step();
    {
        let v = h.state().viewer.as_ref().unwrap();
        assert_eq!(
            v.cull.marks(&v.lib.photos[last]).decision,
            Some(Decision::Reject)
        );
        assert_eq!(v.cur, last);
    }
    // Esc (at fit) leaves the view; V surveys every frame of the moment; B the burst.
    h.key_press(egui::Key::Escape);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().view, View::Single);
    h.key_press(egui::Key::V);
    pump(&mut h, |h| tiles(h).len() == 6);
    h.get_by_label("Frame DSC_0002.NEF");
    h.key_press(egui::Key::V);
    h.key_press(egui::Key::B);
    pump(&mut h, |h| tiles(h).len() == 6);
    assert!(matches!(
        h.state().viewer.as_ref().unwrap().view,
        View::Burst { .. }
    ));
}
#[test]
fn the_scorecard_counts_the_session_and_follows_new_marks() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    h.key_press(egui::Key::P);
    h.step();
    h.step();
    h.key_press(egui::Key::Escape); // where keepers go: later
    h.step();
    h.key_press(egui::Key::X);
    h.step();
    h.state_mut().open_scorecard();
    h.step();
    h.step();
    assert!(h.query_all_by_label("Session scorecard").next().is_some());
    h.get_by_label_contains("6 photos  ·  1 burst  ·  1 kept  ·  1 rejected  ·  4 unmarked");
    h.get_by_label_contains("None yet: findings need at least 40");
    // Shutter speed is shown first; the generated photos are all 1/2000 s.
    h.get_by_label_contains("1 of 2 kept (50 %)");
    // A new mark while it is open is counted at once.
    h.key_press(egui::Key::X);
    h.step();
    h.step();
    h.get_by_label_contains("1 kept  ·  2 rejected  ·  3 unmarked");
    // No output folder yet: saving it waits for one.
    let b = h.get_by_label("Save as CSV and JSON");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&b).is_disabled());
}

/// Waits until every photo is measured, then makes photo `soft` far softer than the rest.
fn with_one_soft_frame(h: &mut egui_kittest::Harness<'_, imai_app::ImaiApp>, soft: usize) {
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        (0..v.lib.photos.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.rank.is_some()))
    });
    let v = h.state_mut().viewer.as_mut().unwrap();
    let id = v.lib.photos[soft].id;
    let mut m = v.analysis.measured(id).flatten().unwrap();
    m.focus = m.focus.map(|f| f * 0.05);
    m.frame *= 0.05;
    v.analysis.set_measured(id, Some(m));
    h.step();
    h.step();
    // The moments are worked out again when the app gets to it.
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.analysis.suggested_in(soft).is_some()
            && v.analysis.place(soft).is_some_and(|p| p.marks.soft)
    });
}

#[test]
fn the_first_pass_puts_soft_frames_last_and_rejects_them_only_when_confirmed() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    h.state_mut().settings.first_pass_rejects = true;
    with_one_soft_frame(&mut h, 1);
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        assert!(v.analysis.place(1).unwrap().marks.soft);
        assert_eq!(
            v.order().last(),
            Some(&1),
            "the soft frame waits at the end"
        );
        assert_eq!(
            v.cull.marks(&v.lib.photos[1]).decision,
            None,
            "only suggested"
        );
    }
    h.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::A,
    );
    h.step();
    h.key_press(egui::Key::Escape); // where keepers go: later
    h.step();
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        assert_eq!(
            v.cull.marks(&v.lib.photos[1]).decision,
            Some(Decision::Reject)
        );
        // Decided, it goes back into place.
        assert_eq!(v.order().get(1), Some(&1));
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.marks(&v.lib.photos[1]).decision, None);
}

#[test]
fn the_last_pass_flags_the_softer_of_two_picks_and_can_put_it_last() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    with_one_soft_frame(&mut h, 2);
    let best = h
        .state()
        .viewer
        .as_ref()
        .unwrap()
        .analysis
        .suggested_in(0)
        .unwrap();
    for i in [best, 2] {
        h.state_mut().viewer.as_mut().unwrap().go(i);
        h.key_press(egui::Key::P);
        h.step();
        h.key_press(egui::Key::Escape);
        h.step();
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::L);
    h.step();
    h.step();
    assert!(h.query_all_by_label("Last pass").next().is_some());
    h.get_by_label_contains("another pick of this moment is sharper");
    h.get_by_label_contains("still undecided: go to the first");
    h.get_by_label("Show flagged picks at the end of the filmstrip")
        .click();
    h.step();
    h.step();
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        assert!(v.flagged_last.contains(&2));
        assert_eq!(v.order().last(), Some(&2));
    }
    // Rejected after the review, it goes back into place.
    h.state_mut().viewer.as_mut().unwrap().go(2);
    h.key_press(egui::Key::X);
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.reorder();
    assert_eq!(v.order().get(2), Some(&2));
    // Esc closes the review and the flags with it.
    h.key_press(egui::Key::Escape);
    h.step();
    assert!(h.state().viewer.as_ref().unwrap().flagged_last.is_empty());
}

#[test]
fn space_backspace_and_delete_work_as_in_imai_1() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    h.key_press(egui::Key::Space);
    h.step();
    assert_eq!(
        h.state().viewer.as_ref().unwrap().cur,
        1,
        "Space: next photo"
    );
    assert!(!h.state().viewer.as_ref().unwrap().peeking);
    h.key_press(egui::Key::Backspace);
    h.step();
    assert_eq!(
        h.state().viewer.as_ref().unwrap().cur,
        0,
        "Backspace: the photo before"
    );
    h.key_press(egui::Key::Delete);
    h.step();
    h.key_press(egui::Key::Escape); // where keepers go: later
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(
        v.cull.marks(&v.lib.photos[0]).decision,
        Some(Decision::Reject)
    );
}

#[test]
fn filters_by_iso_lens_and_time_join_the_decision_filter() {
    use imai_app::viewer::passes::Facets;
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    let v = h.state_mut().viewer.as_mut().unwrap();
    let n = v.order().len();
    let (iso, _) = v.ranges();
    let (lo, hi) = iso.unwrap();
    let lens = v.lenses().first().cloned().unwrap();
    v.set_facets(Facets {
        iso: Some((lo, hi)),
        lens: Some(lens),
        time: None,
        ..Facets::default()
    });
    assert_eq!(
        v.order().len(),
        n,
        "the folder's own ISO and lens hide nothing"
    );
    v.set_facets(Facets {
        iso: Some((hi + 1, hi + 100)),
        ..Facets::default()
    });
    assert_eq!(v.order(), [0usize; 0]);
    v.set_facets(Facets {
        lens: Some("Another lens".to_owned()),
        ..Facets::default()
    });
    assert_eq!(v.order(), [0usize; 0]);
    // Ctrl+Shift+F clears them.
    h.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::F,
    );
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert!(!v.facets.any());
    assert_eq!(v.order().len(), n);
    // Ctrl+F opens the window.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.step();
    h.step();
    assert!(h.query_all_by_label("Filters").next().is_some());
}

#[test]
fn imai_1_keys_work_for_the_aids() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    let shown = |h: &egui_kittest::Harness<'_, imai_app::ImaiApp>| {
        let v = h.state().viewer.as_ref().unwrap();
        (v.show_focus, v.peaking, v.clipping, v.zoom_lock)
    };
    let before = shown(&h);
    for k in [egui::Key::A, egui::Key::E, egui::Key::H, egui::Key::L] {
        h.key_press(k);
    }
    h.step();
    let after = shown(&h);
    assert_eq!(
        after,
        (!before.0, !before.1, !before.2, !before.3),
        "A, E, H and L each toggle"
    );
    // Ctrl+1 is 100 %, F back to fit.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num1);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, Some(1.0));
    h.key_press(egui::Key::F);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, None);
    // / the Close-up panel, Shift+H the Histogram panel, S the filmstrip.
    let open = |h: &egui_kittest::Harness<'_, imai_app::ImaiApp>, n: &str| {
        h.state().settings.panel(n).open
    };
    let (c, hi) = (open(&h, "close-up"), open(&h, "histogram"));
    h.key_press(egui::Key::Slash);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::H);
    h.key_press(egui::Key::S);
    h.step();
    assert_eq!(open(&h, "close-up"), !c);
    assert_eq!(open(&h, "histogram"), !hi);
    assert!(!h.state().settings.show_filmstrip);
    // N goes to the next undecided photo, past decided ones.
    h.key_press(egui::Key::S);
    h.key_press(egui::Key::Home);
    h.key_press(egui::Key::P);
    h.step();
    h.key_press(egui::Key::Escape);
    h.step();
    h.key_press(egui::Key::Home);
    h.key_press(egui::Key::N);
    h.step();
    assert_eq!(h.state().viewer.as_ref().unwrap().cur, 1);
}
