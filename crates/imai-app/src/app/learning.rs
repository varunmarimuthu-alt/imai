// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Settings → Learning: whether Imai learns from confirmed names, what it has learned, and
//! forgetting it.

use egui::{RichText, Ui};

use super::{UNIT, section};
use crate::learning::Learning;
use crate::theme;

/// The section's state while Settings is open.
#[derive(Default)]
pub(super) struct LearningSettings {
    /// "Forget everything" was pressed once and asks again.
    sure: bool,
}

impl LearningSettings {
    pub(super) fn ui(&mut self, ui: &mut Ui, on: &mut bool, learning: &mut Learning) {
        let p = theme::current(ui.ctx());
        section(ui, &p, "Learning");
        ui.checkbox(on, "Learn from the names I confirm");
        let small = |ui: &mut Ui, text: String| {
            ui.label(RichText::new(text).small().color(p.text2));
        };
        let names = learning.learned().names();
        if names.is_empty() {
            small(
                ui,
                "Each name you confirm helps Imai with your next photos. It stays on this \
                 computer."
                    .into(),
            );
            return;
        }
        let moments: usize = names.values().sum();
        small(
            ui,
            format!(
                "Learned {} from {moments} moment{}. It stays on this computer.",
                if names.len() == 1 {
                    "1 name".to_owned()
                } else {
                    format!("{} names", names.len())
                },
                if moments == 1 { "" } else { "s" }
            ),
        );
        let mut forget = None;
        egui::CollapsingHeader::new("What it has learned")
            .id_salt("learned-names")
            .show(ui, |ui| {
                egui::Grid::new("learned")
                    .num_columns(3)
                    .spacing([3.0 * UNIT, UNIT / 2.0])
                    .show(ui, |ui| {
                        for ((common, group), n) in &names {
                            ui.label(common);
                            ui.label(RichText::new(n.to_string()).small().color(p.text2));
                            if ui.small_button("Forget").clicked() {
                                forget = Some((group.clone(), common.clone()));
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some((group, common)) = forget {
            learning.forget(Some((&group, &common)));
        }
        ui.horizontal(|ui| {
            if !self.sure {
                self.sure = ui.button("Forget everything…").clicked();
                return;
            }
            if ui.button("Yes, forget everything").clicked() {
                learning.forget(None);
                self.sure = false;
            }
            if ui.button("Keep it").clicked() {
                self.sure = false;
            }
        });
    }
}
