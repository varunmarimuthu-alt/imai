// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The first and last pass, and the filters.

use egui::{Align2, RichText, Vec2};
use imai_id::search::Doing;

use super::{CLEAR_FILTERS, ImaiApp, MINUTE_END, floating, shortcut_text};
use crate::theme::{self, UNIT};

impl ImaiApp {
    /// Ctrl+Shift+A: applies the first pass's soft-frame rejects (see `passes`).
    pub(super) fn apply_first_pass(&mut self) {
        if let Some(v) = &mut self.viewer {
            v.apply_first_pass();
        }
    }

    /// Ctrl+L: the last pass.
    pub(super) fn open_last_pass(&mut self) {
        if let Some(v) = &mut self.viewer {
            self.last_pass = Some(v.last_pass());
        }
    }

    /// The last pass's review (Ctrl+L): each flagged pick with its warnings, and how many
    /// photos are undecided; click one to go there.
    pub(super) fn last_pass_window(&mut self, ctx: &egui::Context) {
        let Some(mut review) = self.last_pass.take() else {
            return;
        };
        // Made before the photos were re-sorted: its indexes name other photos now.
        if self
            .viewer
            .as_ref()
            .is_none_or(|v| v.sort_generation != review.sort_generation)
        {
            self.close_last_pass();
            return;
        }
        let p = theme::current(ctx);
        let mut go = None;
        let mut picks_last = review.picks_last;
        let icon = self.icons.info.clone();
        let anchor = (Align2::RIGHT_TOP, Vec2::new(-2.0 * UNIT, 8.0 * UNIT));
        let open = floating(ctx, "Last pass", &icon, anchor, |ui| {
            ui.set_width(56.0 * UNIT);
            if review.items.is_empty() && review.undecided.is_empty() {
                ui.label(
                    "Nothing to look at again: every pick checks out and nothing is undecided.",
                );
                return;
            }
            let summary: Vec<String> = review
                .counts
                .iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect();
            ui.label(RichText::new(summary.join("  ·  ")).small().color(p.text2));
            if !review.undecided.is_empty() {
                let n = review.undecided.len();
                let text = format!(
                    "{n} photo{} still undecided: go to the first",
                    if n == 1 { "" } else { "s" }
                );
                if ui.link(text).clicked() {
                    go = review.undecided.first().copied();
                }
            }
            if !review.items.is_empty() {
                ui.checkbox(
                    &mut picks_last,
                    "Show flagged picks at the end of the filmstrip",
                );
                ui.add_space(UNIT / 2.0);
                let row_h = ui.text_style_height(&egui::TextStyle::Body) + UNIT / 2.0;
                egui::ScrollArea::vertical()
                    .max_height(40.0 * UNIT)
                    .show_rows(ui, row_h, review.items.len(), |ui, rows| {
                        for (i, name, words) in &review.items[rows] {
                            ui.horizontal(|ui| {
                                if ui.link(name).clicked() {
                                    go = Some(*i);
                                }
                                ui.label(RichText::new(words.join("; ")).small().color(p.text2));
                            });
                        }
                    });
            }
            ui.label(
                RichText::new("Suggestions only: nothing changes until you decide.")
                    .small()
                    .color(p.text2),
            );
        });
        if let Some(v) = &mut self.viewer {
            if picks_last != review.picks_last {
                review.picks_last = picks_last;
                v.set_flagged_last(&review, picks_last);
                v.reorder();
            }
            if let Some(i) = go {
                v.go(i);
            }
        }
        if open {
            self.last_pass = Some(review);
        } else {
            self.close_last_pass();
        }
    }

    /// Closes the last pass's review and puts flagged picks back in place.
    pub(super) fn close_last_pass(&mut self) {
        self.last_pass = None;
        if let Some(v) = &mut self.viewer
            && !v.flagged_last.is_empty()
        {
            v.flagged_last.clear();
            v.reorder();
        }
    }

