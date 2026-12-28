// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! How to cull: through all photos, or group by group. Asked once, with the first folder.

use egui::{Align2, Button, RichText, Vec2};

use super::{ImaiApp, UNIT, floating};
use crate::settings::CullBy;
use crate::theme;

/// Both ways, with what they mean.
pub(super) const WAYS: [(CullBy, &str, &str); 2] = [
    (
        CullBy::Groups,
        "Group by group",
        "Photos taken in one burst are a group. The filmstrip opens one group at a time and shows \
         the others as stacks. The best frame has a star. When a group is decided, the next one \
         opens by itself.",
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
            && !self.show_cheatsheet // one window at a time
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
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let mut chosen = None;
        let mut mouse = self.settings.mouse_cull;
        let open = floating(ctx, "How do you want to cull?", &icon, anchor, |ui| {
            ui.set_width(52.0 * UNIT);
            for (by, name, about) in WAYS {
                let b =
                    Button::new(theme::title(name)).min_size(Vec2::new(52.0 * UNIT, 5.0 * UNIT));
                if ui.add(b).clicked() {
                    chosen = Some(by);
                }
                ui.label(RichText::new(about).small().color(p.text2));
                ui.add_space(UNIT);
            }
            ui.checkbox(&mut mouse, super::mouse::WORDS)
                .on_hover_text(super::mouse::ABOUT);
            ui.add_space(UNIT);
            ui.label(
                RichText::new("Change it at any time with G and M, or in Settings.")
                    .small()
                    .color(p.text2),
            );
        });
        self.settings.mouse_cull = mouse;
        // Closing it is no choice against anything: Imai stays as it was.
        if let Some(by) = chosen.or((!open).then_some(CullBy::All)) {
            self.set_cull_by(by);
        }
    }
}
