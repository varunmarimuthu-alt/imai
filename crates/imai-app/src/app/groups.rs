// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! How to cull: through all photos, or group by group.

use egui::RichText;

use super::widgets::{dialog, go_button};
use super::{ImaiApp, UNIT};
use crate::settings::CullBy;
use crate::theme;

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
