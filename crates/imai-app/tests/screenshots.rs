// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Renders the window headless with wgpu and saves PNGs of both themes: the empty window, the
//! menus and windows, and the viewer on a generated folder (loupe, filmstrip, panels, zoom,
//! shortcuts sheet, folder chooser, a 1,000-photo filmstrip, a folded panel, save summary), and
//! culling: the output dialog, stars and labels, filters, the list of writes, the Import window.
//!
//! Needs a GPU or a software renderer (Mesa lavapipe on Linux, WARP on Windows), so it is
//! ignored by default. CI's screenshot job runs it:
//!
//! ```text
//! cargo test -p imai-app --test screenshots -- --ignored
//! ```
//!
//! PNGs go to `$IMAI_SCREENSHOT_DIR`, or `target/screenshots`.

// Test helpers: unwrap and expect panic the test, println! names the saved files, and the
// drawing casts small pixel numbers.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::too_many_lines
)]

use std::io::Cursor;
mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use imai_app::session::{Decision, Label};
use imai_app::{AppOptions, ImaiApp};
use imai_cull::book::Edit;

fn out_dir() -> PathBuf {
    std::env::var_os("IMAI_SCREENSHOT_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots"),
        PathBuf::from,
    )
}

fn build(
    theme: egui::Theme,
    open: Option<&Path>,
    settings: Option<&Path>,
) -> Harness<'static, ImaiApp> {
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: settings.map(Path::to_path_buf),
        available_memory: 2 << 30,
        open: open.map(Path::to_path_buf),
        ..AppOptions::default()
    };
    Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .with_pixels_per_point(1.0)
        .with_theme(theme)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        })
}

fn save(h: &mut Harness<'_, ImaiApp>, file: &str) {
    for _ in 0..3 {
        h.step();
    }
    let image = h.render().expect("render with wgpu");
    let path = out_dir().join(file);
    image.save(&path).unwrap();
    println!("saved {}", path.display());
}

/// A photo-like JPEG: a soft sky, a branch and a bird where the fixture's focus point is
/// (75 %, 25 %), carrying the Nikon Z 8 EXIF of `fixtures::nikon_jpeg`.
/// A bird picture, plain JPEG data at a given size (a preview or thumbnail inside a NEF).
fn bird_image(hue: f32, w: u32, h: u32) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    let (bx, by) = (0.75 * w as f32, 0.25 * h as f32);
    // Drawn for 1200 px wide; scaled for other sizes.
    let k = w as f32 / 1200.0;
    for (x, y, p) in img.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let sky = [
            (110.0 + 60.0 * fy + 40.0 * hue) as u8,
            (150.0 + 40.0 * fy) as u8,
            (190.0 - 30.0 * fy - 50.0 * hue) as u8,
        ];
        let mut c = sky;
        // A branch.
        let branch_y = 0.30 * h as f32 + (fx - 0.5) * 60.0 * k;
        if (y as f32 - branch_y).abs() < 9.0 * k && fx > 0.35 {
            c = [70, 52, 38];
        }
        // The bird: body and head.
        let dx = (x as f32 - bx) / (70.0 * k);
        let dy = (y as f32 - by) / (42.0 * k);
        let hx = (x as f32 - bx - 55.0 * k) / (26.0 * k);
        let hy = (y as f32 - by + 30.0 * k) / (24.0 * k);
        if dx * dx + dy * dy < 1.0 || hx * hx + hy * hy < 1.0 {
            c = [(60.0 + 120.0 * hue) as u8, 90, (150.0 - 80.0 * hue) as u8];
        }
        if ((x as f32 - bx - 62.0 * k).powi(2) + (y as f32 - by + 34.0 * k).powi(2)) < 16.0 * k * k
        {
            c = [20, 20, 20];
        }
        *p = image::Rgb(c);
    }
    let mut body = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut body), 88);
    img.write_with_encoder(enc).unwrap();
    body
}

/// A Nikon JPEG of a bird (a pre-capture frame, or the JPEG a camera saves with a RAW).
fn bird_jpeg(hue: f32, pre: bool) -> Vec<u8> {
    let body = bird_image(hue, 1200, 800);
    // Splice the Nikon EXIF segment (right after SOI) in front of the new image.
    let donor = imai_raw::fixtures::nikon_jpeg(pre);
    let seg_len = usize::from(u16::from_be_bytes([donor[4], donor[5]])) + 2;
    let mut out = donor[..2 + seg_len].to_vec();
    out.extend_from_slice(&body[2..]);
    out
}

