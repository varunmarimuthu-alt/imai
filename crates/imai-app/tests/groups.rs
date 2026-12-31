// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling group by group: a burst of four, a single shot, and a burst of three.

#![allow(clippy::unwrap_used)]

mod common;

use common::models::{Fake, from};
use common::scene::{photo, taken_at};
use common::{harness_with, pump, wait_ready};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::session::Decision;
use imai_app::settings::CullBy;
use imai_app::{AppOptions, ImaiApp};

fn folder() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    // The third is the only sharp one of the first burst.
    let shots = [
        (0, "soft"),
        (100, "soft"),
        (200, ""),
        (300, "soft"),
        (20_000, ""),
        (40_000, "soft"),
        (40_100, ""),
        (40_200, "soft"),
    ];
    for (i, (ms, spoil)) in shots.into_iter().enumerate() {
        let jpeg = taken_at(&photo(spoil, 7), ms);
        std::fs::write(tmp.path().join(format!("DSC_{:04}.JPG", i + 1)), jpeg).unwrap();
    }
    tmp
}

fn open(by: CullBy) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
    let tmp = folder();
    let models = from(&std::sync::Arc::new(Fake {
        head: true,
        ..Fake::default()
    }));
    let mut h = harness_with(egui::Theme::Dark, Some(tmp.path()), None, models);
    h.state_mut().settings.cull_by = Some(by);
    // No question about where to save in the middle.
    h.state_mut().settings.keepers_home = Some(tmp.path().join("away").to_string_lossy().into());
    wait_ready(&mut h);
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.scores_complete() && v.star(0).is_some() && v.star(5).is_some()
    });
    h.step();
    (tmp, h)
}

fn cur(h: &Harness<'_, ImaiApp>) -> usize {
    h.state().viewer.as_ref().unwrap().cur
}

fn press(h: &mut Harness<'_, ImaiApp>, key: Key) {
    h.key_press(key);
    h.step();
    h.step();
}

fn decisions(h: &Harness<'_, ImaiApp>) -> String {
    let v = h.state().viewer.as_ref().unwrap();
    let of = |p| match v.cull.decision(p) {
        Some(Decision::Pick) => 'P',
        Some(Decision::Reject) => 'X',
        None => '-',
    };
    v.lib.photos.iter().map(of).collect()
}

fn headings(h: &mut Harness<'_, ImaiApp>) -> Vec<String> {
    let v = h.state_mut().viewer.as_mut().unwrap();
    let all = v.headings();
    all.iter()
        .map(|x| format!("{}{}", if x.here { "> " } else { "" }, x.text()))
        .collect()
}

#[test]
fn a_group_is_decided_and_the_next_begins_at_its_first() {
    let (_tmp, mut h) = open(CullBy::Groups);
    // Every photo is in the filmstrip, under the heading of its group.
    assert_eq!(headings(&mut h), ["> Burst of 4", "Single", "Burst of 3"]);
    h.get_by_label_contains("Group 1 of 3, photo 1 of 4");

    // J the star; deciding goes on in the group, then back to what was passed over.
    press(&mut h, Key::J);
    assert_eq!(cur(&h), 2);
    press(&mut h, Key::P);
    assert_eq!(cur(&h), 3);
    press(&mut h, Key::X);
    assert_eq!(cur(&h), 0, "the group's earlier ones are still open");
    press(&mut h, Key::X);
    assert_eq!(
        headings(&mut h),
        ["> Burst of 4 · 1 left", "Single", "Burst of 3"]
    );
    press(&mut h, Key::X);
    assert_eq!((cur(&h), decisions(&h).as_str()), (4, "XXPX----"));
    // The single shot, then the last group, from its first photo.
    press(&mut h, Key::X);
    assert_eq!(cur(&h), 5);
    assert_eq!(
        headings(&mut h),
        ["Burst of 4 · 1 kept", "Single · 0 kept", "> Burst of 3"]
    );
    // K: the whole group in one key.
    press(&mut h, Key::J);
    press(&mut h, Key::K);
    assert_eq!(decisions(&h), "XXPXXXPX");
    assert_eq!(cur(&h), 6, "nothing is left to go to");
    assert!(h.query_by_label("Cull them now").is_none());
}

