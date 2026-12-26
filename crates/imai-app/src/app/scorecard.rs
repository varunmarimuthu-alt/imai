// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The session scorecard.

use egui::epaint::CornerRadius;
use egui::{Align2, Button, RichText, Sense, Vec2};

use super::{ImaiApp, floating, section};
use crate::session::{self};
use crate::theme::{self, UNIT, tokens};

impl ImaiApp {
    /// Opens (or refreshes) the session scorecard and keeps a copy in Imai's data folder.
    pub fn open_scorecard(&mut self) {
        let Some(v) = &self.viewer else { return };
        let card = v.scorecard();
        let by = self.scorecard.as_ref().map_or(3, |s| s.2); // shutter speed first
        self.store.save(
            Some("scorecards"),
            &session::record_name(&v.lib.root).replace("session-", "scorecard-"),
            card.to_json(),
        );
        self.scorecard = Some((card, v.cull.generation, by));
    }

    /// The session scorecard (File → Session scorecard; shown after a save).
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one window, top to bottom
    pub(super) fn scorecard_window(&mut self, ctx: &egui::Context) {
        // Follow marks changed while it is open.
        if let (Some(v), Some((_, generation, _))) = (&self.viewer, &self.scorecard)
            && v.cull.generation != *generation
        {
            self.open_scorecard();
        }
        let Some((card, _, mut by)) = self.scorecard.clone() else {
            return;
        };
        let p = theme::current(ctx);
        let can_export = self
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_some());
        let mut export = false;
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Session scorecard", &icon, anchor, |ui| {
            ui.set_width(64.0 * UNIT);
            let t = &card.totals;
            let mut line = vec![
                count(t.photos, "photo", "photos"),
                count(t.bursts, "burst", "bursts"),
                format!("{} kept", session::thousands(t.counts.kept)),
                format!("{} rejected", session::thousands(t.counts.rejected)),
                format!("{} unmarked", session::thousands(t.counts.unmarked)),
            ];
            if let Some(r) = t.keeper_rate {
                line.push(format!("{r:.0} % kept"));
            }
            if t.skipped > 0 {
                line.push(format!("{} skipped", session::thousands(t.skipped)));
            }
            if let Some(span) = t.span_s.filter(|s| *s >= 1.0) {
                line.push(format!("shot over {}", span_text(span)));
            }
            ui.label(line.join("  ·  "));

            section(ui, &p, "Findings");
            if card.findings.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "None yet: findings need at least {} picked or rejected photos, and {} in a group.",
                        imai_cull::scorecard::MIN_SESSION,
                        imai_cull::scorecard::MIN_GROUP
                    ))
                    .small()
                    .color(p.text2),
                );
            }
            for f in &card.findings {
                ui.label(RichText::new(format!("•  {f}")).small());
            }

            section(ui, &p, "Kept and rejected by");
            let names: Vec<&str> = card.breakdowns.iter().map(|b| b.by.as_str()).collect();
            by = by.min(names.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("scorecard-by")
                .selected_text(names.get(by).copied().unwrap_or(""))
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut by, i, *n);
                    }
                })
                .response
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Kept and rejected by")
                });
            ui.add_space(UNIT / 2.0);
            let rows = card
                .breakdowns
                .get(by)
                .map(|b| b.rows.clone())
                .unwrap_or_default();
            if rows.is_empty() {
                ui.label(
                    RichText::new("Not recorded in these photos.")
                        .small()
                        .color(p.text2),
                );
            }
            egui::ScrollArea::vertical()
                .max_height(32.0 * UNIT)
                .show(ui, |ui| {
                    egui::Grid::new("scorecard-rows")
                        .num_columns(3)
                        .spacing([2.0 * UNIT, UNIT])
                        .show(ui, |ui| {
                            for r in &rows {
                                let c = &r.counts;
                                ui.label(RichText::new(&r.group).small());
                                // Kept (green) and rejected (red) as one bar.
                                let (rect, _) = ui.allocate_exact_size(
                                    Vec2::new(20.0 * UNIT, 1.5 * UNIT),
                                    Sense::hover(),
                                );
                                let painter = ui.painter();
                                painter.rect_filled(rect, CornerRadius::same(2), p.surface);
                                let d = c.decided();
                                if d > 0 {
                                    #[allow(clippy::cast_precision_loss)] // counts
                                    let kept_w = rect.width() * c.kept as f32 / d as f32;
                                    let (k, r_) = rect.split_left_right_at_x(rect.min.x + kept_w);
                                    painter.rect_filled(k, CornerRadius::same(2), tokens::PICK);
                                    painter.rect_filled(r_, CornerRadius::same(2), tokens::REJECT);
                                }
                                let rate = c
                                    .keeper_rate()
                                    .map_or_else(String::new, |r| format!(" ({r:.0} %)"));
                                let unmarked = if c.unmarked > 0 {
                                    format!(" · {} unmarked", c.unmarked)
                                } else {
                                    String::new()
                                };
                                let text = format!("{} of {} kept{rate}{unmarked}", c.kept, d);
                                ui.label(RichText::new(text).small().color(p.text2));
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                export = ui
                    .add_enabled(can_export, Button::new("Save as CSV and JSON"))
                    .on_hover_text("Saved at the top of the output folder")
                    .on_disabled_hover_text("Choose an output folder first")
                    .clicked();
                ui.label(
                    RichText::new("A copy is kept with Imai's settings.")
                        .small()
                        .color(p.text2),
                );
            });
        });
        if let Some(s) = &mut self.scorecard {
            s.2 = by;
        }
        if export && let Some(v) = &mut self.viewer {
            v.cull.export(vec![
                ("imai-scorecard.csv".to_owned(), card.to_csv().into_bytes()),
                ("imai-scorecard.json".to_owned(), card.to_json()),
            ]);
        }
        if !open {
            self.scorecard = None;
        }
    }
}

/// "1 photo", "1,388 photos".
pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        session::thousands(n),
        if n == 1 { one } else { many }
    )
}

/// 8,040 s → "2 h 14 min"; 95 s → "1 min 35 s".
pub(super) fn span_text(s: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a session's length
    let s = s.max(0.0).round() as u64;
    match (s / 3600, (s % 3600) / 60, s % 60) {
        (0, 0, sec) => format!("{sec} s"),
        (0, m, sec) => format!("{m} min {sec} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}