/// A folder of bird photos (Z 8 NEFs, some RAW + JPEG, two pre-capture JPEGs), with a few
/// decided, plus a video so the skipped list is not empty.
fn bird_folder(n: usize) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Kingfisher 2026-12-20");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..n {
        let hue = (i % 9) as f32 / 8.0;
        let name = format!("DSC_{:04}", 8100 + i);
        if i == 1 || i == 9 {
            // Two pre-capture frames, saved by the camera as JPEGs.
            std::fs::write(root.join(format!("{name}.JPG")), bird_jpeg(hue, true)).unwrap();
            continue;
        }
        // Z 8 NEFs; every third shot RAW + JPEG.
        let nef = imai_raw::fixtures::nef_with(
            1,
            0,
            bird_image(hue, 1200, 800),
            bird_image(hue, 320, 212),
            bird_image(hue, 160, 106),
        );
        std::fs::write(root.join(format!("{name}.NEF")), nef).unwrap();
        if i % 3 == 0 {
            std::fs::write(root.join(format!("{name}.JPG")), bird_jpeg(hue, false)).unwrap();
        }
    }
    (tmp, root)
}

fn wait(h: &mut Harness<'_, ImaiApp>) {
    let t = Instant::now();
    loop {
        h.step();
        let ready = h
            .state_mut()
            .viewer
            .as_mut()
            .is_some_and(|v| v.ready && v.busy() == 0 && v.current_screen_ready());
        if ready {
            break;
        }
        assert!(t.elapsed() < Duration::from_mins(1), "viewer not ready");
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..4 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "needs a GPU or software renderer; run by the CI screenshot job"]
fn screenshots_of_both_themes() {
    std::fs::create_dir_all(out_dir()).unwrap();
    let (_birds, birds) = bird_folder(24);
    let big = common::make_folder(1000);
    for (theme, name) in [
        (egui::Theme::Dark, "imai-dark"),
        (egui::Theme::Light, "imai-light"),
    ] {
        // Before: the empty window, menus and windows.
        let mut h = build(theme, None, None);
        for _ in 0..4 {
            h.run();
        }
        save(&mut h, &format!("{name}.png"));
        h.get_by_role_and_label(Role::Button, "File").click();
        h.run();
        save(&mut h, &format!("{name}-file-menu.png"));
        h.key_press(egui::Key::Escape);
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
        h.run();
        save(&mut h, &format!("{name}-settings.png"));
        h.key_press(egui::Key::Escape);
        h.run();
        h.get_by_role_and_label(Role::Button, "About").click();
        h.run();
        h.get_by_label("About Imai").click();
        h.run();
        save(&mut h, &format!("{name}-about.png"));
        h.key_press(egui::Key::Escape);
        h.run();
        h.get_by_role_and_label(Role::Button, "About").click();
        h.run();
        h.get_by_label("Licences and credits").click();
        h.run();
        save(&mut h, &format!("{name}-licences.png"));
        h.key_press(egui::Key::Escape);
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
        h.step();
        std::thread::sleep(Duration::from_millis(200));
        save(&mut h, &format!("{name}-folder-chooser.png"));
        drop(h);

        // After: the viewer.
        let settings = tempfile::tempdir().unwrap();
        let mut h = build(theme, Some(&birds), Some(settings.path()));
        wait(&mut h);
        h.key_press(egui::Key::Escape); // the skipped pop-up, if any
        h.step();
        {
            let v = h.state_mut().viewer.as_mut().unwrap();
            v.go(0);
            v.decide(Some(Decision::Pick), false);
        }
        // The first decision asks where keepers go.
        h.step();
        h.step();
        std::thread::sleep(Duration::from_millis(200));
        h.step();
        save(&mut h, &format!("{name}-output-dialog.png"));
        let out = tempfile::tempdir().unwrap();
        let ctx = h.ctx.clone();
        h.state_mut().start_save(&ctx, &out.path().join("Keepers"));
        h.key_press(egui::Key::Escape);
        {
            let v = h.state_mut().viewer.as_mut().unwrap();
            for (i, edits) in [
                (0, vec![Edit::Rate(4), Edit::Label(Some(Label::Green))]),
                (1, vec![Edit::Decide(Some(Decision::Reject))]),
                (
                    2,
                    vec![
                        Edit::Decide(Some(Decision::Pick)),
                        Edit::Rate(2),
                        Edit::Label(Some(Label::Red)),
                    ],
                ),
                (3, vec![Edit::Rate(5), Edit::Label(Some(Label::Yellow))]),
                (4, vec![Edit::Decide(Some(Decision::Reject))]),
            ] {
                v.go(i);
                for e in edits {
                    v.mark(e, false);
                }
            }
            v.go(3);
        }
        h.state_mut().wait_writes(Duration::from_secs(30));
        wait(&mut h);
        // The RAW histogram starts after a photo has been shown for 300 ms.
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(25));
            h.step();
        }
        save(&mut h, &format!("{name}-viewer.png"));

        // Filtered to picks, and the list of writes.
        h.get_by_label("Stars or label…").click();
        h.step();
        save(&mut h, &format!("{name}-filter-menu.png"));
        h.get_by_label("Picks 2").click();
        wait(&mut h);
        save(&mut h, &format!("{name}-filter-picks.png"));
        h.state_mut()
            .viewer
            .as_mut()
            .unwrap()
            .set_filter(imai_app::session::Filter::All);
        h.step();
        h.state_mut().show_writes();
        wait(&mut h);
        save(&mut h, &format!("{name}-writes.png"));
        h.state_mut().show_writes();
        h.step();

        h.key_press(egui::Key::Z);
        wait(&mut h);
        save(&mut h, &format!("{name}-zoom-100.png"));
        h.key_press(egui::Key::Z);
        h.step();

        h.key_press(egui::Key::F1);
        h.step();
        save(&mut h, &format!("{name}-shortcuts.png"));
        h.key_press(egui::Key::F1);
        h.step();

        // The Close-up folded to its header, leaving the histogram and Info.
        {
            let mut s = h.state().settings.panel("close-up");
            s.collapsed = true;
            h.state_mut()
                .settings
                .panels
                .insert("close-up".to_owned(), s);
        }
        wait(&mut h);
        save(&mut h, &format!("{name}-panel-folded.png"));
        h.state_mut().settings.panels.remove("close-up");

        // Focus peaking and the clipping view, drawn on the GPU.
        for (key, shot) in [(egui::Key::E, "peaking"), (egui::Key::H, "clipping")] {
            h.key_press(key);
            wait(&mut h);
            save(&mut h, &format!("{name}-{shot}.png"));
            h.key_press(key);
            h.step();
        }
        assert!(h.state().viewer.as_ref().unwrap().overlays_drawn > 0);
        // Compare: the suggested frame pinned first; Survey: the whole moment; the burst.
        for (key, shot) in [
            (egui::Key::C, "compare"),
            (egui::Key::V, "survey"),
            (egui::Key::B, "burst"),
        ] {
            h.key_press(key);
            wait(&mut h);
            save(&mut h, &format!("{name}-{shot}.png"));
            h.key_press(key);
            h.step();
        }

        h.state_mut().settings.finish_by_itself = false;
        // Save keepers: the summary.
        h.state_mut().save_now();
        let t = Instant::now();
        while h.state().summary().is_none() {
            h.step();
            assert!(t.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(10));
        }
        save(&mut h, &format!("{name}-save-summary.png"));
        // Closing the summary of a finished save shows the session scorecard.
        h.key_press(egui::Key::Escape);
        wait(&mut h);
        save(&mut h, &format!("{name}-scorecard.png"));
        h.key_press(egui::Key::Escape);
        h.step();

        // The Import window, empty and after an import.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::I);
        h.step();
        h.step();
        save(&mut h, &format!("{name}-import.png"));
        let work = tempfile::tempdir().unwrap();
        {
            let w = h.state_mut().import_window().unwrap();
            w.set_folder(imai_app::import::Target::Card, birds.clone());
            w.set_folder(
                imai_app::import::Target::Working,
                work.path().join("Photos"),
            );
            w.set_folder(imai_app::import::Target::Backup, work.path().join("Backup"));
        }
        h.step();
        save(&mut h, &format!("{name}-import-cull.png"));
        let w = h.state_mut().import_window().unwrap();
        w.only = true;
        w.set_folder(imai_app::import::Target::Keep, work.path().join("Cards"));
        h.step();
        h.step();
        save(&mut h, &format!("{name}-import-backup.png"));
        let ctx = h.ctx.clone();
        h.state_mut().import_window().unwrap().start(&ctx);
        let t = Instant::now();
        while h
            .state_mut()
            .import_window()
            .is_some_and(|w| w.report().is_none())
        {
            h.step();
            assert!(t.elapsed() < Duration::from_mins(1));
            std::thread::sleep(Duration::from_millis(10));
        }
        h.step();
        h.step();
        save(&mut h, &format!("{name}-import-done.png"));
        drop(h);

        // A thousand photos, deep in the filmstrip.
        let mut h = build(theme, Some(&big.root), None);
        wait(&mut h);
        h.key_press(egui::Key::Escape);
        h.state_mut().viewer.as_mut().unwrap().go(640);
        wait(&mut h);
        save(&mut h, &format!("{name}-1000-photos.png"));
    }
}

