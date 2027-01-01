// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The menu bar, the toolbar with its marks and the filter row.

use egui::epaint::{Margin, Stroke};
use egui::{
    Align, Button, Color32, Frame, Image, ImageSource, KeyboardShortcut, Layout, RichText, Ui, Vec2,
};
use imai_cull::book::Edit;

use super::{
    AUTOPICK, CHANGE_OUTPUT, FILTERS, FIRST_PASS, GO_BACK, IMPORT, ImaiApp, LAST_PASS, MOTIONS,
    NAMES, NOTES, OPEN, PREFERENCES, QUIT, SAVE, SEARCH, SHOW_OUTPUT, SORT, THEMES, UNDO, grid,
    shortcut_text,
};
use crate::picker::Purpose;
use crate::session::{self, Decision, Filter, Label};
use crate::theme::{self, UNIT, tokens};
use crate::viewer::{PANELS, Viewer};

/// Its button, at the top.
const BACK: &str = "← Back to where you were";

impl ImaiApp {
    /// The menu bar: File, Options, Preferences, About.
    pub(super) fn menu_bar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(1), 0));
        egui::Panel::top("menu-bar")
            .frame(frame)
            .exact_size(4.0 * UNIT)
            .show_separator_line(false)
            .show(ui, |ui| {
                // egui's menu bar is only one row tall; centre it in the 32-pt bar.
                ui.add_space(
                    ((ui.available_height() - ui.spacing().interact_size.y) / 2.0).max(0.0),
                );
                egui::MenuBar::new().ui(ui, |ui| {
                    let mark = if ui.visuals().dark_mode {
                        egui::include_image!("../../../../assets/brand/logo/mark-dark-ui.svg")
                    } else {
                        egui::include_image!("../../../../assets/brand/logo/mark-light-ui.svg")
                    };
                    ui.add(Image::new(mark).fit_to_exact_size(Vec2::splat(2.5 * UNIT)));
                    ui.add_space(UNIT / 2.0);
                    let ctx = ui.ctx().clone();
                    ui.menu_button("File", |ui| self.file_menu(ui, &ctx));
                    ui.menu_button("Options", |ui| self.options_menu(ui, &ctx));
                    ui.menu_button("Preferences", |ui| self.preferences_menu(ui, &ctx));
                    ui.menu_button("About", |ui| self.about_menu(ui));
                    ui.add_space(3.0 * UNIT);
                    self.back_button(ui);
                    self.update_button(ui, &p);
                });
            });
    }

    #[allow(clippy::too_many_lines)] // one entry after another
    pub(super) fn file_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if ui
            .add(menu_item(ctx, "Open folder…", Some(&OPEN)))
            .clicked()
        {
            self.choose(Purpose::Open);
        }
        if ui
            .add(menu_item(ctx, "Import from a card…", Some(&IMPORT)))
            .clicked()
        {
            self.open_import();
        }
        if ui
            .add(menu_item(ctx, "Back up…", None))
            .on_hover_text(
                "A card, a folder or a drive, as it is, each copy checked. Not for culling",
            )
            .clicked()
        {
            self.open_backup();
        }
        if ui
            .add(menu_item(ctx, "Search my photos…", Some(&SEARCH)))
            .on_hover_text("Find photos by what they show, in your own words")
            .clicked()
        {
            self.open_search(ctx);
        }
        ui.separator();
        let has = self.viewer.is_some();
        if ui
            .add_enabled(has, menu_item(ctx, "Output folder…", Some(&CHANGE_OUTPUT)))
            .clicked()
        {
            self.choose(Purpose::Save);
        }
        let has_output = self
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_some());
        if ui
            .add_enabled(
                has_output,
                menu_item(ctx, "Show output folder", Some(&SHOW_OUTPUT)),
            )
            .clicked()
        {
            self.show_output();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Save keepers…", Some(&SAVE)))
            .clicked()
        {
            self.start_save_dialog();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Field Notes…", Some(&NOTES)))
            .clicked()
        {
            self.open_notes();
        }
        if ui
            .add_enabled(has, Button::new("Session scorecard"))
            .clicked()
        {
            self.open_scorecard();
        }
        if ui
            .button("Progress")
            .on_hover_text("Sharp photos and missed focus, month by month")
            .clicked()
        {
            self.open_progress();
        }
        ui.separator();
        if ui
            .add_enabled(has, menu_item(ctx, "Filters…", Some(&FILTERS)))
            .clicked()
        {
            self.show_filters = true;
        }
        if ui
            .add_enabled(
                has,
                menu_item(ctx, "Confirm suggested rejects", Some(&FIRST_PASS)),
            )
            .clicked()
        {
            self.apply_first_pass();
        }
        // Only there once it is turned on in Settings: the user decides.
        if self.settings.autopick
            && ui
                .add_enabled(has, menu_item(ctx, "Autopick…", Some(&AUTOPICK)))
                .clicked()
        {
            self.open_autopick();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Last pass…", Some(&LAST_PASS)))
            .clicked()
        {
            self.open_last_pass();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Sort the keepers…", Some(&SORT)))
            .clicked()
        {
            self.sort_keepers(ctx);
        }
        if ui
            .button("Sort a folder…")
            .on_hover_text("By species, without culling it")
            .clicked()
        {
            self.choose(Purpose::Sort);
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Name picks…", Some(&NAMES)))
            .clicked()
        {
            self.open_names(ctx);
        }
        let skipped = self.viewer.as_ref().map_or(0, |v| v.lib.skipped.len());
        if ui
            .add_enabled(
                skipped > 0,
                Button::new(format!("Skipped files ({skipped})")),
            )
            .clicked()
        {
            self.show_skipped = true;
        }
        if ui
            .button("Open log folder")
            .on_hover_text("What Imai logged on this computer, to improve it. Nothing is sent.")
            .clicked()
        {
            self.show_logs();
        }
        ui.separator();
        if ui.add(menu_item(ctx, "Quit", Some(&QUIT))).clicked() {
            Self::quit(ctx);
        }
    }

    pub(super) fn options_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        for (name, title) in PANELS {
            let key = match name {
                "info" => "I",
                "histogram" => "Shift+H",
                _ => "/",
            };
            let mut open = self.settings.panel(name).open;
            if ui
                .checkbox(&mut open, format!("{title} panel  ({key})"))
                .changed()
            {
                self.toggle_panel(name);
            }
        }
        ui.checkbox(&mut self.settings.show_filmstrip, "Filmstrip  (S)");
        if ui
            .button("Show all panels")
            .on_hover_text("Open, unfolded and at their usual sizes")
            .clicked()
        {
            self.show_all_panels();
        }
        if let Some(v) = &mut self.viewer {
            ui.checkbox(&mut v.show_focus, "Focus point  (A)");
        }
        ui.separator();
        ui.label(
            RichText::new("Cull  (G)")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (by, name, about) in super::groups::WAYS {
            let now = self
                .settings
                .cull_by
                .unwrap_or(crate::settings::CullBy::All);
            if ui.radio(now == by, name).on_hover_text(about).clicked() {
                self.set_cull_by(by);
            }
        }
        ui.label(
            RichText::new("At a burst, show  (W)")
                .small()
                .color(theme::current(ctx).text2),
        );
        if Self::burst_view_list(ui, &mut self.settings.burst_view) {
            self.open_burst_choice();
            ui.close();
        }
        let mut mouse = self.settings.mouse_cull;
        if ui
            .checkbox(&mut mouse, "Mouse culling  (M)")
            .on_hover_text(super::mouse::WORDS)
            .changed()
        {
            self.set_mouse_cull(mouse);
        }
        ui.separator();
        ui.checkbox(&mut self.show_toolbar, "Toolbar");
        ui.checkbox(&mut self.show_status_bar, "Status bar");
        ui.separator();
        let mut full = self.fullscreen;
        if ui.checkbox(&mut full, "Full screen  (F11)").changed() {
            self.toggle_fullscreen(ctx);
        }
    }

    pub(super) fn preferences_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.label(
            RichText::new("Theme")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (pref, label) in THEMES {
            if ui.radio(self.settings.theme == pref, label).clicked() {
                self.set_theme(ctx, pref);
            }
        }
        ui.separator();
        ui.label(
            RichText::new("Motion")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (pref, label) in MOTIONS {
            if ui.radio(self.motion_pref == pref, label).clicked() {
                self.set_motion(ctx, pref);
            }
        }
        ui.separator();
        if ui
            .add(menu_item(ctx, "Settings…", Some(&PREFERENCES)))
            .clicked()
        {
            self.open_settings();
        }
        if ui.button("Check for updates…").clicked() {
            self.look_for_updates();
        }
    }

    pub(super) fn about_menu(&mut self, ui: &mut Ui) {
        if ui.button("About Imai").clicked() {
            self.show_about = true;
        }
        if ui
            .add(Button::new("Keyboard shortcuts").shortcut_text("?"))
            .clicked()
        {
            self.show_cheatsheet = true;
        }
        if ui.button("Licences and credits").clicked() {
            self.show_licences = true;
        }
    }

    /// The slim toolbar: open, import | pick, reject, unmark, undo | zoom | panels, settings.
    #[allow(clippy::too_many_lines)] // one row of buttons, left to right
    pub(super) fn toolbar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), grid(1) / 2));
        let has = self.viewer.as_ref().is_some_and(|v| !v.is_empty());
        let advance = self.settings.auto_advance;
        egui::Panel::top("toolbar")
            .frame(frame)
            .exact_size(5.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let ctx = ui.ctx().clone();
                    // Closer together where there is less room, so nothing is left out.
                    let tight = ctx.content_rect().width() < TIGHT;
                    if tight {
                        ui.spacing_mut().button_padding.x = UNIT / 2.0;
                        ui.spacing_mut().item_spacing.x = UNIT / 2.0;
                    }
                    let tip =
                        |s: &str, k: &KeyboardShortcut| format!("{s} ({})", shortcut_text(&ctx, k));
                    if Self::icon_button(
                        ui,
                        &self.icons.folder,
                        &tip("Open folder", &OPEN),
                        true,
                        false,
                    )
                    .clicked()
                    {
                        self.choose(Purpose::Open);
                    }
                    if Self::icon_button(
                        ui,
                        &self.icons.import,
                        &tip("Import from a card", &IMPORT),
                        true,
                        self.import.is_some(),
                    )
                    .clicked()
                    {
                        self.open_import();
                    }
                    ui.separator();
                    let decision = self
                        .viewer
                        .as_ref()
                        .and_then(|v| v.current().and_then(|ph| v.cull.decision(ph)));
                    let mut act: Option<Option<Decision>> = None;
                    if Self::icon_button(
                        ui,
                        &self.icons.pick,
                        "Pick (P)",
                        has,
                        decision == Some(Decision::Pick),
                    )
                    .clicked()
                    {
                        act = Some(Some(Decision::Pick));
                    }
                    if Self::icon_button(
                        ui,
                        &self.icons.reject,
                        "Reject (X)",
                        has,
                        decision == Some(Decision::Reject),
                    )
                    .clicked()
                    {
                        act = Some(Some(Decision::Reject));
                    }
                    if Self::icon_button(ui, &self.icons.unmark, "Clear decision (U)", has, false)
                        .clicked()
                    {
                        act = Some(None);
                    }
                    let undo =
                        Self::icon_button(ui, &self.icons.undo, &tip("Undo", &UNDO), has, false)
                            .clicked();
                    let mouse_on = self.settings.mouse_cull;
                    let words = format!("{} (M)", super::mouse::WORDS);
                    if Self::icon_button(ui, &self.icons.mouse, &words, has, mouse_on).clicked() {
                        self.set_mouse_cull(!mouse_on);
                    }
                    ui.separator();
                    let zoomed = self.viewer.as_ref().is_some_and(|v| v.zoom.scale.is_some());
                    let zoom =
                        Self::icon_button(ui, &self.icons.zoom, "Zoom to 100 % (Z)", has, zoomed)
                            .clicked();
                    let naming = self.names_window.is_some();
                    let names = tip("Name the picks", &NAMES);
                    if Self::icon_button(ui, &self.icons.names, &names, has, naming).clicked() {
                        if naming {
                            self.names_window = None;
                        } else {
                            self.open_names(&ctx);
                        }
                    }
                    if let Some(v) = &mut self.viewer {
                        if let Some(d) = act {
                            v.decide(d, advance);
                        }
                        if undo {
                            v.undo();
                        }
                        if zoom {
                            v.toggle_zoom();
                        }
                        ui.separator();
                        Self::marks_row(ui, v, &p);
                        ui.separator();
                        // Without the panel and settings buttons on the right.
                        let right = if tight { 25.0 } else { 35.0 };
                        let room = ui.available_width() - right * UNIT;
                        Self::filter_row(ui, v, &p, room);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Self::icon_button(
                            ui,
                            &self.icons.settings,
                            &tip("Settings", &PREFERENCES),
                            true,
                            false,
                        )
                        .clicked()
                        {
                            self.open_settings();
                        }
                        ui.separator();
                        for (name, title) in PANELS.iter().rev() {
                            let key = match *name {
                                "info" => "I",
                                "histogram" => "Shift+H",
                                _ => "/",
                            };
                            let on = self.settings.panel(name).open;
                            let src = self.icons.panel(name);
                            if Self::icon_button(ui, &src, &format!("{title} ({key})"), true, on)
                                .clicked()
                            {
                                self.toggle_panel(name);
                            }
                        }
                        let on = self.settings.face_circles;
                        let words = "Circles around the face and eye in the Close-up (O)";
                        if Self::icon_button(ui, &self.icons.circles, words, true, on).clicked() {
                            self.settings.face_circles = !on;
                        }
                    });
                });
            });
    }

    /// Back to the photo being culled, after a look at another one.
    fn back_button(&mut self, ui: &mut Ui) {
        let Some(v) = &mut self.viewer else { return };
        let name = v.back().map(|p| p.name.clone());
        let words = RichText::new(BACK).strong();
        let button = if name.is_some() {
            let p = theme::current(ui.ctx());
            Button::new(words.color(theme::on_accent(&p)))
                .fill(p.accent)
                .min_size(Vec2::new(24.0 * UNIT, 0.0))
        } else {
            Button::new(words)
        };
        let tip = name.as_ref().map_or_else(
            || "After you click another photo, this takes you back".to_owned(),
            |n| {
                let key = shortcut_text(ui.ctx(), &GO_BACK);
                format!("Back to {n}, where you were culling ({key})")
            },
        );
        let r = ui.add_enabled(name.is_some(), button);
        if r.on_hover_text(&tip).on_disabled_hover_text(&tip).clicked() {
            v.go_back();
        }
    }

    /// The current photo's stars (click to set, click the same star to clear) and labels.
    pub(super) fn marks_row(ui: &mut Ui, viewer: &mut Viewer, palette: &theme::Palette) {
        let Some(marks) = viewer.current().map(|ph| viewer.cull.marks(ph)) else {
            return;
        };
        let mut edit = None;
        for n in 1..=5u8 {
            let lit = marks.rating >= n;
            let star = RichText::new(if lit { "★" } else { "☆" })
                .size(tokens::SIZE_TITLE)
                .color(if lit { tokens::SUGGEST } else { palette.text2 });
            let star_resp = ui
                .add(
                    egui::Label::new(star)
                        .sense(egui::Sense::click())
                        .selectable(false),
                )
                .on_hover_text(format!("{} ({n})", session::stars(n)));
            star_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("{n} {}", if n == 1 { "star" } else { "stars" }),
                )
            });
            if star_resp.clicked() {
                edit = Some(Edit::Rate(if marks.rating == n { 0 } else { n }));
            }
        }
        ui.add_space(UNIT / 2.0);
        for l in [Label::Red, Label::Yellow, Label::Green, Label::Blue] {
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::splat(2.0 * UNIT), egui::Sense::click());
            let colour = theme::label_colour(l);
            let on = marks.label == Some(l);
            let painter = ui.painter();
            if on {
                painter.circle_filled(rect.center(), 7.0, colour);
                painter.circle_stroke(rect.center(), 8.5, Stroke::new(1.5, palette.text));
            } else {
                painter.circle_stroke(rect.center(), 6.0, Stroke::new(2.0, colour));
            }
            let key = session::label_key(l).unwrap_or_default();
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    true,
                    on,
                    format!("{} label", l.as_str()),
                )
            });
            if resp
                .on_hover_text(format!("{} label ({key})", l.as_str()))
                .clicked()
            {
                edit = Some(Edit::Label(if on { None } else { Some(l) }));
            }
        }
        if let Some(e) = edit {
            viewer.mark(e, false);
        }
    }

    /// Filter chips with counts, and a menu for stars and labels.
    pub(super) fn filter_row(ui: &mut Ui, v: &mut Viewer, p: &theme::Palette, room: f32) {
        let c = v.counts();
        let mut set = None;
        // Too narrow for the chips: one menu button naming the filter and its count.
        if room < 56.0 * UNIT {
            let label = RichText::new(format!(
                "Show: {} {}",
                v.filter.name(),
                session::thousands(c.shown)
            ))
            .small()
            .color(if v.filter == Filter::All {
                p.text
            } else {
                p.accent
            });
            ui.menu_button(label, |ui| {
                for (f, n) in [
                    (Filter::All, Some(c.total)),
                    (Filter::Unmarked, Some(c.unmarked)),
                    (Filter::Picks, Some(c.picks)),
                    (Filter::Rejects, Some(c.rejects)),
                ]
                .into_iter()
                .chain((1..=5u8).map(|n| (Filter::RatingAtLeast(n), None)))
                .chain(Label::ALL.into_iter().map(|l| (Filter::Label(l), None)))
                {
                    let text = match n {
                        Some(n) => format!("{} {}", f.name(), session::thousands(n)),
                        None => f.name(),
                    };
                    if ui.selectable_label(v.filter == f, text).clicked() {
                        set = Some(f);
                        ui.close();
                    }
                }
            });
            if let Some(f) = set {
                v.set_filter(f);
            }
            return;
        }
        for (f, n) in [
            (Filter::All, c.total),
            (Filter::Unmarked, c.unmarked),
            (Filter::Picks, c.picks),
            (Filter::Rejects, c.rejects),
        ] {
            let on = v.filter == f;
            let text = RichText::new(format!("{} {}", f.name(), session::thousands(n)))
                .small()
                .color(if on { p.accent } else { p.text });
            if ui
                .add(
                    Button::new(text)
                        .selected(on)
                        .min_size(Vec2::new(0.0, 3.0 * UNIT)),
                )
                .on_hover_text(format!("Show {}", f.name().to_lowercase()))
                .clicked()
            {
                set = Some(f);
            }
        }
        let more = matches!(v.filter, Filter::RatingAtLeast(_) | Filter::Label(_));
        let title = if more {
            format!("{} {}", v.filter.name(), session::thousands(c.shown))
        } else {
            "Stars or label".to_owned()
        };
        // A menu button: its text is its accessible name.
        let label =
            RichText::new(format!("{title}…"))
                .small()
                .color(if more { p.accent } else { p.text });
        ui.menu_button(label, |ui| {
            for n in 1..=5u8 {
                let f = Filter::RatingAtLeast(n);
                if ui.selectable_label(v.filter == f, f.name()).clicked() {
                    set = Some(f);
                    ui.close();
                }
            }
            ui.separator();
            for l in Label::ALL {
                let f = Filter::Label(l);
                if ui.selectable_label(v.filter == f, f.name()).clicked() {
                    set = Some(f);
                    ui.close();
                }
            }
        });
        if let Some(f) = set {
            v.set_filter(f);
        }
    }

    /// A 32 × 32 icon button. Disabled buttons explain that a folder is needed; `on` shows a
    /// toggled or active state.
    pub(super) fn icon_button(
        ui: &mut Ui,
        src: &ImageSource<'static>,
        tip: &str,
        enabled: bool,
        on: bool,
    ) -> egui::Response {
        let p = theme::current(ui.ctx());
        let tint = if !enabled {
            p.text2.gamma_multiply(0.6)
        } else if on {
            p.accent
        } else {
            p.text
        };
        let img = Image::new(src.clone())
            .fit_to_exact_size(Vec2::splat(2.5 * UNIT))
            .tint(tint);
        let button = Button::image(img)
            .frame(enabled)
            .min_size(Vec2::splat(4.0 * UNIT));
        let button = if enabled && !on {
            button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
        } else if on {
            button
                .fill(p.accent.gamma_multiply(0.15))
                .stroke(Stroke::NONE)
        } else {
            button
        };
        ui.add_enabled(enabled, button)
            .on_hover_text(tip)
            .on_disabled_hover_text(format!("{tip}: open a folder first"))
    }
}

/// Windows narrower than this have a tighter toolbar.
const TIGHT: f32 = 1600.0;

/// A menu entry with its keyboard shortcut shown on the right.
pub(super) fn menu_item<'a>(
    ctx: &egui::Context,
    label: &'a str,
    shortcut: Option<&KeyboardShortcut>,
) -> Button<'a> {
    let b = Button::new(label);
    match shortcut {
        Some(s) => b.shortcut_text(shortcut_text(ctx, s)),
        None => b,
    }
}
