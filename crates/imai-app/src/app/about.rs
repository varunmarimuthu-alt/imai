// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The shortcuts sheet, About, the licences and the skipped files.

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::{Align2, Frame, Image, RichText, Ui, Vec2};

use super::{
    ABOUT_TITLE, AUTOPICK, CHANGE_OUTPUT, CLEAR_FILTERS, FILTERS, FIRST_PASS, IMPORT, ImaiApp,
    LAST_PASS, NAMES, NOTES, OPEN, PREFERENCES, REDO, SAVE, SEARCH, SHOW_OUTPUT, UNDO, ZOOM_50,
    ZOOM_100, ZOOM_200, floating, grid, keycap, section, shortcut_text, state_dot,
};
use crate::licences;
use crate::session::{self};
use crate::theme::{self, UNIT, tokens};

impl ImaiApp {
    /// The shortcuts sheet: every key in one overlay (? or F1).
    #[allow(clippy::too_many_lines)] // the list of keys
    pub(super) fn cheatsheet(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let rows: Vec<(String, &str)> = vec![
            ("← →".into(), "Previous / next photo"),
            ("Home  End".into(), "First / last photo"),
            ("N".into(), "Next undecided photo"),
            ("G".into(), "All photos, or group by group"),
            (
                "M".into(),
                "Mouse culling: left click picks, right click rejects",
            ),
            ("Page Down  Page Up".into(), "Next / previous group"),
            ("P  X  U".into(), "Pick, reject, clear"),
            ("1 – 5  0".into(), "Stars; 0 clears"),
            ("6  7  8  9".into(), "Red, yellow, green, blue label"),
            (shortcut_text(ctx, &UNDO), "Undo"),
            (shortcut_text(ctx, &REDO), "Redo"),
            ("J".into(), "Jump to the moment's best frame in focus"),
            ("K".into(), "Keep this frame, reject the rest of the moment"),
            ("C".into(), "Compare, the best frame in focus pinned"),
            ("Shift+C".into(), "Compare with this frame pinned"),
            ("Shift+P  Shift+X".into(), "Pick or reject the pinned frame"),
            ("V".into(), "Survey the whole moment"),
            ("B".into(), "The whole burst, moment by moment"),
            ("Z".into(), "Fit ↔ 100 % at the focus point"),
            ("Space  Backspace".into(), "Next / previous photo"),
            (
                "Space (hold)".into(),
                "Peek at 100 % (when chosen in Settings)",
            ),
            ("Delete".into(), "Reject, like X"),
            ("F".into(), "Fit"),
            (
                format!(
                    "{}  {}  {}",
                    shortcut_text(ctx, &ZOOM_100),
                    shortcut_text(ctx, &ZOOM_200),
                    shortcut_text(ctx, &ZOOM_50)
                ),
                "100 %, 200 %, 50 %",
            ),
            ("L".into(), "Keep the zoom between photos"),
            ("Double-click".into(), "Fit ↔ 100 % at the cursor"),
            ("A".into(), "Show or hide the focus point"),
            ("E".into(), "Focus peaking"),
            ("H".into(), "Clipping view"),
            ("I  Shift+H  /".into(), "Info, Histogram, Close-up panels"),
            ("S".into(), "Show or hide the filmstrip"),
            ("R".into(), "Render this frame from the raw data"),
            (shortcut_text(ctx, &FILTERS), "Filters"),
            (shortcut_text(ctx, &CLEAR_FILTERS), "Clear filters"),
            (shortcut_text(ctx, &FIRST_PASS), "Confirm suggested rejects"),
            (
                shortcut_text(ctx, &AUTOPICK),
                "Autopick, if turned on in Settings",
            ),
            (shortcut_text(ctx, &LAST_PASS), "Last pass"),
            (shortcut_text(ctx, &NAMES), "Name the picks"),
            (shortcut_text(ctx, &NOTES), "Field Notes"),
            (shortcut_text(ctx, &SEARCH), "Search my photos"),
            (shortcut_text(ctx, &OPEN), "Open folder"),
            (
                shortcut_text(ctx, &CHANGE_OUTPUT),
                "Change the output folder",
            ),
            (shortcut_text(ctx, &SHOW_OUTPUT), "Show the output folder"),
            (shortcut_text(ctx, &IMPORT), "Import from a card"),
            (shortcut_text(ctx, &SAVE), "Save keepers"),
            (shortcut_text(ctx, &PREFERENCES), "Settings"),
            ("F11".into(), "Full screen"),
            ("?  F1".into(), "Show or hide this sheet"),
            ("Esc".into(), "Close the front window, or fit"),
        ];
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        self.show_cheatsheet = floating(ctx, "Keyboard shortcuts", &icon, anchor, |ui| {
            let half = rows.len().div_ceil(2);
            ui.horizontal_top(|ui| {
                for (c, chunk) in rows.chunks(half).enumerate() {
                    egui::Grid::new(("cheatsheet", c))
                        .num_columns(2)
                        .spacing(Vec2::new(2.0 * UNIT, UNIT / 2.0))
                        .show(ui, |ui| {
                            for (key, action) in chunk {
                                keycap(ui, key, &p);
                                ui.label(*action);
                                ui.end_row();
                            }
                        });
                    ui.add_space(2.0 * UNIT);
                }
            });
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                state_dot(ui, Some(tokens::PICK));
                ui.label(RichText::new("Pick").small().color(p.text2));
                state_dot(ui, Some(tokens::REJECT));
                ui.label(RichText::new("Reject").small().color(p.text2));
                state_dot(ui, Some(tokens::SUGGEST));
                ui.label(RichText::new("Pre-capture frame").small().color(p.text2));
            });
        });
    }

    /// The skipped-files pop-up.
    pub(super) fn skipped_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(v) = &self.viewer else { return };
        let skipped = v.lib.skipped.clone();
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let n = skipped.len();
        let title = format!(
            "{} {} skipped",
            session::thousands(n),
            if n == 1 { "file was" } else { "files were" }
        );
        self.show_skipped = floating(ctx, &title, &icon, anchor, |ui| {
            ui.label(
                RichText::new("These are not photos Imai can show, or could not be read. They are left as they are.")
                    .color(p.text2),
            );
            ui.add_space(UNIT / 2.0);
            let row = ui.text_style_height(&egui::TextStyle::Small);
            egui::ScrollArea::vertical()
                .max_height(30.0 * UNIT)
                .show_rows(ui, row, skipped.len(), |ui, range| {
                    for s in &skipped[range] {
                        ui.label(RichText::new(format!("{}: {}", s.rel, s.reason)).small());
                    }
                });
        });
    }

    pub(super) fn about_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let mut open_licences = false;
        let anchor = self.beside(ctx, ABOUT_TITLE);
        let icon = self.icons.info.clone();
        self.show_about = floating(ctx, ABOUT_TITLE, &icon, anchor, |ui| {
            ui.vertical_centered(|ui| {
                let logo = if ui.visuals().dark_mode {
                    egui::include_image!("../../../../assets/brand/logo/mark-dark-ui.svg")
                } else {
                    egui::include_image!("../../../../assets/brand/logo/mark-light-ui.svg")
                };
                ui.add(Image::new(logo).fit_to_exact_size(Vec2::splat(6.0 * UNIT)));
                ui.label(theme::title("Imai"));
                ui.label(
                    RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).color(p.text2),
                );
                ui.label(RichText::new("Cull RAW in the blink of an eye").color(p.text2));
            });
            section(ui, &p, "Licence");
            ui.label(
                "Imai is free software under the GNU General Public License, version 3 or \
                 later. It comes with no warranty.",
            );
            section(ui, &p, "Credits");
            credits_grid(ui, &p);
            ui.add_space(UNIT);
            if ui.button("Licences and credits…").clicked() {
                open_licences = true;
            }
        });
        if open_licences {
            self.show_licences = true;
        }
    }

    /// Imai's licence, the credits, and the full licence text of every Rust library in the
    /// build (THIRD-PARTY-NOTICES.txt, generated by cargo-about and compiled in).
    pub(super) fn licences_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        // Offset from About so both stay visible when open together.
        let anchor = (Align2::CENTER_CENTER, Vec2::splat(3.0 * UNIT));
        let icon = self.icons.info.clone();
        self.show_licences = floating(ctx, "Licences and credits", &icon, anchor, |ui| {
            section(ui, &p, "Imai");
            ui.label(
                "Imai is free software: you can share and change it under the GNU General \
                 Public License, version 3 or later. It comes with no warranty.",
            );
            section(ui, &p, "Credits");
            credits_grid(ui, &p);
            section(ui, &p, "Open-source libraries");
            ui.label(
                RichText::new(format!(
                    "Imai is built with {} open-source Rust libraries. Their licences, \
                     with the libraries each covers:",
                    licences::library_count()
                ))
                .color(p.text2),
            );
            ui.add_space(UNIT / 2.0);
            let lines = licences::lines();
            let row = ui.text_style_height(&egui::TextStyle::Small);
            // Licence texts are laid out for 80 columns: give them room.
            ui.set_min_width(64.0 * UNIT);
            Frame::new()
                .fill(p.bg)
                .stroke(Stroke::new(tokens::HAIRLINE, p.border))
                .corner_radius(CornerRadius::same(tokens::RADIUS / 2))
                .inner_margin(Margin::same(grid(1)))
                .show(ui, |ui| {
                    egui::ScrollArea::both()
                        .id_salt("notices")
                        .min_scrolled_height(36.0 * UNIT)
                        .max_height(36.0 * UNIT)
                        .auto_shrink([false, false])
                        // Only the visible rows are laid out: the file is a few thousand lines.
                        .show_rows(ui, row, lines.len(), |ui, range| {
                            for line in &lines[range] {
                                ui.add(
                                    egui::Label::new(RichText::new(*line).small())
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                        });
                });
        });
    }
}

pub(super) const CREDITS: &[(&str, &str)] = &[
    ("Inter typeface", "SIL Open Font License 1.1"),
    ("OpenCLIP and CLIP, for searching", "MIT License"),
    ("egui and eframe", "MIT or Apache-2.0"),
    ("Rust standard library", "MIT or Apache-2.0"),
];

pub(super) fn credits_grid(ui: &mut Ui, p: &theme::Palette) {
    egui::Grid::new(ui.scope_id().with("credits"))
        .num_columns(2)
        .spacing(Vec2::new(3.0 * UNIT, UNIT / 2.0))
        .show(ui, |ui| {
            for (what, licence) in CREDITS {
                ui.label(*what);
                ui.label(RichText::new(*licence).color(p.text2));
                ui.end_row();
            }
        });
}