#[test]
#[ignore = "needs a GPU or Mesa lavapipe"]
fn screenshots_of_quit_and_both_windows() {
    for (theme, name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        let (_tmp, root) = bird_folder(12);
        let mut h = build(theme, Some(&root), None);
        wait(&mut h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
        h.step();
        h.get_by_role_and_label(Role::Button, "About").click();
        h.step();
        h.step();
        h.get_by_label("About Imai").click();
        for _ in 0..4 {
            h.step();
        }
        save(&mut h, &format!("{name}-settings-and-about.png"));
        h.key_press(egui::Key::Escape);
        h.step();
        h.key_press(egui::Key::Escape);
        h.step();
        h.key_press(egui::Key::P);
        h.step();
        h.step();
        h.key_press(egui::Key::Escape);
        h.step();
        h.input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events = vec![egui::ViewportEvent::Close];
        h.step();
        h.input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .clear();
        for _ in 0..3 {
            h.step();
        }
        save(&mut h, &format!("{name}-quit.png"));
    }
}

#[test]
#[ignore = "needs a GPU or Mesa lavapipe"]
fn screenshots_of_naming() {
    use std::sync::Arc;

    use common::models;
    for (theme, name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        let (_tmp, root) = bird_folder(12);
        // Pretend models tell bright photos from dark ones.
        for i in 0..5u8 {
            let grey = if i % 2 == 0 { 225 } else { 35 };
            std::fs::write(
                root.join(format!("ZZZ_000{i}.JPG")),
                imai_raw::fixtures::plain_jpeg(1200, 800, [grey, 150, 120]),
            )
            .unwrap();
        }
        let fake = Arc::new(models::Fake::default());
        let options = AppOptions {
            jpeg_photos: true,
            reduced_motion: true,
            available_memory: 2 << 30,
            open: Some(root),
            models: models::from(&fake),
            keys: imai_app::ai::KeysFrom(Arc::new(imai_app::ai::SessionKeys::default())),
            ..AppOptions::default()
        };
        let mut h = Harness::builder()
            // A worker may ask for a frame at any time.
            .with_max_steps(20)
            .with_size([1280.0, 800.0])
            .with_pixels_per_point(1.0)
            .with_theme(theme)
            .wgpu()
            .build_eframe(move |cc| {
                imai_app::gpu::install(cc);
                ImaiApp::new(&cc.egui_ctx, options.clone())
            });
        wait(&mut h);
        let n = h.state().viewer.as_ref().unwrap().len();
        for i in (0..n).filter(|i| *i < 3 || *i + 5 >= n) {
            let v = h.state_mut().viewer.as_mut().unwrap();
            v.go(i);
            v.decide(Some(imai_app::session::Decision::Pick), false);
        }
        h.step();
        h.key_press(egui::Key::Escape);
        h.step();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
        for _ in 0..4 {
            h.step();
        }
        save(&mut h, &format!("{name}-names-start.png"));
        let ctx = h.ctx.clone();
        h.state_mut().name_picks(&ctx, false);
        while h.state().viewer.as_ref().unwrap().names.is_running() {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.state_mut().viewer.as_mut().unwrap().go(n - 5);
        h.key_press(egui::Key::Enter);
        h.step();
        h.step();
        save(&mut h, &format!("{name}-names.png"));
        h.key_press(egui::Key::Escape);
        h.step();
        h.state_mut().settings.ai.on = true;
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
        for _ in 0..4 {
            h.step();
        }
        h.get_by_label("Check that it answers").scroll_to_me();
        for _ in 0..8 {
            h.step();
        }
        save(&mut h, &format!("{name}-settings-ai.png"));
        h.key_press(egui::Key::Escape);
        h.step();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
        h.step();
        let out = tempfile::tempdir().unwrap();
        h.state_mut().start_save(&ctx, &out.path().join("Keepers"));
        h.state_mut()
            .wait_writes(std::time::Duration::from_secs(20));
        for _ in 0..4 {
            h.step();
        }
        save(&mut h, &format!("{name}-names-sort.png"));
    }
}

/// Pictures of a folder of the owner's choice with the real models, for the documentation:
/// `IMAI_SHOWCASE` is the folder, its picks are the files whose names start with `P`.
#[test]
#[ignore = "needs a folder, the model pack and ONNX Runtime"]
fn showcase() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE is not set");
        return;
    };
    // Kept between runs when named, so nothing is measured twice.
    let temporary = tempfile::tempdir().unwrap();
    let settings = std::env::var_os("IMAI_SHOWCASE_SETTINGS")
        .map_or_else(|| temporary.path().to_path_buf(), PathBuf::from);
    let out = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings),
        available_memory: 2 << 30,
        open: Some(root),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1360.0, 860.0])
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    wait(&mut h);
    // Opened by hand below, after the picture of the culling itself.
    h.state_mut().settings.notes_when_done = false;
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out.path().join("Keepers"));
    let long = std::time::Duration::from_mins(5);
    h.state_mut().wait_writes(long);
    let settle = |h: &mut Harness<'_, ImaiApp>| {
        for _ in 0..60 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    // Scored first, so every picture shows the scores.
    loop {
        settle(&mut h);
        let v = h.state().viewer.as_ref().unwrap();
        if v.scores_complete() && !v.notes.is_running() {
            break;
        }
    }
    let photos = h.state().viewer.as_ref().unwrap().len();
    for i in 0..photos {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        let d = if v.current().unwrap().name.starts_with('P') {
            imai_app::session::Decision::Pick
        } else {
            imai_app::session::Decision::Reject
        };
        v.decide(Some(d), false);
    }
    h.state_mut().wait_writes(long);
    h.state_mut().viewer.as_mut().unwrap().go_end(false);
    settle(&mut h);
    save(&mut h, "showcase-1-culling.png");
    h.state_mut().open_names(&ctx);
    h.state_mut().name_picks(&ctx, false);
    while h.state().viewer.as_ref().unwrap().names.is_running() {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    settle(&mut h);
    save(&mut h, "showcase-2-names.png");
    h.key_press(egui::Key::Escape);
    h.step();
    h.state_mut().open_notes();
    loop {
        settle(&mut h);
        let v = h.state_mut().viewer.as_mut().unwrap();
        if v.notes.is_ready() && !v.notes.is_running() && v.notes_jobs().0.is_empty() {
            break;
        }
    }
    settle(&mut h);
    save(&mut h, "showcase-3-notes.png");
    h.set_size(egui::vec2(1360.0, 1900.0));
    settle(&mut h);
    save(&mut h, "showcase-4-notes-whole.png");
}

