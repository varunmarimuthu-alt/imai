// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Field Notes and the scores while the user culls: they never get in the way, they say so
//! quietly when there is something to read, and they open once, at the end.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::models::{Fake, from};
use common::scene::{photo, taken_at};
use common::{harness_with, pump, wait_ready};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use imai_app::ImaiApp;
use imai_app::session::Decision;
use imai_app::viewer::passes::Facets;

const PHOTOS: usize = 36;

fn folder() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..u32::try_from(PHOTOS).unwrap() {
        let spoil = if i % 3 == 2 { "soft" } else { "sharp" };
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), photo(spoil, i + 1)).unwrap();
    }
    (tmp, root)
}

fn open(root: &Path, settings: &Path) -> Harness<'static, ImaiApp> {
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(root),
        Some(settings),
        from(&Arc::new(Fake {
            head: true,
            ..Fake::default()
        })),
    );
    wait_ready(&mut h);
    h
}

fn all_scored(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.scores_complete() && !v.notes.is_running()
    });
}

fn decide(h: &mut Harness<'_, ImaiApp>, photos: std::ops::Range<usize>) {
    for i in photos {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        let d = if i % 3 == 2 {
            Decision::Reject
        } else {
            Decision::Pick
        };
        v.decide(Some(d), false);
    }
    h.step();
}

/// Lets `long` pass, with frames.
fn wait(h: &mut Harness<'_, ImaiApp>, long: Duration) {
    let t = Instant::now();
    while t.elapsed() < long {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn field_notes_open_once_when_every_photo_is_decided() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    assert!(h.query_by_label_contains("Field Notes").is_none());
    decide(&mut h, 0..PHOTOS - 1);
    // The question where to save, on the first pick.
    h.key_press(Key::Escape);
    h.step();
    wait(&mut h, Duration::from_secs(3));
    assert!(!h.state().is_notes_open(), "one photo is still open");
    h.get_by_label_contains("Field Notes");
    decide(&mut h, PHOTOS - 1..PHOTOS);
    assert!(!h.state().is_notes_open(), "not in the middle of a key");
    // Asked once more where to save; Field Notes come without it too.
    pump(&mut h, |h| h.state().picker_purpose().is_some());
    h.key_press(Key::Escape);
    pump(&mut h, |h| h.state().is_notes_open());
    h.step();
    h.step();
    h.get_by_label_contains("All 36 decided photos");
    h.key_press(Key::Escape);
    h.step();
    // Not again, whatever is decided from now on.
    decide(&mut h, 3..4);
    wait(&mut h, Duration::from_secs(3));
    // Only said, once they are worked out again; on a slow machine that takes a while.
    pump(&mut h, |h| {
        h.query_by_label_contains("Field Notes are ready").is_some()
    });
    assert!(!h.state().is_notes_open());
    h.state_mut().finish();
}

#[test]
fn field_notes_stay_closed_after_autopick_or_when_turned_off() {
    for autopick in [true, false] {
        let (_tmp, root) = folder();
        let settings = tempfile::tempdir().unwrap();
        let mut h = open(&root, settings.path());
        h.state_mut().settings.autopick = autopick;
        h.state_mut().settings.notes_when_done = autopick;
        all_scored(&mut h);
        if autopick {
            h.state_mut().autopick();
            let v = h.state().viewer.as_ref().unwrap();
            assert!(v.autopicked() > 0);
        }
        let left: Vec<usize> = {
            let v = h.state().viewer.as_ref().unwrap();
            let open = |i: &usize| v.cull.decision(&v.lib.photos[*i]).is_none();
            (0..PHOTOS).filter(open).collect()
        };
        for i in left {
            decide(&mut h, i..i + 1);
        }
        wait(&mut h, Duration::from_secs(4));
        assert_eq!(
            h.state().viewer.as_ref().unwrap().decided().1,
            PHOTOS,
            "{autopick}"
        );
        assert!(!h.state().is_notes_open(), "{autopick}");
        h.state_mut().finish();
    }
}

#[test]
fn only_the_next_faces_are_looked_for_while_the_user_moves_on() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    let far = |h: &Harness<'_, ImaiApp>| {
        let v = h.state().viewer.as_ref().unwrap();
        (30..PHOTOS)
            .filter(|&i| v.face_in_words(i) != "measuring…")
            .count()
    };
    let t = Instant::now();
    let mut i = 0;
    while t.elapsed() < Duration::from_secs(4) {
        i += 1;
        // Never past the fifth photo, so the last ones are not coming up.
        h.state_mut().viewer.as_mut().unwrap().go(i % 5);
        h.step();
        std::thread::sleep(Duration::from_millis(60));
    }
    // What had been begun may be finished; the slower looks and the photos far off wait.
    let slower = h.state().viewer.as_ref().unwrap().looked_closer_at();
    assert!(slower <= 2, "{slower} looked at closer while moving");
    assert!(far(&h) <= 2, "{} far off while moving", far(&h));
    // Then it goes on by itself.
    all_scored(&mut h);
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!((v.scored().0, v.looked_closer_at()), (PHOTOS, PHOTOS));
    h.state_mut().finish();
}

