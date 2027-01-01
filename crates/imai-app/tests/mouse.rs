// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling with the mouse: on the photo only, only when turned on, and never a photo the user
//! did not see.

#![allow(clippy::unwrap_used)]

mod common;

use common::{harness, pump, wait_ready};
use egui::{Key, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use imai_app::ImaiApp;
use imai_app::session::Decision;

fn open(n: usize) -> (tempfile::TempDir, Harness<'static, ImaiApp>) {
    let tmp = tempfile::tempdir().unwrap();
    for i in 1..=n {
        let shade = u8::try_from(40 + i * 20).unwrap();
        let jpeg = imai_raw::fixtures::plain_jpeg(300, 200, [shade; 3]);
        std::fs::write(tmp.path().join(format!("DSC_{i:04}.JPG")), jpeg).unwrap();
    }
    let mut h = harness(egui::Theme::Dark, Some(tmp.path()), None);
    // No question about where to save in the middle.
    h.state_mut().settings.keepers_home = Some(tmp.path().join("away").to_string_lossy().into());
    wait_ready(&mut h);
    shown(&mut h);
    (tmp, h)
}

/// Until the photo itself is on screen.
fn shown(h: &mut Harness<'_, ImaiApp>) {
    pump(h, |h| {
        let v = h.state().viewer.as_ref().unwrap();
        v.shows_the_photo()
    });
    // As long as anyone needs to see it.
    std::thread::sleep(std::time::Duration::from_millis(170));
    h.step();
}

fn click(h: &mut Harness<'_, ImaiApp>, at: Pos2, button: PointerButton) {
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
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

fn cur(h: &Harness<'_, ImaiApp>) -> usize {
    h.state().viewer.as_ref().unwrap().cur
}

fn middle(h: &Harness<'_, ImaiApp>) -> Pos2 {
    let v = h.state().viewer.as_ref().unwrap();
    v.loupe_rect().unwrap().center()
}

#[test]
fn left_picks_right_rejects_and_the_next_photo_comes() {
    let (_tmp, mut h) = open(5);
    let at = middle(&h);
    // Off: the mouse decides nothing.
    click(&mut h, at, PointerButton::Primary);
    click(&mut h, at, PointerButton::Secondary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("-----", 0));

    h.key_press(Key::M);
    h.step();
    assert!(h.state().settings.mouse_cull);
    click(&mut h, at, PointerButton::Primary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("P----", 1));
    shown(&mut h);
    click(&mut h, at, PointerButton::Secondary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("PX---", 2));
    shown(&mut h);
    // Two quick clicks are two photos, not a zoom.
    click(&mut h, at, PointerButton::Primary);
    shown(&mut h);
    click(&mut h, at, PointerButton::Primary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("PXPP-", 4));
    assert_eq!(h.state().viewer.as_ref().unwrap().zoom.scale, None);
    // The wheel button zooms.
    shown(&mut h);
    click(&mut h, at, PointerButton::Middle);
    assert!(h.state().viewer.as_ref().unwrap().zoom.scale.is_some());
    assert_eq!(decisions(&h), "PXPP-");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.step();
    assert_eq!(decisions(&h), "PXP--", "taken back like any other");

    // Without moving on by itself, when that is how it is set.
    h.state_mut().settings.auto_advance = false;
    shown(&mut h);
    let here = cur(&h);
    click(&mut h, at, PointerButton::Secondary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("PXPX-", here));
}

#[test]
fn outside_the_photo_the_mouse_works_as_always() {
    let (_tmp, mut h) = open(4);
    h.state_mut().set_mouse_cull(true);
    h.step();
    let v = h.state().viewer.as_ref().unwrap();
    let (strip, cell) = v.strip_rects().unwrap();
    let next = cell.unwrap().center() + egui::vec2(cell.unwrap().width() + 8.0, 0.0);
    assert!(strip.contains(next));
    let side = h.state().side_panel_rect().unwrap();
    // The panel: nothing.
    for b in [PointerButton::Primary, PointerButton::Secondary] {
        click(&mut h, side.center_bottom() - egui::vec2(0.0, 3.0), b);
    }
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("----", 0));
    // The filmstrip: to that photo.
    click(&mut h, next, PointerButton::Primary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("----", 1));
    click(&mut h, next, PointerButton::Secondary);
    assert_eq!(decisions(&h), "----");
}

#[test]
fn a_click_meant_for_something_else_decides_nothing() {
    let (_tmp, mut h) = open(4);
    h.state_mut().set_mouse_cull(true);
    h.step();
    let at = middle(&h);

    // It closes a menu.
    h.get_by_label("Options").click();
    h.step();
    h.step();
    assert!(egui::Popup::is_any_open(&h.ctx));
    click(&mut h, at, PointerButton::Primary);
    assert_eq!(decisions(&h), "----");

    // A window is open.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    h.step();
    h.step();
    let corner = h.state().viewer.as_ref().unwrap().loupe_rect().unwrap();
    click(
        &mut h,
        corner.left_bottom() + egui::vec2(20.0, -20.0),
        PointerButton::Primary,
    );
    assert_eq!(decisions(&h), "----");
    h.key_press(Key::Escape);
    h.step();
    h.step();

    // It brings Imai to the front.
    h.input_mut().focused = false;
    h.step();
    h.input_mut().focused = true;
    click(&mut h, at, PointerButton::Primary);
    assert_eq!(decisions(&h), "----");

    // The photo changes while the button is held.
    std::thread::sleep(std::time::Duration::from_millis(450));
    h.step();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.input_mut().events.push(button(true));
    h.step();
    h.key_press(Key::ArrowRight);
    h.step();
    shown(&mut h);
    h.input_mut().events.push(button(false));
    h.step();
    h.step();
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("----", 1));

    // And now it counts.
    click(&mut h, at, PointerButton::Primary);
    assert_eq!(decisions(&h), "-P--");
}