/// The same for bursts nobody has culled yet: what Autopick offers and what it does.
/// `IMAI_SHOWCASE_BURSTS` is the folder.
#[test]
#[ignore = "needs a folder, the model pack and ONNX Runtime"]
fn showcase_autopick() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut h = build(egui::Theme::Dark, Some(&root), Some(settings.path()));
    // As the window reports it; the harness assumes less.
    h.input_mut().max_texture_side = Some(8192);
    wait(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().start_save(&ctx, &out.path().join("Keepers"));
    h.state_mut().settings.autopick = true;
    let settle = |h: &mut Harness<'_, ImaiApp>| {
        for _ in 0..60 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    loop {
        settle(&mut h);
        let v = h.state().viewer.as_ref().unwrap();
        if v.scores_complete() && !v.notes.is_running() {
            break;
        }
    }
    // What it chose, for whoever made the folder to check.
    let v = h.state().viewer.as_ref().unwrap();
    for (i, p) in v.lib.photos.iter().enumerate() {
        let best = v.analysis.suggested_in(i) == Some(i);
        println!("{} {:?} {best}", p.name, v.quality(i).map(|q| q.0));
    }
    h.state_mut().open_autopick();
    settle(&mut h);
    save(&mut h, "showcase-5-autopick.png");
    h.state_mut().autopick();
    h.state_mut().viewer.as_mut().unwrap().jump_suggested();
    settle(&mut h);
    save(&mut h, "showcase-6-autopicked.png");
}