#[test]
fn the_close_up_shows_the_whole_face() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.go(0);
    let [x, y, half] = v.head(0).expect("the head was found");
    assert!(x < 0.5 && y < 0.5 && half > 0.0, "{x} {y} {half}");
    assert!(v.is_on_head(0));
    let full = egui::Vec2::new(640.0, 480.0);
    let look = v.closeup_at(full, egui::Vec2::new(130.0, 100.0));
    let (at, wide) = (look.at, look.high);
    assert_eq!((look.what, look.wide), ("The face", false));
    assert!((at.x / 640.0 - x).abs() < 0.01 && (at.y / 480.0 - y).abs() < 0.01);
    // The whole of it is seen.
    assert!(
        wide >= 2.0 * half * 640.0 || wide >= 480.0,
        "{wide} for {half}"
    );
    // The part in full detail arrives.
    pump(&mut h, |h| {
        h.query_by_label_contains("The face at").is_some()
    });
    h.state_mut().finish();
}

#[test]
fn zooming_a_photo_the_close_up_holds_fits_the_graphics_card() {
    // Regression: 8256 pixels (Nikon Z 8) went to a graphics card that takes 8192, which ends
    // Imai, once the full preview came from the Close-up. egui checks the same limit here.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("DSC_0001.JPG"),
        imai_raw::fixtures::jpeg(8256, 600),
    )
    .unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        Some(settings.path()),
        imai_app::naming::ModelsFrom::default(),
    );
    h.input_mut().max_texture_side = Some(8192);
    wait_ready(&mut h);
    // Its part is there: the full preview is kept.
    pump(&mut h, |h| {
        h.query_by_label_contains("loading…").is_none()
            && h.query_by_label_contains("The centre").is_some()
    });
    h.key_press(Key::Z);
    pump(&mut h, |h| h.state().viewer.as_ref().unwrap().shows_full());
    h.state_mut().finish();
}

#[test]
fn hurrying_through_photos_always_ends_with_the_close_up_of_the_one_on_screen() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    let mut seed = 7_u32;
    for _ in 0..12 {
        for _ in 0..25 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let r = (seed >> 16) as usize;
            match r % 9 {
                0..=4 => {
                    let v = h.state_mut().viewer.as_mut().unwrap();
                    v.go(r / 9 % PHOTOS);
                }
                5 => h.key_press(Key::Slash),
                6 => h.key_press(Key::Z),
                _ => std::thread::sleep(Duration::from_millis((r % 130) as u64)),
            }
            h.step();
        }
        // The panel open, the photo not zoomed, and a moment to look.
        // "The face at 100 %", but not "not sure, look at the Close-up".
        let shown = h.query_all_by_label_contains(" at ").any(|n| {
            let n = n.accesskit_node();
            let words = n.label().or_else(|| n.value());
            words.is_some_and(|w| w.contains('%'))
        });
        if !shown && h.query_by_label_contains("loading…").is_none() {
            h.key_press(Key::Slash);
        }
        pump(&mut h, |h| {
            h.query_by_label_contains("loading…").is_none()
                && h.state().viewer.as_ref().unwrap().closeup_shows_current()
        });
    }
    h.state_mut().finish();
}

