// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every key in one window: first of all when Imai starts (until turned off), with ? or F1, and from Settings.

use egui::{Align2, KeyboardShortcut, RichText, Ui, Vec2};

use super::{
    AUTOPICK, CHANGE_OUTPUT, CLEAR_FILTERS, FILTERS, FIRST_PASS, FROM_CARD, GO_BACK, ImaiApp,
    LAST_PASS, NAMES, NOTES, OPEN, PREFERENCES, REDO, SAVE, SEARCH, SHOW_OUTPUT, SORT, UNDO,
    ZOOM_50, ZOOM_100, ZOOM_200, floating, keycap, section, shortcut_text, state_dot,
};
use crate::theme::{self, UNIT, tokens};

/// The switch, here and in Settings.
pub(super) const AT_START: &str = "Show the keys when Imai starts";

/// Keys, and what they do.
type Row = (String, &'static str);

/// The keys by what they are for, in three columns.
#[allow(clippy::too_many_lines)] // the list of keys
fn columns(ctx: &egui::Context) -> [Vec<(&'static str, Vec<Row>)>; 3] {
    let t = |keys: &str, what| (keys.to_owned(), what);
    let s = |keys: &[KeyboardShortcut], what| {
        let keys: Vec<String> = keys.iter().map(|k| shortcut_text(ctx, k)).collect();
        (keys.join("  "), what)
    };
    [
        vec![
            (
                "Decide",
                vec![
                    t("P  X  U", "Pick, reject, clear"),
                    t("Delete", "Reject, like X"),
                    t("M", "Mouse: left click picks, right rejects"),
                    t("1 – 5  0", "Stars; 0 clears"),
                    t("6  7  8  9", "Red, yellow, green, blue label"),
                    s(&[UNDO], "Undo"),
                    s(&[REDO], "Redo"),
                ],
            ),
            (
                "Bursts",
                vec![
                    t("G", "All photos, or group by group"),
                    t("W", "Another view of bursts"),
                    t("Page Down  Page Up", "Next / previous group"),
                    t("J", "Go to the best frame in focus"),
                    t("K", "Keep this one, reject the rest"),
                    t("C", "Compare with the best in focus"),
                    t("Shift+C", "Compare with this frame"),
                    t("Shift+P  Shift+X", "Pick, reject the pinned frame"),
                    t("V", "The whole moment"),
                    t("B", "The whole burst"),
                    t("T", "Its faces: click those to keep"),
                    t("Enter", "Keep the marked or suggested, reject the rest"),
                    t("←  →  ↑", "Two at a time: left, right, both"),
                ],
            ),
        ],
        vec![
            (
                "Move",
                vec![
                    t("← →", "Previous / next photo"),
                    t("Space  Backspace", "Next / previous photo"),
                    t("Home  End", "First / last photo"),
                    t("N", "Next undecided photo"),
                ],
            ),
            (
                "Zoom",
                vec![
                    t("Z", "Fit ↔ 100 % at the focus point"),
                    t("D", "The face, from photo to photo"),
                    t("Double-click", "Fit ↔ 100 % at the cursor"),
                    s(&[ZOOM_100, ZOOM_200, ZOOM_50], "100, 200, 50 %"),
                    t("F", "Fit"),
                    t("L", "Keep the zoom between photos"),
                    t("Space (hold)", "Peek at 100 %, if set in Settings"),
                ],
            ),
            (
                "Show",
                vec![
                    t("A", "Focus point"),
                    t("E", "Focus peaking"),
                    t("H", "Clipping"),
                    t("I  Shift+H  /", "Info, Histogram, Close-up"),
                    t("O", "Circles around face and eye"),
                    s(&[GO_BACK], "Back to where you were culling"),
                    t("S", "Filmstrip"),
                    t("R", "This frame from the raw data"),
                    t("F11", "Full screen"),
                ],
            ),
        ],
        vec![
            (
                "Folders",
                vec![
                    s(&[OPEN], "Cull a folder"),
                    s(&[FROM_CARD], "Cull from a card"),
                    s(&[SAVE], "Save keepers"),
                    s(&[SHOW_OUTPUT], "Show the output folder"),
                    s(&[CHANGE_OUTPUT], "Change the output folder"),
                ],
            ),
            (
                "Help with culling",
                vec![
                    s(&[FILTERS], "Filters"),
                    s(&[CLEAR_FILTERS], "Clear filters"),
                    s(&[FIRST_PASS], "Confirm suggested rejects"),
                    s(&[LAST_PASS], "Last pass"),
                    s(&[AUTOPICK], "Autopick, if turned on"),
                    s(&[SORT], "Sort the keepers by species"),
                    s(&[NAMES], "Name the picks"),
                    s(&[NOTES], "Field Notes"),
                    s(&[SEARCH], "Search my photos"),
                ],
            ),
            (
                "Imai",
                vec![
                    s(&[PREFERENCES], "Settings"),
                    t("?  F1", "Show or hide these keys"),
                    t("Esc", "Close the front window, or fit"),
                ],
            ),
        ],
    ]
}

impl ImaiApp {
    pub(super) fn cheatsheet(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let mut close = false;
        let at_start = &mut self.settings.keys_at_start;
        let open = floating(ctx, "Keyboard shortcuts", &icon, anchor, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 1.5 * UNIT;
                for (c, groups) in columns(ctx).into_iter().enumerate() {
                    ui.vertical(|ui| {
                        for (title, rows) in groups {
                            section(ui, &p, title);
                            egui::Grid::new(("cheatsheet", c, title))
                                .num_columns(2)
                                .min_row_height(0.0)
                                .spacing(Vec2::new(UNIT, 2.0))
                                .show(ui, |ui| {
                                    for (key, action) in rows {
                                        keycap(ui, &key, &p);
                                        ui.label(RichText::new(action).small());
                                        ui.end_row();
                                    }
                                });
                        }
                    });
                }
            });
            ui.add_space(UNIT);
            ui.separator();
            ui.add_space(UNIT / 2.0);
            ui.horizontal(|ui| {
                ui.checkbox(at_start, AT_START);
                ui.add_space(UNIT);
                dots(ui, &p);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("Got it").clicked();
                });
            });
        });
        self.show_cheatsheet = open && !close;
    }
}

/// What the dots on the filmstrip mean.
fn dots(ui: &mut Ui, p: &theme::Palette) {
    for (colour, what) in [
        (tokens::PICK, "Pick"),
        (tokens::REJECT, "Reject"),
        (tokens::SUGGEST, "Pre-capture frame"),
    ] {
        state_dot(ui, Some(colour));
        ui.label(RichText::new(what).small().color(p.text2));
    }
}