#[test]
fn what_was_passed_over_is_told_at_the_end_and_comes_up_on_request() {
    for by in [CullBy::Groups, CullBy::All] {
        let (_tmp, mut h) = open(by);
        // The first burst but for one photo, and the single shot.
        for key in [Key::X, Key::ArrowRight, Key::X, Key::X] {
            press(&mut h, key);
        }
        if by == CullBy::Groups {
            assert_eq!(cur(&h), 1, "within a burst it comes round by itself");
            press(&mut h, Key::PageDown);
        }
        assert_eq!((cur(&h), decisions(&h).as_str()), (4, "X-XX----"));
        press(&mut h, Key::ArrowRight);
        for _ in 0..3 {
            press(&mut h, Key::X);
        }
        assert_eq!((cur(&h), decisions(&h).as_str()), (7, "X-XX-XXX"));
        h.get_by_label("2 photos have no decision yet.");
        h.get_by_label("Cull them now").click();
        h.step();
        h.step();
        assert_eq!(cur(&h), 1);
        // One after another, not the decided ones between.
        press(&mut h, Key::P);
        assert_eq!(cur(&h), 4, "{by:?}");
        press(&mut h, Key::P);
        assert_eq!(decisions(&h), "XPXXPXXX");
        assert!(h.query_by_label("Cull them now").is_none());
    }
}

#[test]
fn the_way_back_leads_to_the_photo_being_culled() {
    let (_tmp, mut h) = open(CullBy::All);
    press(&mut h, Key::X);
    press(&mut h, Key::X);
    assert_eq!(cur(&h), 2);
    let v = |h: &mut Harness<'_, ImaiApp>, i| {
        h.state_mut().viewer.as_mut().unwrap().go_aside(i);
        h.step();
    };
    // Nothing to go back to, and going there by oneself is as good.
    assert!(h.state().viewer.as_ref().unwrap().back().is_none());
    v(&mut h, 0);
    assert!(h.state().viewer.as_ref().unwrap().back().is_some());
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowRight);
    assert!(h.state().viewer.as_ref().unwrap().back().is_none());
    // A wrong reject put right, a look at one more, and back.
    v(&mut h, 0);
    press(&mut h, Key::P);
    v(&mut h, 6);
    h.get_by_label("← Back to where you were").click();
    h.step();
    h.step();
    assert_eq!((cur(&h), decisions(&h).as_str()), (2, "PX------"));
    // Culling on from elsewhere: that is the place now.
    v(&mut h, 4);
    for _ in 0..3 {
        press(&mut h, Key::X);
    }
    assert!(h.state().viewer.as_ref().unwrap().back().is_none());
}

#[test]
fn groups_are_stepped_through() {
    let (_tmp, mut h) = open(CullBy::Groups);
    press(&mut h, Key::PageDown);
    assert_eq!(cur(&h), 4);
    press(&mut h, Key::PageDown);
    assert_eq!(cur(&h), 5);
    press(&mut h, Key::PageDown);
    assert_eq!(cur(&h), 5, "the last");
    press(&mut h, Key::PageUp);
    press(&mut h, Key::PageUp);
    assert_eq!(cur(&h), 0);
    // G: all photos, the photo shown stays; deciding goes to the next photo.
    press(&mut h, Key::G);
    assert_eq!(h.state().settings.cull_by, Some(CullBy::All));
    assert_eq!((cur(&h), headings(&mut h).len()), (0, 0));
    press(&mut h, Key::P);
    assert_eq!(cur(&h), 1);
}

#[test]
fn the_first_folder_asks_how_to_cull_once() {
    let tmp = folder();
    for (choice, by) in [("Group by group", CullBy::Groups), ("", CullBy::All)] {
        let options = AppOptions {
            jpeg_photos: true,
            ask_first: true,
            keys: common::with_a_key(),
            open: Some(tmp.path().to_path_buf()),
            ..AppOptions::default()
        };
        let mut h = Harness::builder()
            // A worker may ask for a frame at any time.
            .with_max_steps(20)
            .with_size([1280.0, 800.0])
            .build_eframe(move |cc| ImaiApp::new(&cc.egui_ctx, options.clone()));
        wait_ready(&mut h);
        h.step();
        // The keys come first; nothing is decided behind them.
        assert!(h.query_by_label_contains("How do you want").is_none());
        press(&mut h, Key::P);
        assert_eq!(decisions(&h), "--------");
        h.get_by_label("Got it").click();
        h.step();
        h.step();
        assert!(h.query_by_label("Got it").is_none());
        assert!(h.query_all_by_label_contains("How do you want").count() > 0);
        // Nor behind the question.
        press(&mut h, Key::P);
        assert_eq!(decisions(&h), "--------");
        if choice.is_empty() {
            press(&mut h, Key::Escape);
        } else {
            h.get_by_label(choice).click();
            h.step();
            h.step();
        }
        assert_eq!(h.state().settings.cull_by, Some(by));
        assert!(h.query_by_label_contains("How do you want").is_none());
        press(&mut h, Key::P);
        assert!(decisions(&h).contains('P'));
    }
}