/// With the camera's focus up and to the right, away from the pretend head.
fn raw(spoil: &str, seed: u32) -> Vec<u8> {
    let small = imai_raw::fixtures::jpeg(160, 120);
    imai_raw::fixtures::nef_with(1, 13, photo(spoil, seed), small.clone(), small)
}

#[test]
fn the_close_up_shows_the_face_wherever_the_camera_focused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("DSC_0001.NEF"), raw("sharp", 1)).unwrap();
    std::fs::write(root.join("DSC_0002.NEF"), raw("soft", 2)).unwrap();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    let look = |h: &mut Harness<'_, ImaiApp>, name: &str| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        let i = v.lib.photos.iter().position(|p| p.name == name).unwrap();
        v.go(i);
        v.closeup_at(egui::Vec2::new(640.0, 480.0), egui::Vec2::new(130.0, 100.0))
    };
    for (name, words) in [
        ("DSC_0001.NEF", "The face at"),
        ("DSC_0002.NEF", "face soft"),
    ] {
        let l = look(&mut h, name);
        assert_eq!((l.what, l.wide), ("The face", false));
        pump(&mut h, |h| h.query_by_label_contains(words).is_some());
    }
    h.state_mut().finish();
}

#[test]
fn photos_are_shown_by_their_score() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    h.step();
    let v = h.state_mut().viewer.as_mut().unwrap();
    let scores = |v: &mut imai_app::viewer::Viewer| -> Vec<u8> {
        let order = v.order().to_vec();
        order.iter().map(|i| v.quality(*i).unwrap().0).collect()
    };
    v.set_facets(Facets {
        score: Some((0, 60)),
        ..Facets::default()
    });
    let low = scores(v);
    assert_eq!(low.len(), PHOTOS / 3, "{low:?}");
    assert!(low.iter().all(|s| *s <= 60));
    v.set_facets(Facets {
        weakest_first: true,
        ..Facets::default()
    });
    let all = scores(v);
    assert_eq!(all.len(), PHOTOS);
    assert!(all.is_sorted(), "{all:?}");
    h.state_mut().finish();
}

#[test]
fn a_folder_open_in_one_window_is_not_opened_in_another() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut first = open(&root, settings.path());
    let mut second = harness_with(
        egui::Theme::Dark,
        Some(&root),
        Some(settings.path()),
        from(&Arc::new(Fake::default())),
    );
    pump(&mut second, |h| !h.state().is_opening());
    assert!(second.state().viewer.is_none());
    second.get_by_label_contains("another Imai window");
    // Once the first is closed, it opens.
    first.state_mut().finish();
    drop(first);
    second.state_mut().open_path(root);
    wait_ready(&mut second);
    assert_eq!(second.state().viewer.as_ref().unwrap().len(), PHOTOS);
    second.state_mut().finish();
}

#[test]
fn the_culling_log_says_what_imai_thought_and_what_the_user_did_and_nothing_private() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    assert_eq!(h.state().viewer.as_ref().unwrap().cull_log().len(), 0);
    all_scored(&mut h);
    decide(&mut h, 0..4);
    let v = h.state().viewer.as_ref().unwrap();
    let lines = v.cull_log();
    assert_eq!(lines.len(), 5, "the session and the four decided");
    assert_eq!(lines[0]["op"], "session");
    assert_eq!(lines[0]["decided"], 4);
    assert_eq!(lines[0]["kept"], 3);
    assert!(lines[0]["ms_until_shown"]["photos"].as_u64().unwrap() > 0);
    let soft = &lines[3];
    assert_eq!(soft["file"], "DSC_0002.JPG");
    assert_eq!(soft["you"], "reject");
    assert_eq!(soft["on_face"], true);
    assert!(soft["score"].as_u64().unwrap() < lines[1]["score"].as_u64().unwrap());
    let text = lines.iter().map(ToString::to_string).collect::<String>();
    let folder = root.parent().unwrap().to_string_lossy().into_owned();
    assert!(!text.contains(&folder) && !text.contains("Card"), "{text}");
    h.state_mut().finish();
}

