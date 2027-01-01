// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Settings → Learning: whether Imai learns from confirmed names, what it has learned, and
//! forgetting it.

use egui::{RichText, Ui};

use imai_id::faces::ENOUGH;
use imai_vision::keeper::{Keeper, MOMENTS};

use super::{UNIT, section};
use crate::learning::Learning;
use crate::shown::ShownFaces;
use crate::taste::Tastes;
use crate::theme;

/// The section's state while Settings is open.
#[derive(Default)]
pub(super) struct LearningSettings {
    /// "Forget everything" was pressed once and asks again.
    sure: bool,
    /// The same for the decisions.
    sure_culling: bool,
    /// The same for the faces shown.
    sure_faces: bool,
}

impl LearningSettings {
    /// Learning from picks and rejects.
    pub(super) fn culling(&mut self, ui: &mut Ui, on: &mut bool, tastes: &mut Tastes) {
        let p = theme::current(ui.ctx());
        section(ui, &p, "Learning");
        ui.checkbox(on, "Learn from my picks and rejects");
        let text = super::score::what_it_knows(tastes.taste(), tastes.known());
        let star = star_knows(tastes.keeper());
        ui.label(
            RichText::new(format!(
                "{star} For Autopick: {text} It stays on this computer."
            ))
            .small()
            .color(p.text2),
        );
        if tastes.known().1 > 0 {
            ask_twice(ui, &mut self.sure_culling, "Forget my decisions", || {
                tastes.forget();
            });
        }
    }

    /// Learning where faces are.
    pub(super) fn faces(&mut self, ui: &mut Ui, shown: &mut ShownFaces) {
        let p = theme::current(ui.ctx());
        ui.label(
            RichText::new(format!(
                "Faces: {} It stays on this computer.",
                faces_known(shown)
            ))
            .small()
            .color(p.text2),
        );
        if shown.count() > 0 {
            ask_twice(
                ui,
                &mut self.sure_faces,
                "Forget the faces I showed",
                || {
                    shown.forget();
                },
            );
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

/// How far learning which frame the user keeps is, in words.
fn star_knows(k: Option<&Keeper>) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 100
    let percent = |v: f32| (v * 100.0).round() as u32;
    match k {
        Some(k) if k.is_ready() => format!(
            "The star goes by you now: in {} % of the moments it was tested on, it marked a frame \
             you kept (the sharpest face: {} %).",
            percent(k.right),
            percent(k.sharpest_right)
        ),
        Some(k) => format!(
            "The star goes by the sharpest face. Learned from {} moments, your choice is not \
             clearer than that yet.",
            k.moments
        ),
        None => format!(
            "The star goes by the sharpest face until there are {MOMENTS} moments in which you \
             kept some frames and rejected others."
        ),
    }
}

/// How far learning where faces are is, in words.
fn faces_known(s: &ShownFaces) -> String {
    match (&s.learned, s.count()) {
        (_, 0) => "when the Close-up misses a face, drag it there and press \"This is the face\". \
                   Imai measures that burst again and learns from it."
            .into(),
        (_, n) if n < ENOUGH => format!(
            "you have shown {n}. Imai learns from {ENOUGH} on; each burst you show is measured \
             again at once."
        ),
        (Some(c), _) if c.is_better() => format!(
            "learned from {} you showed. Tested on faces it had not learned from, it finds {} of \
             them ({} before).",
            c.from, c.after, c.before
        ),
        (Some(c), _) => format!(
            "you have shown {}. Tested on them, a change would not find faces better yet, so \
             Imai goes on as before.",
            c.from
        ),
        (None, n) => format!("you have shown {n}. Imai learns from them with the next photos."),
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
