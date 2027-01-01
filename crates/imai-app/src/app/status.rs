// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The status bar, the list of writes and the banners.

use egui::epaint::Margin;
use egui::{Align, Align2, Frame, Layout, RichText, Ui, Vec2};

use super::sorting::Sorting;
use super::{CARD_BANNER, ImaiApp, banner, floating, grid};
use crate::picker::Purpose;
use crate::session::{self, SaveMode};
use crate::theme::{self, UNIT, tokens};

/// Words in the bar that open something; whether they were clicked.
fn link(ui: &mut Ui, text: String, ink: egui::Color32, hint: &str) -> bool {
    ui.separator();
    let label = egui::Label::new(RichText::new(text).small().color(ink));
    let r = ui.add(label.sense(egui::Sense::click()).selectable(false));
    r.on_hover_text(hint).clicked()
}

/// How far the culling is: a thin bar, the photos left and about how long they take.
fn how_far(ui: &mut Ui, v: &mut crate::viewer::Viewer) {
    let all = v.counts().total;
    if all == 0 || !v.ready {
        return;
    }
    let p = theme::current(ui.ctx());
    let (left, time) = v.left();
    let words = match (left, time) {
        (0, _) => "All decided".to_owned(),
        (n, Some(t)) => format!("{} left, {t}", session::thousands(n)),
        (n, None) => format!("{} left", session::thousands(n)),
    };
    ui.separator();
    let label = egui::Label::new(RichText::new(words).small().color(p.text)).selectable(false);
    ui.add(label).on_hover_text(
        "Photos without a decision. The time goes by your pace; breaks do not count.",
    );
    let (r, _) = ui.allocate_exact_size(Vec2::new(14.0 * UNIT, UNIT / 2.0), egui::Sense::hover());
    let round = egui::CornerRadius::same(2);
    ui.painter()
        .rect_filled(r, round, p.text2.gamma_multiply(0.3));
    #[allow(clippy::cast_precision_loss)] // thousands of photos
    let done = (all - left.min(all)) as f32 / all as f32;
    let size = Vec2::new(r.width() * done, r.height());
    let part = egui::Rect::from_min_size(r.min, size);
    ui.painter().rect_filled(part, round, p.accent);
}

/// The status bar's height has room for this many lines.
const LINES: usize = 2;

impl ImaiApp {
    pub(super) fn status_text(&self) -> String {
        let mut parts = Vec::new();
        if let Some(v) = &self.viewer {
            if !v.is_empty() {
                parts.push(format!("Photo {} of {}", v.cur + 1, v.len()));
                if let Some(g) = v.group_place {
                    let photo = if g.photos > 1 {
                        format!(", photo {} of {}", g.photo, g.photos)
                    } else {
                        String::new()
                    };
                    parts.push(format!("Group {} of {}{photo}", g.group, g.groups));
                }
            }
            if let Some((d, t)) = v.cull.save_progress() {
                parts.push(format!("saving {} of {t} photos", d.min(t)));
            } else if let Some(out) = v.cull.output() {
                let mode = match v.cull.mode {
                    // Writes still queued on the writer thread (a slow drive) show here.
                    SaveMode::Live if v.cull.pending() > 0 => "copying…",
                    SaveMode::Live => "copying as you cull",
                    SaveMode::Batch => "copies on Save",
                };
                parts.push(format!(
                    "to {} ({mode})",
                    out.file_name().map_or_else(
                        || out.display().to_string(),
                        |n| n.to_string_lossy().into_owned()
                    )
                ));
            }
            if !v.lib.skipped.is_empty() {
                parts.push(format!("{} skipped", v.lib.skipped.len()));
            }
            if !v.ready {
                let (d, t) = v.meta_progress();
                parts.push(format!("reading {d} of {t}"));
            }
            if v.card_gone {
                parts.push(crate::decoder::CARD_REMOVED.to_owned());
            }
            if let Some(n) = &v.note {
                parts.push(n.clone());
            }
        }
        if self.store.is_second() {
            parts.push("another Imai window is open: it keeps the settings".to_owned());
        }
        if !self.status.is_empty() {
            parts.push(self.status.clone());
        }
        if parts.is_empty() {
            "No folder open".to_owned()
        } else {
            parts.join("  ·  ")
        }
    }