#[test]
fn progress_is_kept_without_opening_field_notes_and_needs_no_folder() {
    let (_tmp, root) = folder();
    for i in 0..u32::try_from(PHOTOS).unwrap() {
        let p = root.join(format!("DSC_{i:04}.JPG"));
        let dated = taken_at(&std::fs::read(&p).unwrap(), i * 1000);
        std::fs::write(p, dated).unwrap();
    }
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    h.state_mut().settings.notes_when_done = false;
    h.state_mut().open_progress();
    h.step();
    h.step();
    h.get_by_label_contains("Nothing here yet");
    h.key_press(Key::Escape);
    h.step();
    assert!(!h.state().is_progress_open());
    all_scored(&mut h);
    decide(&mut h, 0..PHOTOS);
    pump(&mut h, |h| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        !v.notes.is_running() && v.notes_jobs().0.is_empty()
    });
    h.state_mut().finish();
    drop(h);
    let mut h = harness_with(
        egui::Theme::Dark,
        None,
        Some(settings.path()),
        from(&Arc::new(Fake::default())),
    );
    h.state_mut().open_progress();
    pump(&mut h, |h| h.query_by_label("Dec 2026").is_some());
    h.get_by_label_contains("33 % out of focus");
    h.get_by_label("Size of the animal in the frame");
    h.state_mut().finish();
}

/// The Close-up panel is over its line of words.
fn closeup_middle(h: &Harness<'_, ImaiApp>) -> egui::Pos2 {
    let words = h.get_by_label_contains("The face at").rect();
    words.center_top() - egui::Vec2::new(0.0, 40.0)
}

#[test]
fn the_close_up_is_moved_by_hand_for_the_whole_burst() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    // A burst of three, and a single photo ten seconds later.
    for (i, ms) in [0, 100, 200, 10_000].into_iter().enumerate() {
        let bytes = common::scene::taken_at(&photo("sharp", 3), ms);
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), bytes).unwrap();
    }
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    h.state_mut().viewer.as_mut().unwrap().go(0);
    pump(&mut h, |h| {
        h.query_by_label_contains("The face at").is_some()
    });
    let frames = |h: &Harness<'_, ImaiApp>| {
        let v = h.state().viewer.as_ref().unwrap();
        (v.analysis.burst_frames(0), v.hands.len())
    };
    let (burst, none) = frames(&h);
    assert!(burst.len() > 1 && none == 0);
    // Dragged: it follows, and stays there in every frame of the burst.
    let at = closeup_middle(&h);
    h.drag_at(at);
    h.step();
    h.hover_at(at + egui::Vec2::new(30.0, 20.0));
    h.step();
    h.drop_at(at + egui::Vec2::new(30.0, 20.0));
    h.step();
    h.step();
    assert_eq!(frames(&h).1, burst.len());
    h.get_by_label_contains("Where you put it");
    h.state_mut().viewer.as_mut().unwrap().go(burst[1]);
    h.step();
    h.get_by_label_contains("Where you put it");
    // The next burst finds its faces by itself.
    let other = 3;
    h.state_mut().viewer.as_mut().unwrap().go(other);
    pump(&mut h, |h| {
        h.query_by_label_contains("The face at").is_some()
    });
    h.state_mut().finish();
}

#[test]
fn the_wheel_zooms_where_the_pointer_is() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    let area = h.state().viewer.as_ref().unwrap().loupe_area.unwrap();
    let at = area.center() + egui::Vec2::new(60.0, 30.0);
    h.hover_at(at);
    h.step();
    let under = |h: &Harness<'_, ImaiApp>| {
        let v = h.state().viewer.as_ref().unwrap();
        let r = v.image_rect.unwrap();
        let on = at - r.min;
        ((on / r.size()).to_pos2(), v.zoom.scale)
    };
    let wheel = |h: &mut Harness<'_, ImaiApp>, y: f32| {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::Vec2::new(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        h.step();
    };
    let (before, fit) = under(&h);
    assert_eq!(fit, None);
    for _ in 0..3 {
        wheel(&mut h, 1.0);
    }
    let (after, scale) = under(&h);
    assert!(scale.is_some());
    assert!(after.distance(before) < 0.05, "{before:?} {after:?}");
    for _ in 0..4 {
        wheel(&mut h, -1.0);
    }
    assert_eq!(under(&h).1, None, "the whole photo again");
    h.state_mut().finish();
}

