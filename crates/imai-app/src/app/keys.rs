// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every key and shortcut of the main window.

use egui::{Key, Modifiers};
use imai_cull::book::Edit;

use super::{
    AUTOPICK, CHANGE_OUTPUT, CLEAR_FILTERS, FILTERS, FIRST_PASS, FULLSCREEN, HELP, IMPORT, ImaiApp,
    LAST_PASS, NAMES, NOTES, OPEN, PREFERENCES, QUIT, REDO, REDO_Y, SAVE, SEARCH, SHOW_OUTPUT,
    SORT, UNDO, ZOOM_50, ZOOM_100, ZOOM_200, ZOOM_FIT, ZOOM_IN, ZOOM_IN_EQ, ZOOM_OUT,
};
use crate::picker::Purpose;
use crate::session::{self, Decision, Filter};

/// The keys that decide about a photo.
const DECIDING: [Key; 7] = [
    Key::P,
    Key::X,
    Key::Delete,
    Key::K,
    Key::U,
    Key::Enter,
    Key::T,
];

impl ImaiApp {
    #[allow(clippy::too_many_lines)] // one flat list of shortcuts reads best
    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Hold Space to peek at 100 % at the focus point; let go (or anything taking the
        // keyboard: a menu, a text field, the chooser) ends the peek.
        let space = ctx.input(|i| i.key_down(Key::Space)) && self.review.is_none();
        if let Some(v) = &mut self.viewer {
            v.peeking = false;
        }
        // An open menu or a text field takes the keyboard first.
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        // Ctrl+Shift+O before Ctrl+O: the shorter shortcut also matches with Shift held.
        let [change_output, show_output] =
            ctx.input_mut(|i| [CHANGE_OUTPUT, SHOW_OUTPUT].map(|s| i.consume_shortcut(&s)));
        if change_output && self.viewer.is_some() {
            self.choose(Purpose::Save);
        }
        if show_output {
            self.show_output();
        }
        let [open, import, save, search, quit, prefs, help, full] = ctx.input_mut(|i| {
            [
                OPEN,
                IMPORT,
                SAVE,
                SEARCH,
                QUIT,
                PREFERENCES,
                HELP,
                FULLSCREEN,
            ]
            .map(|s| i.consume_shortcut(&s))
        });
        if open {
            self.choose(Purpose::Open);
        }
        if import {
            self.open_import();
        }
        if save {
            if self.show_settings {
                self.save_settings_now();
            } else {
                self.start_save_dialog();
            }
        }
        if search {
            if self.search.open {
                self.search.open = false;
            } else {
                self.open_search(ctx);
            }
        }
        if quit {
            Self::quit(ctx);
        }
        if prefs {
            self.open_settings();
        }
        if help {
            self.show_cheatsheet = !self.show_cheatsheet;
        }
        if full {
            self.toggle_fullscreen(ctx);
        }
        let covered = self.show_settings || self.picker.is_some() || self.summary.is_some();
        if self.review.is_some() && !covered && !self.at_start_window() {
            self.review_keys(ctx, typing);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.asking_to_quit {
                self.asking_to_quit = false;
            } else if let Some(p) = &mut self.picker {
                if p.naming.is_some() {
                    p.naming = None;
                } else {
                    self.picker = None;
                }
            } else if self.close_start() {
                // The next window of the start comes, if there is one.
            } else if self.show_licences {
                self.show_licences = false;
            } else if self.show_about {
                self.show_about = false;
            } else if self.settings_ask {
                self.settings_ask = false;
            } else if self.show_settings {
                self.show_settings = false;
            } else if self.show_skipped {
                self.show_skipped = false;
            } else if self.summary.is_some() {
                self.close_summary();
            } else if self.shows_import() {
                self.close_import();
            } else if self.scorecard.is_some() {
                self.scorecard = None;
            } else if self.search.open {
                self.search.open = false;
            } else if self.is_asking_to_sort() {
                if self.finish.step == Some(super::finish::Step::Ask) {
                    self.stop_here();
                } else {
                    self.finish.step = None;
                }
            } else if self.progress_open {
                self.progress_open = false;
            } else if self.notes_open {
                self.notes_open = false;
            } else if self.autopick_open {
                self.autopick_open = false;
            } else if self.names_window.is_some() {
                self.names_window = None;
            } else if self.last_pass.is_some() {
                self.close_last_pass();
            } else if self.show_filters {
                self.show_filters = false;
            } else if let Some(v) = &mut self.viewer {
                if v.view != crate::viewer::views::View::Single && v.zoom.scale.is_none() {
                    v.view = crate::viewer::views::View::Single;
                } else {
                    v.fit();
                }
            }
        }
        if typing || self.picker.is_some() {
            return;
        }
        // The species page has keys of its own; those of the photo area would decide about
        // photos nobody is choosing between.
        if self.review.is_some() {
            return;
        }
        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Questionmark)
                || i.consume_key(Modifiers::SHIFT, Key::Questionmark)
                || i.consume_key(Modifiers::SHIFT, Key::Slash)
        }) {
            self.show_cheatsheet = !self.show_cheatsheet;
        }
        // Settings cover the photo and everything about it; while the folder is read there is none.
        // A key pressed as the reading ends was not about the photo that comes up.
        let unseen = std::mem::take(&mut self.reading_shown);
        if self.show_settings || self.is_reading() || unseen {
            return;
        }
        // Shift+Ctrl+N before Ctrl+N: the shorter shortcut also matches with Shift held.
        if ctx.input_mut(|i| i.consume_shortcut(&SORT)) && self.viewer.is_some() {
            self.sort_keepers(ctx);
            return;
        }
        // Panels: I Info, Shift+H Histogram, / Close-up (Imai 1's keys).
        for (mods, key, name) in [
            (Modifiers::NONE, Key::I, "info"),
            (Modifiers::SHIFT, Key::H, "histogram"),
            (Modifiers::NONE, Key::Slash, "close-up"),
        ] {
            if ctx.input_mut(|i| i.consume_key(mods, key)) {
                self.toggle_panel(name);
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::S)) {
            self.settings.show_filmstrip = !self.settings.show_filmstrip;
        }
        // Clear before open: Ctrl+Shift+F also matches Ctrl+F when Shift is ignored.
        let [first, last, clear, filters] = ctx.input_mut(|i| {
            [FIRST_PASS, LAST_PASS, CLEAR_FILTERS, FILTERS].map(|s| i.consume_shortcut(&s))
        });
        if clear {
            if let Some(v) = &mut self.viewer {
                v.set_facets(crate::viewer::passes::Facets::default());
                v.set_filter(Filter::All);
            }
        } else if filters {
            self.show_filters = !self.show_filters;
        }
        if first {
            self.apply_first_pass();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&NOTES)) && self.viewer.is_some() {
            if self.notes_open {
                self.notes_open = false;
            } else {
                self.open_notes();
            }
        }
        if ctx.input_mut(|i| i.consume_shortcut(&AUTOPICK)) {
            if self.autopick_open {
                self.autopick_open = false;
            } else {
                self.open_autopick();
            }
        }
        if ctx.input_mut(|i| i.consume_shortcut(&NAMES)) && self.viewer.is_some() {
            if self.names_window.is_some() {
                self.names_window = None;
            } else {
                self.open_names(ctx);
            }
        }
        if last {
            self.open_last_pass();
        }
        // OK, as everywhere.
        if self.show_skipped && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            self.show_skipped = false;
            return;
        }
        // These pages cover the photo: nobody decides about one they cannot see.
        if self.at_start_window()
            || self.notes_open
            || self.progress_open
            || self.search.open
            || self.autopick_open
            || self.summary.is_some()
            || self.is_asking_to_sort()
            || self.has_box_open()
        {
            return;
        }
        self.names_keys(ctx);
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::O)) {
            self.settings.face_circles = !self.settings.face_circles;
        }
        if let Some(v) = &mut self.viewer
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Backspace))
        {
            v.go_back();
        }
        if self.viewer.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::G)) {
            self.toggle_cull_by();
        }
        if self.viewer.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::M)) {
            self.set_mouse_cull(!self.settings.mouse_cull);
        }
        if self.viewer.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::W)) {
            self.next_burst_view();
        }
        let advance = self.settings.auto_advance;
        let Some(v) = &mut self.viewer else { return };
        if v.shows_winner() {
            winner_keys(ctx, v);
        }
        // A key held down repeats: it may step through photos, never decide those it passes.
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(e, egui::Event::Key { key, pressed: true, repeat: true, .. }
                    if DECIDING.contains(key))
            });
        });
        let k = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        // Space: the next photo, as in Imai 1; held, a peek at 100 % when that is chosen in
        // Settings. Backspace: the photo before.
        let space_next = !self.settings.space_peek && k(Key::Space);
        if k(Key::ArrowRight) || k(Key::ArrowDown) || space_next {
            v.next();
        }
        if k(Key::ArrowLeft) || k(Key::ArrowUp) || k(Key::Backspace) {
            v.prev();
        }
        if k(Key::PageDown) {
            v.step_group(true);
        }
        if k(Key::PageUp) {
            v.step_group(false);
        }
        if k(Key::Home) {
            v.go_end(false);
        }
        if k(Key::End) {
            v.go_end(true);
        }
        // Shift+C pins this frame in Compare; Shift+P / Shift+X decide the pinned frame.
        // First: a plain key also matches with Shift held.
        let shift = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, key));
        if shift(Key::C) {
            v.toggle_compare(true);
        }
        if shift(Key::P) {
            v.decide_pinned(Decision::Pick);
        }
        if shift(Key::X) {
            v.decide_pinned(Decision::Reject);
        }
        if k(Key::T) {
            v.toggle_faces();
        }
        if k(Key::D) {
            v.toggle_face_zoom();
        }
        // In the face grid the photo in hand is marked; Enter decides the burst.
        if v.shows_faces() {
            let (cur, on) = (v.cur, k(Key::P));
            if on || k(Key::X) || k(Key::Delete) || k(Key::U) {
                v.choose_face(cur, Some(on));
            }
            if k(Key::Enter) {
                v.finish_faces();
            }
        } else if k(Key::Enter) {
            // The keeper suggested in this burst, if one is. Never by the same press that decided
            // the burst before it.
            v.keep_suggested();
        }
        if k(Key::P) {
            v.decide(Some(Decision::Pick), advance);
        }
        if k(Key::X) || k(Key::Delete) {
            v.decide(Some(Decision::Reject), advance);
        }
        if k(Key::U) {
            v.decide(None, false);
        }
        // Moments: J the suggested frame, K keep this and reject the rest, C compare, V
        // survey, B the burst.
        if k(Key::J) {
            v.jump_suggested();
        }
        if k(Key::K) {
            v.keep_current();
        }
        if k(Key::C) {
            v.toggle_compare(false);
        }
        if k(Key::V) {
            v.toggle_survey();
        }
        if k(Key::B) {
            v.toggle_burst_view();
        }
        if k(Key::N) {
            v.next_undecided();
        }
        if k(Key::R) {
            v.toggle_raw_render(ctx);
        }
        // 1–5 stars, 0 clears; 6–9 labels (the same key again clears it).
        for (key, n) in [
            (Key::Num0, 0u8),
            (Key::Num1, 1),
            (Key::Num2, 2),
            (Key::Num3, 3),
            (Key::Num4, 4),
            (Key::Num5, 5),
        ] {
            if k(key) {
                v.mark(Edit::Rate(n), false);
            }
        }
        for (key, n) in [
            (Key::Num6, 6u8),
            (Key::Num7, 7),
            (Key::Num8, 8),
            (Key::Num9, 9),
        ] {
            if k(key) {
                let l = session::label_for_key(n);
                let now = v.current().map(|ph| v.cull.marks(ph).label);
                let edit = Edit::Label(if now == Some(l) { None } else { l });
                v.mark(edit, false);
            }
        }
        if k(Key::Z) {
            v.toggle_zoom();
        }
        // A the focus point, F fit, E peaking, H clipping, L keep zoom across photos.
        if k(Key::A) {
            v.show_focus = !v.show_focus;
        }
        if k(Key::F) {
            v.fit();
        }
        if k(Key::E) {
            v.peaking = !v.peaking;
        }
        if k(Key::H) {
            v.clipping = !v.clipping;
        }
        if k(Key::L) {
            v.zoom_lock = !v.zoom_lock;
            v.note = Some(if v.zoom_lock {
                "Zoom kept when moving between photos".to_owned()
            } else {
                "Each photo opens at fit".to_owned()
            });
        }
        let [z1, z2, z3] =
            ctx.input_mut(|i| [ZOOM_100, ZOOM_200, ZOOM_50].map(|s| i.consume_shortcut(&s)));
        if z1 {
            v.zoom_to(1.0);
        }
        if z2 {
            v.zoom_to(2.0);
        }
        if z3 {
            v.zoom_to(0.5);
        }
        // Redo first: Ctrl+Shift+Z also matches Ctrl+Z when Shift is ignored.
        let [redo, redo_y, undo, zin, zin2, zout, zfit] = ctx.input_mut(|i| {
            [REDO, REDO_Y, UNDO, ZOOM_IN, ZOOM_IN_EQ, ZOOM_OUT, ZOOM_FIT]
                .map(|s| i.consume_shortcut(&s))
        });
        if redo || redo_y {
            v.redo();
        } else if undo {
            v.undo();
        }
        if zin || zin2 {
            v.zoom_step(true);
        }
        if zout {
            v.zoom_step(false);
        }
        if zfit {
            v.fit();
        }
        v.peeking = space && self.settings.space_peek;
    }
}

