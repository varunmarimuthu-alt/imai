// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent audit of Part 5 (app side): tests that show bugs.

#![allow(clippy::unwrap_used, clippy::missing_panics_doc)]

mod common;

use std::sync::Arc;

use common::{harness, make_folder, pump, wait_ready};
use imai_app::session::{Decision, Filter};
use imai_app::viewer::Viewer;

fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sets photo `i`'s capture minute (same hour and day), then makes the analysis work out
/// bursts and moments again.
fn set_minute(v: &mut Viewer, i: usize, minute: u8) {
    let meta = v.lib.photos[i].meta.as_mut().unwrap();
    let mut ins = (**meta.inspection.as_ref().unwrap()).clone();
    let t = ins.metadata.captured.as_mut().unwrap();
    t.minute = minute;
    t.second = 0;
    t.nanos = 0;
    meta.inspection = Some(Arc::new(ins));
}

fn rework(v: &mut Viewer) {
    // Forces the analysis to work things out again on the next tick.
    let id = v.lib.photos[0].id;
    let m = v.analysis.measured(id).flatten();
    v.analysis.set_measured(id, m);
}

/// Photos 0–2 one moment, 3–5 another, two minutes later.
fn two_moments(h: &mut egui_kittest::Harness<'_, imai_app::ImaiApp>) {
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        (0..v.lib.photos.len()).all(|i| v.analysis.place(i).is_some_and(|p| p.rank.is_some()))
    });
    let v = h.state_mut().viewer.as_mut().unwrap();
    for i in 0..6 {
        set_minute(v, i, if i < 3 { 10 } else { 12 });
    }
    rework(v);
    h.step();
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.analysis.moment_frames(0), vec![0, 1, 2]);
    assert_eq!(v.analysis.moment_frames(3), vec![3, 4, 5]);
}

/// K under the Unmarked filter: the moment's frames are decided, so they leave the filmstrip;
/// K should move on to the next moment (as P does), not stay on a photo the filter hides.
#[test]
fn k_under_the_unmarked_filter_moves_on_to_the_next_moment() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    two_moments(&mut h);
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.set_filter(Filter::Unmarked);
    v.go(0);
    v.keep_current();
    let order = v.order().to_vec();
    assert_eq!(order, vec![3, 4, 5]);
    assert!(
        order.contains(&v.cur),
        "K left the viewer on photo {} which the filter hides (shown: {order:?})",
        v.cur
    );
}

/// The Filters window's "Captured … to …" end creeps one minute per frame: the stored end
/// (start of its minute + 59.999 s) is read back with `ceil`, giving the next minute.
#[test]
fn the_capture_time_filter_end_stays_where_it_was_set() {
    use imai_app::viewer::passes::Facets;
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    two_moments(&mut h);
    // Spread the shoot over 10 minutes: 10:00 … 10:20 (minutes 10, 12, … 20).
    let v = h.state_mut().viewer.as_mut().unwrap();
    for i in 0..6 {
        #[allow(clippy::cast_possible_truncation)]
        set_minute(v, i, 10 + 2 * i as u8);
    }
    let (_, time) = v.ranges();
    let (t0, _t1) = time.unwrap();
    // What the window itself stores for "from the first minute to the first minute".
    let set = (t0, t0 + 59.999);
    v.set_facets(Facets {
        time: Some(set),
        ..Facets::default()
    });
    assert_eq!(v.order(), [0usize]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    for _ in 0..8 {
        h.step();
    }
    let v = h.state_mut().viewer.as_mut().unwrap();
    assert_eq!(
        v.facets.time,
        Some(set),
        "the time filter changed by itself while the Filters window was open"
    );
    assert_eq!(
        v.order(),
        [0usize],
        "photos outside the set time are now shown"
    );
}

/// Compare's frames are "only frames the filter shows", but the pinned frame is added even
/// when the filter hides it.
#[test]
fn compare_does_not_show_a_pinned_frame_the_filter_hides() {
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
    let v = h.state_mut().viewer.as_mut().unwrap();
    let best = v.analysis.suggested_in(0).unwrap();
    v.go(best);
    v.decide(Some(Decision::Reject), false);
    v.set_filter(Filter::Unmarked);
    assert!(!v.order().contains(&best));
    v.toggle_compare(false);
    let set = v.view_set();
    assert!(
        !set.contains(&best),
        "Compare shows rejected frame {best} under the Unmarked filter: {set:?}"
    );
}

/// N from a photo the filter hides (here: just decided under Unmarked, without auto-advance)
/// skips the first shown photo: `position(..).unwrap_or(0)` then `skip(at + 1)`.
#[test]
fn n_from_a_hidden_photo_goes_to_the_first_undecided_shown_photo() {
    let _serial = serial();
    let f = make_folder(6);
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    h.key_press(egui::Key::Escape);
    let v = h.state_mut().viewer.as_mut().unwrap();
    v.set_filter(Filter::Unmarked);
    v.go(0);
    v.decide(Some(Decision::Pick), false);
    assert_eq!(v.order(), [1usize, 2, 3, 4, 5]);
    v.next_undecided();
    assert_eq!(
        v.cur, 1,
        "N skipped photo 1, the first undecided photo shown"
    );
}