#[test]
fn the_close_ups_of_the_next_photos_are_ready_before_they_are_shown() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    // The faces of the photos that come next, without waiting for the whole folder.
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        (0..3).all(|i| v.assessed(i).is_some() && v.closeup_is_ready(i))
    });
    for i in 1..4 {
        h.state_mut().viewer.as_mut().unwrap().go(i);
        h.step();
        // In the first frame, not a quarter of a second later.
        let v = h.state().viewer.as_ref().unwrap();
        assert!(v.closeup_shows_current(), "photo {i}");
        pump(&mut h, |h| {
            h.state().viewer.as_ref().unwrap().closeup_is_ready(i + 1)
        });
    }
    h.state_mut().finish();
}

#[test]
fn the_wheel_zooms_the_close_up_and_it_stays_for_the_next_photos() {
    let (_tmp, root) = folder();
    let settings = tempfile::tempdir().unwrap();
    let mut h = open(&root, settings.path());
    all_scored(&mut h);
    h.state_mut().viewer.as_mut().unwrap().go(0);
    pump(&mut h, |h| {
        h.query_by_label_contains("The face at").is_some()
    });
    let (full, shape) = (egui::Vec2::new(640.0, 480.0), egui::Vec2::new(40.0, 30.0));
    let high = |h: &Harness<'_, ImaiApp>| {
        let v = h.state().viewer.as_ref().unwrap();
        v.closeup_at(full, shape).high
    };
    let usual = high(&h);
    let at = closeup_middle(&h);
    h.hover_at(at);
    h.step();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::Vec2::new(0.0, 100.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    for _ in 0..30 {
        h.step();
    }
    let closer = high(&h);
    assert!(closer < usual * 0.9, "{usual} {closer}");
    // On the next photo too, and still on its face.
    h.state_mut().viewer.as_mut().unwrap().go(3);
    h.step();
    assert!(high(&h) < usual * 0.9);
    h.get_by_label_contains("The face at");
    h.state_mut().viewer.as_mut().unwrap().free_closeup();
    assert!((high(&h) - usual).abs() < 1.0);
    h.state_mut().finish();
}

#[test]
fn where_the_user_puts_the_close_up_goes_on_to_the_next_bursts_without_a_face() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Card");
    std::fs::create_dir_all(&root).unwrap();
    // A burst, a photo ten seconds later, and one after a long time.
    for (i, ms) in [0, 100, 200, 10_000, 3_600_000].into_iter().enumerate() {
        let bytes = common::scene::taken_at(&photo("sharp", 3), ms);
        std::fs::write(root.join(format!("DSC_{i:04}.JPG")), bytes).unwrap();
    }
    let settings = tempfile::tempdir().unwrap();
    // Animals are found, and no head.
    let mut h = harness_with(
        egui::Theme::Dark,
        Some(&root),
        Some(settings.path()),
        from(&Arc::new(Fake::default())),
    );
    wait_ready(&mut h);
    pump(&mut h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        (0..5).all(|i| v.assessed(i).is_some_and(|a| a.animal.is_some()))
    });
    let what = |h: &mut Harness<'_, ImaiApp>, i: usize| {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        let full = egui::Vec2::new(640.0, 480.0);
        v.closeup_at(full, egui::Vec2::new(130.0, 100.0))
    };
    assert_eq!(what(&mut h, 3).what, "The animal, no face found");
    what(&mut h, 0);
    let place = egui::Vec2::new(0.45, 0.4);
    h.state_mut().viewer.as_mut().unwrap().put_closeup(place);
    for i in [0, 2, 3] {
        let l = what(&mut h, i);
        assert_eq!(l.what, "Where you put it", "photo {i}");
        // The same spot of the animal, which has not moved here.
        assert!((l.at - place * egui::Vec2::new(640.0, 480.0)).length() < 2.0);
    }
    assert_ne!(what(&mut h, 4).what, "Where you put it", "another scene");
    // Taken back in one, it is over.
    what(&mut h, 3);
    h.state_mut().viewer.as_mut().unwrap().free_closeup();
    assert_ne!(what(&mut h, 3).what, "Where you put it");
    h.state_mut().finish();
}