/// Culling group by group: the question at first start, then the second group half done.
/// `IMAI_SHOWCASE_BURSTS` is the folder.
#[test]
#[ignore = "needs a folder of bursts"]
fn showcase_groups() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        open: Some(root),
        ask_first: true,
        keys: common::with_a_key(),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1360.0, 860.0])
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    h.input_mut().max_texture_side = Some(8192);
    h.state_mut().settings.keepers_home = Some(settings.path().to_string_lossy().into());
    wait(&mut h);
    for (n, w, tall) in [(1, 960.0, 600.0), (2, 1360.0, 860.0)] {
        h.set_size(egui::vec2(w, tall));
        h.step();
        h.step();
        save(&mut h, &format!("showcase-10-keys-{n}.png"));
    }
    h.key_press(egui::Key::Escape);
    h.step();
    h.step();
    save(&mut h, "showcase-7-how-to-cull.png");
    h.get_by_label("Group by group").click();
    h.step();
    let t = Instant::now();
    while !h.state().viewer.as_ref().unwrap().scores_complete() && t.elapsed().as_secs() < 90 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.keep_current();
    v.decide(Some(Decision::Pick), true);
    for _ in 0..200 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    save(&mut h, "showcase-8-groups.png");
}

/// The face grid with a real burst, some faces marked, and the zoom to a face.
/// `IMAI_SHOWCASE_BURSTS` is the folder. Finding the faces takes minutes without a release build.
#[test]
#[ignore = "needs a folder of bursts and the models"]
fn showcase_faces() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        open: Some(root),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1360.0, 860.0])
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    h.input_mut().max_texture_side = Some(8192);
    let s = &mut h.state_mut().settings;
    s.keepers_home = Some(settings.path().to_string_lossy().into());
    s.cull_by = Some(imai_app::settings::CullBy::Groups);
    s.burst_gap = *imai_vision::bursts::BURST_GAP_RANGE.end();
    s.burst_view = Some(imai_app::settings::BurstView::Shortlist);
    let until = |h: &mut Harness<'_, ImaiApp>, done: &dyn Fn(&ImaiApp) -> bool| {
        let t = Instant::now();
        while !done(h.state()) && t.elapsed().as_secs() < 550 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    until(&mut h, &|a| {
        let v = a.viewer.as_ref();
        v.is_some_and(|v| v.ready && v.scores_complete())
    });
    for n in 1..=4 {
        until(&mut h, &|a| {
            let v = a.viewer.as_ref().unwrap();
            v.faces_ready() || !v.shows_faces()
        });
        h.step();
        let v = h.state_mut().viewer.as_mut().unwrap();
        if v.shows_faces() {
            if let Some(i) = v.star(v.cur) {
                v.choose_face(i, Some(true));
            }
            h.step();
            h.step();
            save(&mut h, &format!("showcase-11-faces-{n}.png"));
            let v = h.state_mut().viewer.as_mut().unwrap();
            v.finish_faces();
            v.finish_faces();
        } else {
            v.step_group(true);
        }
        h.step();
        h.step();
    }
}