    /// What comes after culling, over the photo: Field Notes, then sorting. Once every photo is
    /// decided, while sorting is not done, and when more is picked after it was.
    fn next_steps(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.finish.step.is_some() || self.names_window.is_some() || self.is_page_open() {
            return;
        }
        let Some((text, sort)) = self.what_is_next() else {
            return;
        };
        let p = theme::current(ctx);
        let (mut notes, mut go) = (false, false);
        Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(tokens::HAIRLINE, p.accent))
            .corner_radius(egui::CornerRadius::same(tokens::RADIUS))
            .inner_margin(Margin::symmetric(grid(2), grid(1)))
            .outer_margin(Margin::symmetric(grid(1), grid(1) / 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    super::state_dot(ui, Some(p.accent));
                    ui.label(text);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let b = super::widgets::go_button(&p, &format!("2  {sort}"));
                        go = ui.add(b).clicked();
                        notes = ui
                            .button("1  Field Notes")
                            .on_hover_text("How your picks came out")
                            .clicked();
                    });
                });
            });
        if notes {
            self.open_notes();
        } else if go {
            self.go_on_sorting(ctx);
        }
    }

    /// Where the shoot stands after culling, in words, and what the button to go on says.
    pub fn what_is_next(&mut self) -> Option<(String, &'static str)> {
        let sorting = self.sorting()?;
        let v = self.viewer.as_mut()?;
        let new = v.new_picks().len();
        let culled = v.decided().1 >= v.len();
        let kept = v.decided().0;
        let n = session::thousands;
        match sorting {
            Sorting::Naming(..) => None,
            _ if new == 1 => Some(("1 new pick since you sorted".into(), "Sort it")),
            _ if new > 1 => Some((
                format!("{} new picks since you sorted", n(new)),
                "Sort them",
            )),
            Sorting::NotBegun if culled => {
                let s = if kept == 1 { "" } else { "s" };
                let text = format!("Every photo is decided: {} keeper{s}", n(kept));
                Some((text, "Sort the keepers"))
            }
            Sorting::ToName(left) => {
                let s = if left == 1 { "" } else { "s" };
                let text = format!("Sorting: {} moment{s} left to name", n(left));
                Some((text, "Go on sorting"))
            }
            Sorting::ToReview(left) => {
                let text = format!("Sorting: {} species to look over", n(left));
                Some((text, "Go on sorting"))
            }
            Sorting::NotBegun | Sorting::Done => None,
        }
    }

    /// What is left of the sorting, while its window is closed.
    fn sorting_in_short(&mut self) -> Option<String> {
        if self.names_window.is_some() || self.review.is_some() {
            return None;
        }
        match self.sorting()? {
            Sorting::Naming(done, all) => Some(format!("Naming {done} of {all}")),
            Sorting::ToName(n) => Some(format!("Resume sorting: {n} to name")),
            Sorting::ToReview(n) => Some(format!("Resume sorting: {n} species to look over")),
            Sorting::NotBegun | Sorting::Done => None,
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), 0));
        let text = self.status_text();
        // The last write: every copy, removal and XMP is reported here; failures in red.
        let last = self
            .viewer
            .as_ref()
            .and_then(|v| v.cull.last_status().cloned());
        let notes = self.notes_text();
        let key = super::shortcut_text(ui.ctx(), &super::NOTES);
        let import = self.import.as_ref().filter(|w| w.hidden);
        let import = import
            .and_then(crate::import::ImportWindow::in_short)
            .or_else(|| {
                let waiting = self.card_new && self.import.is_none();
                waiting.then(|| ("Card found: back it up or import it".to_owned(), false))
            });
        let sorting = self.sorting_in_short();
        let mut go_on = false;
        let (mut open_log, mut open_notes, mut open_import) = (false, false, false);
        egui::Panel::bottom("status-bar")
            .frame(frame)
            .exact_size(4.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let all = ui.available_width();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(concat!("Imai ", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(p.text2),
                        );
                        // Quiet, and to one side: culling comes first.
                        if let Some((text, ready)) = notes {
                            let ink = if ready { p.accent } else { p.text2 };
                            let hint = format!("Open Field Notes ({key})");
                            open_notes = link(ui, text, ink, &hint);
                        }
                        if let Some(text) = sorting {
                            go_on = link(ui, text, p.accent, "Go on where you left off");
                        }
                        if let Some((text, bad)) = import {
                            let ink = if bad { tokens::REJECT } else { p.accent };
                            open_import = link(ui, text, ink, "Open the import (click)");
                        }
                        if let Some(l) = last {
                            ui.separator();
                            let colour = if l.failure { tokens::REJECT } else { p.text2 };
                            let most = all * 0.4;
                            let words = theme::fitted(ui, &l.text, most, LINES, colour);
                            let r = ui
                                .add(
                                    egui::Label::new(words)
                                        .sense(egui::Sense::click())
                                        .selectable(false),
                                )
                                .on_hover_text("Every write this session (click)");
                            open_log = r.clicked();
                        }
                        if let Some(v) = &mut self.viewer {
                            how_far(ui, v);
                        }
                        ui.separator();
                        // The rest of the bar, on two lines and smaller if it must.
                        let room = ui.available_width();
                        let words = theme::fitted(ui, &text, room, LINES, p.text2);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.label(words);
                        });
                    });
                });
            });
        if go_on {
            self.go_on_sorting(ui.ctx());
        }
        if open_import {
            self.show_import();
        }
        if open_log {
            self.show_status_log = true;
        }
        if open_notes {
            self.open_notes();
        }
    }

    /// Every write reported this session, newest first.
    pub(super) fn status_log_window(&mut self, ctx: &egui::Context) {
        if !self.show_status_log {
            return;
        }
        let Some(v) = &self.viewer else { return };
        let p = theme::current(ctx);
        let lines: Vec<session::StatusLine> = v.cull.status.iter().rev().cloned().collect();
        let icon = self.icons.info.clone();
        let anchor = (Align2::RIGHT_BOTTOM, Vec2::new(-2.0 * UNIT, -8.0 * UNIT));
        let open = floating(ctx, "Writes this session", &icon, anchor, |ui| {
            ui.set_max_width(60.0 * UNIT);
            if lines.is_empty() {
                ui.label(RichText::new("Nothing written yet.").color(p.text2));
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for l in &lines {
                        let c = if l.failure { tokens::REJECT } else { p.text };
                        ui.label(RichText::new(&l.text).small().color(c));
                    }
                });
        });
        if !open {
            self.show_status_log = false;
        }
    }

    /// Banners above the loupe: the card is not backed up, the card was removed, a save that
    /// can be resumed.
    pub(super) fn banners(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(v) = &self.viewer else { return };
        let card_gone = v.card_gone;
        let removable = v.removable;
        if card_gone {
            banner(ui, &p, tokens::REJECT, crate::decoder::CARD_REMOVED, None);
        }
        if removable
            && !self.banner_dismissed
            && !card_gone
            && banner(ui, &p, p.text2, CARD_BANNER, Some("Dismiss"))
        {
            self.banner_dismissed = true;
        }
        // Failures stay until dismissed: nothing fails silently.
        let failures = v.cull.failures.len();
        if failures > 0 {
            let last = v.cull.failures.last().cloned().unwrap_or_default();
            let text = if failures == 1 {
                last
            } else {
                format!("{failures} writes failed. Latest: {last}")
            };
            if banner(ui, &p, tokens::REJECT, &text, Some("Dismiss"))
                && let Some(v) = &mut self.viewer
            {
                v.cull.failures.clear();
            }
        }
        let Some(v) = &self.viewer else { return };
        let marked = !v.cull.book.entries().is_empty();
        if v.cull.output().is_none() && marked && self.picker.is_none() {
            let text = match &v.cull.output_error {
                Some(e) => format!("Marks are kept but not copied: {e}."),
                None => "Marks are kept but not copied yet: choose where to save them.".to_owned(),
            };
            if banner(ui, &p, tokens::SUGGEST, &text, Some("Choose output folder")) {
                if self.settings.keepers_home.is_some() {
                    self.choose(Purpose::Save);
                } else {
                    self.choose(Purpose::Home);
                }
            }
        }
        let Some(v) = &self.viewer else { return };
        if let Some((d, t)) = v.cull.save_progress() {
            let text = format!("Saving {} of {t} photos…", d.min(t));
            if banner(ui, &p, p.text2, &text, Some("Stop"))
                && let Some(v) = &self.viewer
            {
                v.cull.stop_save();
            }
        }
        self.next_steps(ui, ctx);
    }
}