#[test]
fn a_double_click_decides_one_photo() {
    let (_tmp, mut h) = open(4);
    h.state_mut().set_mouse_cull(true);
    h.step();
    let at = middle(&h);
    click(&mut h, at, PointerButton::Primary);
    // The next one is on screen already, but nobody can have looked at it.
    let until = std::time::Instant::now() + std::time::Duration::from_millis(100);
    while !h.state().viewer.as_ref().unwrap().shows_the_photo() && std::time::Instant::now() < until
    {
        h.step();
    }
    click(&mut h, at, PointerButton::Primary);
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("P---", 1));
}

#[test]
fn a_key_held_down_decides_one_photo() {
    let (_tmp, mut h) = open(5);
    let press = |h: &mut Harness<'_, ImaiApp>, key, pressed| {
        h.input_mut().events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false, // egui works it out
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    };
    for _ in 0..30 {
        press(&mut h, Key::X, true);
    }
    assert_eq!((decisions(&h).as_str(), cur(&h)), ("X----", 1));
    press(&mut h, Key::X, false);
    press(&mut h, Key::P, true);
    press(&mut h, Key::P, false);
    assert_eq!(decisions(&h), "XP---");
    // Stepping through photos still repeats.
    press(&mut h, Key::ArrowRight, true);
    press(&mut h, Key::ArrowRight, true);
    assert_eq!(cur(&h), 4);
}

/// A box lies over the middle of the photo; what is left of it beside the box decides nothing.
#[test]
fn nothing_is_decided_beside_an_open_box() {
    let (tmp, mut h) = open(4);
    h.key_press(Key::M);
    h.step();
    h.state_mut().card_found(Some(tmp.path().to_path_buf()));
    h.state_mut().cull_from_card();
    h.step();
    h.step();
    let area = h.state().viewer.as_ref().unwrap().loupe_rect().unwrap();
    let beside = Pos2::new(area.center().x, area.min.y + 4.0);
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        click(&mut h, beside, button);
        assert_eq!(decisions(&h), "----");
    }
    h.key_press(Key::Escape);
    h.step();
    shown(&mut h);
    click(&mut h, beside, PointerButton::Primary);
    assert_eq!(decisions(&h), "P---");
}