/// The keys while two frames of a burst are compared. Those that decide about one photo do
/// nothing then: the question is which of the two is better.
impl ImaiApp {
    /// The window of the card is in sight.
    fn shows_import(&self) -> bool {
        self.import.as_ref().is_some_and(|w| !w.hidden)
    }

    /// Closes it; what is being copied goes on.
    pub(super) fn close_import(&mut self) {
        match &mut self.import {
            Some(w) if w.running() => w.hidden = true,
            _ => self.import = None,
        }
    }

    /// A box that asks or tells something lies over the photo.
    fn has_box_open(&self) -> bool {
        self.shows_import()
            || self.asking_to_quit
            || self.show_skipped
            || self.show_about
            || self.show_licences
    }
}

fn winner_keys(ctx: &egui::Context, v: &mut crate::viewer::Viewer) {
    use crate::viewer::winner::Better;
    // Held down, a key would answer about pairs nobody has seen.
    let pressed = |mods: Modifiers, key: Key| {
        ctx.input_mut(|i| {
            let held = |e: &egui::Event| {
                matches!(e, egui::Event::Key { key: k, pressed: true, repeat: true, .. } if *k == key)
            };
            i.events.retain(|e| !held(e));
            i.consume_key(mods, key)
        })
    };
    let plain = |key| pressed(Modifiers::NONE, key);
    let answer = if plain(Key::ArrowLeft) {
        Some(Better::Left)
    } else if plain(Key::ArrowRight) {
        Some(Better::Right)
    } else if plain(Key::ArrowUp) {
        Some(Better::Both)
    } else {
        None
    };
    if let Some(a) = answer {
        v.better(a);
        return;
    }
    // Ctrl+Z goes on to the last burst once there is no answer to take back.
    let undo = v.can_go_back_in_winner()
        && !ctx.input(|i| i.modifiers.shift)
        && pressed(Modifiers::COMMAND, Key::Z);
    if plain(Key::Backspace) || undo {
        v.better_back();
    }
    if plain(Key::X) || plain(Key::Delete) {
        v.none_wins();
        return;
    }
    if plain(Key::Z) {
        v.toggle_winner_whole();
    }
    let mut other = false;
    for key in [Key::P, Key::U, Key::K, Key::Space, Key::ArrowDown] {
        other |= plain(key);
    }
    // Enter is for the suggested keeper, where there is one to suggest.
    other |= !v.suggests_here() && plain(Key::Enter);
    if other {
        v.note = Some("← the left one stays · → the right one is better · ↑ keep both".to_owned());
    }
}