/// The pages of sorting with real photos and pretend names. `IMAI_SHOWCASE_BURSTS` is the folder.
#[test]
#[ignore = "needs a folder of photos"]
fn showcase_sorting() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        models: common::models::from(&std::sync::Arc::new(common::models::Fake {
            head: true,
            ..common::models::Fake::default()
        })),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1360.0, 860.0])
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    h.input_mut().max_texture_side = Some(8192);
    h.state_mut().settings.keepers_home = Some(settings.path().to_string_lossy().into());
    h.state_mut().settings.naming_place = "little rann of kutch".into();
    let until = |h: &mut Harness<'_, ImaiApp>, done: &dyn Fn(&ImaiApp) -> bool| {
        let t = Instant::now();
        while !done(h.state()) && t.elapsed().as_secs() < 200 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        h.step();
        h.step();
    };
    until(&mut h, &|_| true);
    save(&mut h, "showcase-12-start.png");
    h.state_mut().sort_folder(root);
    until(&mut h, &|a| {
        a.finish_step() == Some(imai_app::app::finish::Step::Ask)
    });
    save(&mut h, "showcase-12-where.png");
    h.get_by_label("Start sorting").click();
    until(&mut h, &|a| {
        a.finish_step() == Some(imai_app::app::finish::Step::Sorted)
    });
    let bird = |common: &str| imai_app::naming::Name {
        group: "birds".into(),
        common: common.into(),
        ..imai_app::naming::Name::default()
    };
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.rename_photos(&[0, 1, 2, 3, 4, 5], Some(&bird("Steppe Eagle")));
    v.rename_photos(&[6, 7, 8, 9, 10], Some(&bird("Laggar Falcon")));
    v.rename_photos(&[11, 12], None);
    h.step();
    h.step();
    save(&mut h, "showcase-12-hub.png");
    h.get_by_label("Look over the species again").click();
    h.step();
    h.step();
    until(&mut h, &|a| a.viewer.as_ref().unwrap().faces_ready());
    h.state_mut().mark_wrong(7);
    h.step();
    h.step();
    save(&mut h, "showcase-12-review.png");
    h.key_press(egui::Key::Enter);
    h.step();
    h.step();
    h.step();
    save(&mut h, "showcase-12-rename.png");
}

/// The panels at three window sizes, with mouse culling on: everything in them is shown.
/// `IMAI_SHOWCASE_BURSTS` is the folder.
#[test]
#[ignore = "needs a folder of bursts"]
fn showcase_window_sizes() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        open: Some(root),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    h.input_mut().max_texture_side = Some(8192);
    h.state_mut()
        .set_cull_by(imai_app::settings::CullBy::Groups);
    h.state_mut().set_mouse_cull(true);
    wait(&mut h);
    let t = Instant::now();
    while !h.state().viewer.as_ref().unwrap().scores_complete() && t.elapsed().as_secs() < 90 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for (n, w, tall) in [(1, 960.0, 600.0), (2, 1280.0, 800.0), (3, 1920.0, 1080.0)] {
        h.set_size(egui::vec2(w, tall));
        for _ in 0..80 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        save(&mut h, &format!("showcase-9-size-{n}.png"));
    }
}

