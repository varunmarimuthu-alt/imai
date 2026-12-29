// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The status bar, the list of writes and the banners.

use egui::epaint::Margin;
use egui::{Align, Align2, Frame, Layout, RichText, Ui, Vec2};

use super::{CARD_BANNER, ImaiApp, banner, floating, grid};
use crate::picker::Purpose;
use crate::session::{self, SaveMode};
use crate::theme::{self, UNIT, tokens};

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
            // With RAW files only, a JPEG is no photo left out.
            let raw_only = self.settings.standalone_jpegs == crate::library::StandaloneJpegs::Off;
            if !raw_only && !v.lib.hidden.is_empty() {
                let n = session::thousands(v.lib.hidden.len());
                parts.push(format!("{n} JPEGs not shown"));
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
                waiting.then(|| ("Card found: import it".to_owned(), false))
            });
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
                            ui.separator();
                            let ink = if ready { p.accent } else { p.text2 };
                            let r = ui.add(
                                egui::Label::new(RichText::new(text).small().color(ink))
                                    .sense(egui::Sense::click())
                                    .selectable(false),
                            );
                            open_notes = r
                                .on_hover_text(format!("Open Field Notes ({key})"))
                                .clicked();
                        }
                        if let Some((text, bad)) = import {
                            ui.separator();
                            let ink = if bad { tokens::REJECT } else { p.accent };
                            let r = ui.add(
                                egui::Label::new(RichText::new(text).small().color(ink))
                                    .sense(egui::Sense::click())
                                    .selectable(false),
                            );
                            open_import = r.on_hover_text("Open the import (click)").clicked();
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
        if open_import {
            self.open_import();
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
        let _ = ctx;
    }
}
