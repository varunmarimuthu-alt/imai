// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Settings → Learning: whether Imai learns from confirmed names, what it has learned, and
//! forgetting it.

use egui::{RichText, Ui};

use super::{UNIT, section};
use crate::learning::Learning;
use crate::taste::Tastes;
use crate::theme;

/// The section's state while Settings is open.
#[derive(Default)]
pub(super) struct LearningSettings {
    /// "Forget everything" was pressed once and asks again.
    sure: bool,
    /// The same for the decisions.
    sure_culling: bool,
}

impl LearningSettings {
    /// Learning from picks and rejects.
    pub(super) fn culling(&mut self, ui: &mut Ui, on: &mut bool, tastes: &mut Tastes) {
        let p = theme::current(ui.ctx());
        section(ui, &p, "Learning");
        ui.checkbox(on, "Learn from my picks and rejects, for Autopick");
        let text = super::score::what_it_knows(tastes.taste(), tastes.known());
        ui.label(
            RichText::new(format!("{text} It stays on this computer."))
                .small()
                .color(p.text2),
        );
        if tastes.known().1 > 0 {
            ask_twice(ui, &mut self.sure_culling, "Forget my decisions", || {
                tastes.forget();
            });
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, on: &mut bool, learning: &mut Learning) {
        let p = theme::current(ui.ctx());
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
        ask_twice(ui, &mut self.sure, "Forget everything", || {
            learning.forget(None);
        });
    }
}

/// A button that asks once more before it does what it says.
fn ask_twice(ui: &mut Ui, sure: &mut bool, what: &str, go: impl FnOnce()) {
    ui.horizontal(|ui| {
        if !*sure {
            *sure = ui.button(format!("{what}…")).clicked();
            return;
        }
        let mut lower = what.to_owned();
        if let Some(f) = lower.get_mut(..1) {
            f.make_ascii_lowercase();
        }
        if ui.button(format!("Yes, {lower}")).clicked() {
            go();
            *sure = false;
        }
        if ui.button("Keep it").clicked() {
            *sure = false;
        }
    });
}