/// Searching a library of the owner's choice (`IMAI_SHOWCASE_LIBRARY`) for `IMAI_SHOWCASE_WORDS`,
/// with the installed search model; a pretend one if there is none.
#[test]
#[ignore = "needs a folder of photos"]
fn showcase_search() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_LIBRARY").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_LIBRARY is not set");
        return;
    };
    let words = std::env::var("IMAI_SHOWCASE_WORDS").unwrap_or_else(|_| "kingfisher".into());
    let real = imai_id::pack::installed_models_dir()
        .is_some_and(|d| imai_id::search::SearchModel::is_installed(&d));
    let models = if real {
        imai_app::naming::ModelsFrom::default()
    } else {
        common::models::from(&std::sync::Arc::new(common::models::Fake {
            search: true,
            ..Default::default()
        }))
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        models,
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()));
    let ctx = h.ctx.clone();
    h.state_mut().add_to_library(&ctx, &root);
    h.state_mut().open_search(&ctx);
    common::pump(&mut h, |h| {
        let r = h.state().library().reading();
        r.first().is_some_and(|r| r.all == Some(r.done))
    });
    h.get_by_label("Search for").type_text(&words);
    common::pump(&mut h, |h| {
        let l = h.state().library();
        let shown = l.found.as_ref().filter(|f| f.0.text == words);
        shown.is_some_and(|f| l.pictures.len() == f.1.len())
    });
    save(&mut h, "showcase-7-search.png");
}

/// The question at the end of a cull.
#[test]
#[ignore = "needs a GPU or a software Vulkan driver"]
fn the_question_at_the_end() {
    let f = common::make_folder(8);
    let settings = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        open: Some(f.root.clone()),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1280.0, 800.0])
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()));
    common::wait_ready(&mut h);
    h.state_mut().settings.keepers_home = Some(home.path().to_string_lossy().into_owned());
    let v = h.state_mut().viewer.as_mut().unwrap();
    for i in 0..3 {
        v.go(i);
        v.decide(Some(imai_app::session::Decision::Pick), false);
    }
    h.state_mut().save_now();
    common::pump(&mut h, |h| h.state().is_notes_open());
    // The list of skipped files.
    h.key_press(egui::Key::Escape);
    h.step();
    save(&mut h, "finish-1-notes.png");
    h.key_press(egui::Key::Escape);
    common::pump(&mut h, |h| {
        h.state().finish_step() == Some(imai_app::app::finish::Step::Ask)
    });
    save(&mut h, "finish-2-question.png");
}

/// The window for a key, the way on over the photo, and new picks, with real photos and pretend
/// names. `IMAI_SHOWCASE_BURSTS` is the folder.
#[test]
#[ignore = "needs a folder of bursts and the models"]
fn showcase_new_picks() {
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        ask_first: true,
        keys: imai_app::ai::KeysFrom(std::sync::Arc::new(imai_app::ai::SessionKeys::default())),
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        open: Some(root),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1360.0, 860.0])
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    h.input_mut().max_texture_side = Some(8192);
    let s = &mut h.state_mut().settings;
    s.keepers_home = Some(settings.path().to_string_lossy().into());
    s.cull_by = Some(imai_app::settings::CullBy::All);
    s.finish_by_itself = false;
    let until = |h: &mut Harness<'_, ImaiApp>, done: &dyn Fn(&ImaiApp) -> bool| {
        let t = Instant::now();
        while !done(h.state()) && t.elapsed().as_secs() < 200 {
            h.step();
            std::thread::sleep(Duration::from_millis(10));
        }
        t.elapsed()
    };
    until(&mut h, &ImaiApp::asks_for_key);
    h.get_by_label("How do I get a key?").click();
    save(&mut h, "showcase-20-key.png");
    h.key_press(egui::Key::Escape);
    h.step();
    h.key_press(egui::Key::Escape);
    h.step();
    let begun = Instant::now();
    for i in 0..6 {
        until(&mut h, &|a| {
            let v = a.viewer.as_ref();
            v.is_some_and(|v| v.closeup_is_ready(i))
        });
        println!("close-up {i} ready after {:?}", begun.elapsed());
    }
    until(&mut h, &|a| {
        a.viewer
            .as_ref()
            .is_some_and(imai_app::viewer::Viewer::scores_complete)
    });
    println!("all after {:?}", begun.elapsed());
    save(&mut h, "showcase-21-closeup.png");
    let name = |common: &str| {
        Some(imai_app::naming::Name {
            group: "birds".into(),
            common: common.into(),
            ..imai_app::naming::Name::default()
        })
    };
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.keep_everything();
    let last = v.len() - 1;
    for i in [2, last] {
        v.go(i);
        v.decide(Some(Decision::Reject), false);
    }
    for (n, r) in v.name_rows().iter().enumerate() {
        let common = ["Steppe Eagle", "Eastern Imperial Eagle"][n % 2];
        v.names.confirm(&r.ids, name(common));
    }
    v.settle_names();
    for i in [2, last] {
        v.go(i);
        v.decide(Some(Decision::Pick), false);
    }
    h.state_mut().wait_writes(Duration::from_mins(2));
    save(&mut h, "showcase-22-next.png");
    h.get_by_label("1  Field Notes").click();
    save(&mut h, "showcase-23-notes.png");
    h.key_press(egui::Key::Escape);
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    for r in v.name_rows().iter() {
        if v.names.of_moment(&r.ids).is_none() {
            v.names.confirm(&r.ids, name("Greater Spotted Eagle"));
        }
    }
    let ctx = h.ctx.clone();
    h.state_mut().sort_keepers(&ctx);
    until(&mut h, &|a| {
        a.finish_step() == Some(imai_app::app::finish::Step::Sorted)
    });
    h.state_mut().wait_writes(Duration::from_mins(2));
    save(&mut h, "showcase-24-sorted.png");
    h.get_by_label("Look over each species").click();
    for _ in 0..200 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    save(&mut h, "showcase-25-review.png");
}