/// `cargo test --test groups -- --ignored --nocapture`: a frame of the window in both ways.
#[test]
#[ignore = "a measurement, not a check"]
fn a_big_folder_stays_smooth() {
    let tmp = tempfile::tempdir().unwrap();
    let mut small = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(96, 64, |x, y| {
        image::Rgb([u8::try_from((x * 37 + y * 91) % 256).unwrap(); 3])
    })
    .write_to(&mut small, image::ImageFormat::Jpeg)
    .unwrap();
    for i in 0..4000u32 {
        // Bursts of eight, two seconds apart; a minute holds thirty.
        let jpeg = taken_at(small.get_ref(), i / 8 % 30 * 2000 + i % 8 * 50);
        std::fs::write(tmp.path().join(format!("DSC_{i:04}.JPG")), jpeg).unwrap();
    }
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(tmp.path()),
        None,
        from(&std::sync::Arc::new(Fake {
            head: true,
            ..Fake::default()
        })),
    );
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state().viewer.as_ref().unwrap().star(3999).is_some()
    });
    for by in [CullBy::All, CullBy::Groups, CullBy::All, CullBy::Groups] {
        h.state_mut().set_cull_by(by);
        let mut took: Vec<_> = (0..100)
            .map(|_| {
                let t = std::time::Instant::now();
                h.step();
                t.elapsed()
            })
            .collect();
        took.sort();
        let v = h.state_mut().viewer.as_mut().unwrap();
        let t = std::time::Instant::now();
        let cells = v.headings().len();
        println!(
            "{by:?}: {:?}, strip {:?}, {cells} cells",
            took[50],
            t.elapsed()
        );
    }
}

#[test]
fn suggested_rejects_stay_in_their_group_and_hidden_frames_are_not_rejected() {
    let (_tmp, mut h) = open(CullBy::Groups);
    // Soft frames go to the end of the strip when all photos are shown, not out of a group.
    h.state_mut().settings.first_pass_rejects = true;
    let v = h.state_mut().viewer.as_mut().unwrap();
    let id = v.lib.photos[1].id;
    let mut m = v.analysis.measured(id).flatten().unwrap();
    m.focus = m.focus.map(|f| f * 0.05);
    m.frame *= 0.05;
    v.analysis.set_measured(id, Some(m));
    h.step();
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert!(v.analysis.place(1).unwrap().marks.soft);
    assert_eq!(v.groups(), [0..4, 4..5, 5..8]);

    // Only the first two frames of the group pass the filter: K leaves the others alone.
    let second = |v: &imai_app::viewer::Viewer, i: usize| {
        imai_app::analysis::captured_seconds(&v.lib.photos[i]).unwrap()
    };
    let time = Some((second(v, 0), second(v, 1)));
    v.set_facets(imai_app::viewer::passes::Facets {
        time,
        ..Default::default()
    });
    v.go(0);
    h.step();
    press(&mut h, Key::K);
    assert_eq!(decisions(&h), "PX------");
}

#[test]
fn the_culling_log_says_how_each_photo_was_decided() {
    let (_tmp, mut h) = open(CullBy::Groups);
    press(&mut h, Key::J);
    press(&mut h, Key::P);
    press(&mut h, Key::X);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.step();
    press(&mut h, Key::PageDown);
    press(&mut h, Key::PageDown);
    press(&mut h, Key::J);
    press(&mut h, Key::K);
    let log = h.state().viewer.as_ref().unwrap().cull_log();
    let session = &log[0];
    assert_eq!(session["by_group"], true);
    assert_eq!(
        (&session["undone"], &session["bursts"]),
        (&1.into(), &2.into())
    );
    assert!(session["window"]["frames"].as_u64().unwrap() > 0);
    let of = |n: usize| {
        let l = &log[n];
        format!(
            "{} {} {} {}",
            l["file"],
            l["by"],
            l["star"],
            l["looked_ms"].is_u64()
        )
    };
    assert_eq!(of(1), "\"DSC_0003.JPG\" \"key\" true true");
    assert_eq!(of(2), "\"DSC_0006.JPG\" \"group\" false false");
    assert_eq!(of(3), "\"DSC_0007.JPG\" \"group\" true true");
}
