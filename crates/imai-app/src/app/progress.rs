// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Progress page: sharp, out of focus and smeared photos month by month, and where focus is
//! missed. From the sessions' summaries, so no folder needs to be open.

use egui::{Align2, CornerRadius, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::{ImaiApp, UNIT, floating, section, state_dot};
use crate::notes::progress::{ENOUGH, LATELY, Progress, Tally};
use crate::session::thousands;
use crate::theme::{self, Palette, tokens};

/// The page's width.
const WIDE: f32 = 88.0 * UNIT;

impl ImaiApp {
    /// Opens the Progress page.
    pub fn open_progress(&mut self) {
        self.keep_session();
        self.history.read(&self.store);
        self.progress_open = true;
    }

    /// Whether the Progress page is open.
    pub fn is_progress_open(&self) -> bool {
        self.progress_open
    }

    pub(super) fn draw_progress(&mut self, ctx: &egui::Context) {
        if !self.progress_open || self.show_settings {
            return;
        }
        self.history.poll();
        let key = self.history.generation();
        if self.progress.as_ref().is_none_or(|(k, _)| *k != key) {
            self.progress = Some((key, Progress::of(&self.history.last(usize::MAX))));
        }
        let Some((_, page)) = &self.progress else {
            return;
        };
        let icon = self.icons.histogram.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        self.progress_open = floating(ctx, "Progress", &icon, anchor, |ui| {
            let p = theme::current(ui.ctx());
            let screen = ui.ctx().content_rect();
            let wide = (screen.width() - 8.0 * UNIT).min(WIDE);
            ui.set_width(wide);
            if page.months.is_empty() {
                ui.label(format!(
                    "Nothing here yet. Each folder with at least {ENOUGH} decided photos adds to \
                     it, once Field Notes has looked at them."
                ));
                return;
            }
            let high = (screen.height() - 16.0 * UNIT).max(30.0 * UNIT);
            egui::ScrollArea::vertical()
                .max_height(high)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(wide - 2.0 * UNIT);
                    months(ui, &p, page);
                    if !page.words.is_empty() {
                        section(ui, &p, "What stands out");
                        for w in &page.words {
                            ui.label(w);
                        }
                    }
                    tables(ui, &p, page);
                });
        });
    }
}

const PARTS: [(&str, usize); 3] = [("sharp", 0), ("out of focus", 1), ("movement", 2)];

fn ink(p: &Palette, part: usize) -> egui::Color32 {
    [p.accent, tokens::SUGGEST, tokens::REJECT][part]
}

/// One bar in three parts.
fn bar(ui: &mut Ui, p: &Palette, t: Tally, name: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0 * UNIT, 1.5 * UNIT), Sense::hover());
    let counts = [t.sharp, t.focus, t.movement];
    let words = PARTS
        .iter()
        .map(|(what, i)| format!("{} {what}", thousands(counts[*i])))
        .collect::<Vec<_>>()
        .join(", ");
    let words = format!("{name}: {words}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &words));
    response.on_hover_text(&words);
    let mut x = rect.min.x;
    for (_, i) in PARTS {
        #[allow(clippy::cast_precision_loss)] // photo counts
        let w = rect.width() * counts[i] as f32 / t.told.max(1) as f32;
        let part =
            Rect::from_min_size(pos2(x, rect.min.y), vec2((w - 1.0).max(0.0), rect.height()));
        ui.painter()
            .rect_filled(part, CornerRadius::same(2), ink(p, i));
        x += w;
    }
}

fn months(ui: &mut Ui, p: &Palette, page: &Progress) {
    section(ui, p, "Month by month");
    egui::Grid::new("progress-months")
        .num_columns(3)
        .spacing([1.5 * UNIT, UNIT / 2.0])
        .show(ui, |ui| {
            for m in &page.months {
                ui.label(RichText::new(&m.label).small());
                bar(ui, p, m.tally, &m.label);
                let mut words = vec![
                    format!("{:.0} % sharp", m.tally.in_focus() * 100.0),
                    format!("{:.0} % out of focus", m.tally.missed() * 100.0),
                ];
                words.extend(m.score.map(|s| format!("score {s}")));
                words.push(if m.sessions == 1 {
                    "1 shoot".into()
                } else {
                    format!("{} shoots", thousands(m.sessions))
                });
                let words = words.join("  ·  ");
                ui.label(RichText::new(words).small().color(p.text2));
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        for (name, i) in PARTS {
            state_dot(ui, Some(ink(p, i)));
            ui.label(RichText::new(name).small().color(p.text2));
        }
    });
}

fn tables(ui: &mut Ui, p: &Palette, page: &Progress) {
    if page.tables.is_empty() {
        return;
    }
    section(ui, p, "Out of focus, by");
    ui.label(
        RichText::new(format!(
            "The change compares the last {LATELY} months with those before, where both have \
             {ENOUGH} photos or more. Faint rows have too few photos to go by."
        ))
        .small()
        .color(p.text2),
    );
    for t in &page.tables {
        ui.add_space(UNIT);
        ui.label(RichText::new(&t.by).font(theme::semibold(tokens::SIZE_SMALL)));
        egui::Grid::new(("progress", &t.by))
            .num_columns(4)
            .spacing([1.5 * UNIT, UNIT / 2.0])
            .show(ui, |ui| {
                for r in &t.rows {
                    let faint = r.all.told < ENOUGH;
                    let text = if faint { p.text2 } else { p.text };
                    ui.label(RichText::new(&r.label).small().color(text));
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(16.0 * UNIT, 1.5 * UNIT), Sense::hover());
                    let round = CornerRadius::same(2);
                    ui.painter().rect_filled(rect, round, p.border);
                    let filled = Rect::from_min_size(
                        rect.min,
                        vec2(rect.width() * r.all.missed().min(1.0), rect.height()),
                    );
                    let ink = if faint {
                        tokens::SUGGEST.gamma_multiply(0.45)
                    } else {
                        tokens::SUGGEST
                    };
                    ui.painter().rect_filled(filled, round, ink);
                    ui.label(
                        RichText::new(format!(
                            "{:.0} %  of {}",
                            r.all.missed() * 100.0,
                            thousands(r.all.told)
                        ))
                        .small()
                        .color(p.text2),
                    );
                    ui.label(RichText::new(change(r.change())).small().color(p.text2));
                    ui.end_row();
                }
            });
    }
}

/// A change in the share out of focus, in words: never by colour or a sign alone.
fn change(c: Option<f32>) -> String {
    match c {
        None => String::new(),
        Some(c) if c <= -0.02 => format!("better by {:.0} points", -c * 100.0),
        Some(c) if c >= 0.02 => format!("worse by {:.0} points", c * 100.0),
        Some(_) => "about the same".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::change;

    #[test]
    fn a_change_says_which_way_is_good() {
        assert_eq!(change(Some(-0.12)), "better by 12 points");
        assert_eq!(change(Some(0.05)), "worse by 5 points");
        assert_eq!(change(Some(0.01)), "about the same");
        assert_eq!(change(None), "");
    }
}
