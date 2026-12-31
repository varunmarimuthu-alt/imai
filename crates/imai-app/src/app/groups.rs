// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! How to cull: through all photos, or group by group. Asked once, with the first folder.

use egui::{Button, RichText, Vec2};

use super::widgets::{dialog, go_button};
use super::{ImaiApp, UNIT};
use crate::settings::CullBy;
use crate::theme;

/// The face grid, as the settings and menus call it.
pub(super) const FACES: &str = "Open each burst as a grid of faces  (T: this burst)";
pub(super) const FACES_ABOUT: &str = "All frames of a burst beside each other, each cut to the \
     animal's face. Click those to keep, then Enter: the rest are rejected, and the next burst \
     opens.";

/// Both ways, with what they mean.
pub(super) const WAYS: [(CullBy, &str, &str); 2] = [
    (
        CullBy::Groups,
        "Group by group",
        "Photos taken in one burst are a group. The filmstrip shows every photo, with a heading \
         over each burst and the one you are in lit up. When it is decided, the next one begins \
         at its first photo.",
    ),
    (
        CullBy::All,
        "All photos",
        "Every photo in the filmstrip, one after the other.",
    ),
];

impl ImaiApp {
    /// The question is on screen.
    pub(super) fn asks_how_to_cull(&self) -> bool {
        self.ask_first
            && self.settings.cull_by.is_none()
            && self.viewer.is_some()
            && self.picker.is_none()
            && !self.at_start_window() // one window at a time
            && !self.show_skipped
    }

    /// Changes how to cull. The photo shown stays.
    pub fn set_cull_by(&mut self, by: CullBy) {
        self.settings.cull_by = Some(by);
        if let Some(v) = &mut self.viewer {
            v.by_group = by == CullBy::Groups;
            v.note = Some(
                match by {
                    CullBy::Groups => "Group by group: Page Down for the next group",
                    CullBy::All => "All photos",
                }
                .to_owned(),
            );
        }
    }

    /// G.
    pub(super) fn toggle_cull_by(&mut self) {
        self.set_cull_by(if self.settings.cull_by == Some(CullBy::Groups) {
            CullBy::All
        } else {
            CullBy::Groups
        });
    }

    pub(super) fn draw_how_to_cull(&mut self, ctx: &egui::Context) {
        if !self.asks_how_to_cull() {
            return;
        }
        let p = theme::current(ctx);
        let icon = self.icons.pick.clone();
        let mut chosen = None;
        let mut mouse = self.settings.mouse_cull;
        let mut faces = self.settings.face_grid;
        let open = dialog(ctx, "How do you want to cull?", &icon, |ui| {
            let wide = ui.available_width();
            for (by, name, about) in WAYS {
                let b = Button::new(theme::title(name)).min_size(Vec2::new(wide, 6.0 * UNIT));
                if ui.add(b).clicked() {
                    chosen = Some(by);
                }
                ui.label(RichText::new(about).small().color(p.text2));
                ui.add_space(UNIT);
            }
            ui.checkbox(&mut faces, FACES).on_hover_text(FACES_ABOUT);
            ui.checkbox(&mut mouse, super::mouse::WORDS)
                .on_hover_text(super::mouse::ABOUT);
            ui.add_space(UNIT);
            ui.label(
                RichText::new("Change it at any time with G and M, or in Settings.")
                    .small()
                    .color(p.text2),
            );
        });
        (self.settings.mouse_cull, self.settings.face_grid) = (mouse, faces);
        // Closing it is no choice against anything: Imai stays as it was.
        if let Some(by) = chosen.or((!open).then_some(CullBy::All)) {
            self.set_cull_by(by);
        }
    }

    /// The last photo was reached and some were passed over.
    pub(super) fn draw_passed_over(&mut self, ctx: &egui::Context) {
        if self.show_settings || self.at_start_window() || self.show_about || self.picker.is_some()
        {
            return;
        }
        let Some(n) = self
            .viewer
            .as_ref()
            .and_then(crate::viewer::Viewer::passed_over)
        else {
            return;
        };
        let p = theme::current(ctx);
        let icon = self.icons.undo.clone();
        let mut again = None;
        let photos = if n == 1 { "photo has" } else { "photos have" };
        let open = dialog(ctx, "You reached the last photo", &icon, |ui| {
            ui.label(format!("{n} {photos} no decision yet."));
            ui.add_space(UNIT);
            ui.label(
                RichText::new("They come up one after another. The rest stays as you decided it.")
                    .small()
                    .color(p.text2),
            );
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                if ui.add(go_button(&p, "Cull them now")).clicked() {
                    again = Some(true);
                }
                if ui.button("Not now").clicked() {
                    again = Some(false);
                }
            });
        });
        if let Some(a) = again.or((!open).then_some(false))
            && let Some(v) = &mut self.viewer
        {
            v.answer_passed(a);
        }
    }
}
