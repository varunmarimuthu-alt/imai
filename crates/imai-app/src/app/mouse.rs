// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling with the mouse, when it is turned on: on the photo, a left click picks and a right
//! click rejects, and the next photo comes as it does with the keys. Everywhere else the mouse
//! works as always.
//!
//! A click decides only the photo the user saw when they pressed the button: not one that came
//! up in between, and not when the click only closed a menu or brought Imai to the front.

use std::time::{Duration, Instant};

use egui::CursorIcon;

use super::ImaiApp;
use crate::session::Decision;

/// Its switch, in words.
pub(super) const WORDS: &str = "Cull with the mouse: left click picks, right click rejects";
/// What it changes.
pub(super) const ABOUT: &str = "Only on the photo. Everywhere else the mouse works as always. \
                                The wheel button zooms in and out, Ctrl+Z takes a click back.";
/// A click this soon after Imai came to the front was meant for that.
const TO_FRONT: Duration = Duration::from_millis(400);

/// A click this soon after a photo came up was the second half of a double click.
const SEEN: Duration = Duration::from_millis(150);

/// What a click may decide.
#[derive(Default)]
pub(super) struct Mouse {
    /// The photos on screen when the button went down.
    pressed_on: Vec<usize>,
    /// The photos on screen in the last frame.
    seen: Vec<usize>,
    /// A menu was open in the last frame.
    menu: bool,
    away: bool,
    back_since: Option<Instant>,
}

impl ImaiApp {
    /// Turns culling with the mouse on or off (M).
    pub fn set_mouse_cull(&mut self, on: bool) {
        self.settings.mouse_cull = on;
        if let Some(v) = &mut self.viewer {
            v.note = Some(
                if on {
                    "Mouse culling is on: left click picks, right click rejects"
                } else {
                    "Mouse culling is off"
                }
                .to_owned(),
            );
        }
    }

    /// Whether a click on the photo decides it now: not while something else asks for the
    /// user's attention.
    pub(super) fn mouse_culls(&self) -> bool {
        self.settings.mouse_cull
            && !self.is_page_open()
            && !self.search.open
            && !self.is_asking_to_sort()
            && !self.asks_how_to_cull()
            && !self.show_settings
            && !self.show_about
            && !self.show_licences
            && !self.show_skipped
            && !self.at_start_window()
            && self.last_pass.is_none()
    }

    /// Decides the photo clicked on, once the photo area is drawn.
    pub(super) fn mouse_cull(&mut self, ctx: &egui::Context) {
        let on = self.mouse_culls();
        let advance = self.settings.auto_advance;
        let Some(v) = &mut self.viewer else { return };
        let clicked = v.clicked.take();
        let m = &mut self.mouse;
        let (pressed, focused) = ctx.input(|i| (i.pointer.any_pressed(), i.focused));
        if focused && m.away {
            m.back_since = Some(Instant::now());
        }
        m.away = !focused;
        if pressed {
            let just_back = m.back_since.is_some_and(|t| t.elapsed() < TO_FRONT);
            let too_soon = v.looked_at_for() < SEEN;
            m.pressed_on = if on && !m.menu && !just_back && !too_soon {
                m.seen.clone()
            } else {
                Vec::new()
            };
        }
        if on
            && let Some((i, pick)) = clicked
            && let Some(p) = v.lib.photos.get(i)
            && m.pressed_on.contains(&p.id)
        {
            let d = if pick {
                Decision::Pick
            } else {
                Decision::Reject
            };
            v.by_mouse = true;
            if v.view == crate::viewer::views::View::Single {
                v.decide(Some(d), advance);
            } else {
                // Beside each other: the photo clicked on, and all stay where they are.
                v.decide_at(i, d);
            }
            v.by_mouse = false;
            m.pressed_on.clear();
        }
        m.seen.clone_from(&v.painted);
        m.menu = egui::Popup::is_any_open(ctx);
        if on && v.is_hovered {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
        }
    }
}