    /// Filters by ISO, lens and capture time (Ctrl+F), with the decision filter.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one window, top to bottom
    pub(super) fn filters_window(&mut self, ctx: &egui::Context) {
        let Some(v) = &mut self.viewer else {
            self.show_filters = false;
            return;
        };
        let p = theme::current(ctx);
        let mut f = v.facets.clone();
        let ((iso_range, time_range), lenses) = v.facet_ranges();
        // Offered once something was seen doing it.
        let seen = (0..v.len()).fold(0, |bits, i| bits | v.doing(i));
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_TOP, Vec2::new(0.0, 8.0 * UNIT));
        let mut clear = false;
        let open = floating(ctx, "Filters", &icon, anchor, |ui| {
            ui.set_width(48.0 * UNIT);
            egui::Grid::new("filters")
                .num_columns(2)
                .spacing(Vec2::new(2.0 * UNIT, UNIT))
                .show(ui, |ui| {
                    ui.label("ISO");
                    ui.horizontal(|ui| {
                        if let Some((lo, hi)) = iso_range {
                            let mut on = f.iso.is_some();
                            ui.checkbox(&mut on, "");
                            let (mut a, mut b) = f.iso.unwrap_or((lo, hi));
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut a).range(lo..=hi).speed(50),
                            );
                            ui.label("to");
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut b).range(lo..=hi).speed(50),
                            );
                            f.iso = on.then_some((a.min(b), a.max(b)));
                        } else {
                            ui.label(RichText::new("not recorded").color(p.text2));
                        }
                    });
                    ui.end_row();
                    ui.label("Lens");
                    egui::ComboBox::from_id_salt("filter-lens")
                        .selected_text(f.lens.clone().unwrap_or_else(|| "Any lens".to_owned()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut f.lens, None, "Any lens");
                            for l in &lenses {
                                ui.selectable_value(&mut f.lens, Some(l.clone()), l);
                            }
                        })
                        .response
                        .widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Lens")
                        });
                    ui.end_row();
                    ui.label("Score");
                    ui.horizontal(|ui| {
                        let mut on = f.score.is_some();
                        ui.checkbox(&mut on, "");
                        let (mut a, mut b) = f.score.unwrap_or((0, 50));
                        ui.add_enabled(on, egui::DragValue::new(&mut a).range(0..=100));
                        ui.label("to");
                        ui.add_enabled(on, egui::DragValue::new(&mut b).range(0..=100));
                        f.score = on.then_some((a.min(b), a.max(b)));
                        ui.add_space(UNIT);
                        ui.checkbox(&mut f.weakest_first, "Weakest first");
                    });
                    ui.end_row();
                    if seen != 0 || f.doing.is_some() {
                        ui.label("Behaviour");
                        egui::ComboBox::from_id_salt("filter-doing")
                            .selected_text(f.doing.map_or("Any behaviour", Doing::name))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut f.doing, None, "Any behaviour");
                                for d in Doing::ALL.into_iter().filter(|d| seen & d.bit() != 0) {
                                    ui.selectable_value(&mut f.doing, Some(d), d.name());
                                }
                            })
                            .response
                            .widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Behaviour")
                            });
                        ui.end_row();
                    }
                    ui.label("Captured");
                    ui.horizontal(|ui| {
                        if let Some((t0, t1)) = time_range.filter(|(a, b)| b > a) {
                            let mut on = f.time.is_some();
                            ui.checkbox(&mut on, "");
                            let (a, b) = f.time.unwrap_or((t0, t1));
                            // Whole minutes from the first capture: the start of minute `ma`
                            // to the end of minute `mb`. Stored as times and read back by
                            // rounding, so the values hold still from frame to frame.
                            let span = ((t1 - t0) / 60.0).floor();
                            let (mut ma, mut mb) = (
                                ((a - t0) / 60.0).round().clamp(0.0, span),
                                ((b - t0 - MINUTE_END) / 60.0).round().clamp(0.0, span),
                            );
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut ma)
                                    .range(0.0..=span)
                                    .custom_formatter(|m, _| clock(t0 + m * 60.0)),
                            );
                            ui.label("to");
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut mb)
                                    .range(0.0..=span)
                                    .custom_formatter(|m, _| clock(t0 + m * 60.0)),
                            );
                            f.time = on.then(|| {
                                let (x, y) = (ma.min(mb), ma.max(mb));
                                (t0 + x * 60.0, t0 + y * 60.0 + MINUTE_END)
                            });
                        } else {
                            ui.label(RichText::new("one moment only").color(p.text2));
                        }
                    });
                    ui.end_row();
                });
            ui.add_space(UNIT / 2.0);
            ui.horizontal(|ui| {
                clear = ui.button("Clear filters").clicked();
                ui.label(
                    RichText::new(shortcut_text(ui.ctx(), &CLEAR_FILTERS))
                        .small()
                        .color(p.text2),
                );
            });
        });
        if clear {
            f = crate::viewer::passes::Facets::default();
        }
        if f != v.facets {
            v.set_facets(f);
        }
        if !open {
            self.show_filters = false;
        }
    }
}

/// Seconds (as `captured_seconds`) as "14:06".
pub(super) fn clock(t: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a time of day
    let s = t.max(0.0) as u64 % 86_400;
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}