/// The windows of the start, and a real burst in each of the views. `IMAI_SHOWCASE_BURSTS` is the
/// folder.
#[test]
#[ignore = "needs a folder of bursts and the models"]
fn showcase_burst_views() {
    use imai_app::settings::BurstView;
    let Some(root) = std::env::var_os("IMAI_SHOWCASE_BURSTS").map(PathBuf::from) else {
        println!("skipped: IMAI_SHOWCASE_BURSTS is not set");
        return;
    };
    let settings = tempfile::tempdir().unwrap();
    let options = AppOptions {
        jpeg_photos: true,
        reduced_motion: true,
        ask_first: true,
        keys: common::with_a_key(),
        settings_dir: Some(settings.path().to_path_buf()),
        available_memory: 2 << 30,
        open: Some(root),
        ..AppOptions::default()
    };
    let mut h = Harness::builder()
        // A worker may ask for a frame at any time.
        .with_max_steps(20)
        .with_size([1360.0, 860.0])
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |cc| {
            imai_app::gpu::install(cc);
            ImaiApp::new(&cc.egui_ctx, options.clone())
        });
    h.input_mut().max_texture_side = Some(8192);
    let s = &mut h.state_mut().settings;
    s.keepers_home = Some(settings.path().to_string_lossy().into());
    s.burst_gap = *imai_vision::bursts::BURST_GAP_RANGE.end();
    let rest = |h: &mut Harness<'_, ImaiApp>, n: u32| {
        for _ in 0..n {
            h.step();
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    rest(&mut h, 20);
    h.get_by_label("Got it").click();
    rest(&mut h, 20);
    save(&mut h, "showcase-30-basics.png");
    h.get_by_label("Next").click();
    rest(&mut h, 30);
    save(&mut h, "showcase-31-choice.png");
    h.get_by_label("Only the filmstrip").click();
    rest(&mut h, 2);
    let t = Instant::now();
    while t.elapsed().as_secs() < 400
        && !h
            .state()
            .viewer
            .as_ref()
            .is_some_and(|v| v.ready && v.scores_complete())
    {
        rest(&mut h, 2);
    }
    let v = h.state_mut().viewer.as_mut().unwrap();
    let longest = (0..v.len()).max_by_key(|&i| v.analysis.burst_frames(i).len());
    let burst = v.analysis.burst_frames(longest.unwrap());
    for (n, view) in [
        BurstView::Neighbours,
        BurstView::Ribbon,
        BurstView::Winner,
        BurstView::Shortlist,
        BurstView::Filmstrip,
    ]
    .into_iter()
    .enumerate()
    {
        h.state_mut().set_burst_view(view);
        h.state_mut().viewer.as_mut().unwrap().go(burst[2]);
        rest(&mut h, 30);
        if view == BurstView::Shortlist {
            let v = h.state_mut().viewer.as_mut().unwrap();
            for i in [0, 2, 3] {
                v.choose_face(burst[i], Some(true));
            }
        }
        rest(
            &mut h,
            if view == BurstView::Shortlist {
                250
            } else {
                60
            },
        );
        let t = Instant::now();
        while t.elapsed().as_secs() < 400
            && matches!(
                h.state_mut().viewer.as_mut().unwrap().suggestion(),
                Some(imai_app::viewer::keep::Suggestion::Looking(..))
            )
        {
            rest(&mut h, 2);
        }
        rest(&mut h, 60);
        save(&mut h, &format!("showcase-{}-view.png", 32 + n));
    }
}
