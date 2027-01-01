// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Settings: a page over the whole window, in as many columns as fit, with a bar below it to save
//! them, take the changes back, or return to the photos.

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::{Align, Button, Frame, Image, Layout, RichText, Ui, Vec2};

use super::widgets::{close_button, dialog, go_button};
use super::{ImaiApp, MotionPref, PANELS, ai, grid, learning, score, section};
use crate::library::StandaloneJpegs;
use crate::session::SaveMode;
use crate::settings::{Files, Settings, ThemeSetting};
use crate::theme::{self, Palette, UNIT, tokens};

/// What was pressed on the page, done after it is drawn.
#[allow(clippy::struct_excessive_bools)] // one for each button
struct Acts {
    motion: MotionPref,
    all_panels: bool,
    choose_home: bool,
    show_keys: bool,
    burst_choice: bool,
    updates: bool,
}

/// The groups of settings, each in a box of its own.
#[derive(Clone, Copy)]
enum Group {
    Look,
    Photos,
    Saving,
    Culling,
    Quality,
    Speed,
    Panels,
    Editors,
    Ai,
    Learning,
}

/// A column's narrowest, so that every row fits in it.
const COLUMN: f32 = 50.0 * UNIT;

/// The groups in `n` columns, about equally long.
fn columns(n: usize) -> Vec<Vec<Group>> {
    use Group::{Ai, Culling, Editors, Learning, Look, Panels, Photos, Quality, Saving, Speed};
    match n {
        1 => vec![vec![
            Look, Photos, Saving, Culling, Quality, Speed, Panels, Editors, Ai, Learning,
        ]],
        2 => vec![
            vec![Look, Photos, Saving, Editors, Panels, Speed],
            vec![Culling, Quality, Ai, Learning],
        ],
        _ => vec![
            vec![Look, Photos, Saving, Panels],
            vec![Culling, Quality, Speed],
            vec![Editors, Ai, Learning],
        ],
    }
}

impl ImaiApp {
    /// Opens Settings. What the windows of the start ask is all there, so they go; those not
    /// answered come again with the next start.
    pub(super) fn open_settings(&mut self) {
        self.hide_start();
        self.show_settings = true;
    }

    /// The Settings page. Changes work at once, so their effect can be seen; the bar below
    /// writes them down, or takes them back.
    pub(super) fn settings_page(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let before = self
            .settings_before
            .get_or_insert_with(|| (self.settings.clone(), self.motion_pref))
            .clone();
        let mut s = self.settings.clone();
        let mut acts = Acts {
            motion: self.motion_pref,
            all_panels: false,
            choose_home: false,
            show_keys: false,
            burst_choice: false,
            updates: false,
        };
        self.settings_header(ui, &p);
        self.settings_bar(ui, &p, &mut s, &mut acts, &before);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.bg)
                    .inner_margin(Margin::symmetric(grid(2), 0)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(UNIT);
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        // a few columns
                        let n = ((ui.available_width() / COLUMN) as usize).clamp(1, 3);
                        ui.columns(n, |cols| {
                            for (ui, groups) in cols.iter_mut().zip(columns(n)) {
                                for g in groups {
                                    self.settings_box(ui, &p, g, &mut s, &mut acts);
                                    ui.add_space(UNIT);
                                }
                            }
                        });
                    });
            });
        self.settings_saved_window(ctx, &p);
        if acts.choose_home {
            self.choose(crate::picker::Purpose::Home);
        }
        if acts.show_keys {
            self.show_cheatsheet = true;
        }
        if acts.updates {
            self.look_for_updates();
        }
        if acts.burst_choice {
            self.open_burst_choice();
        }
        if acts.all_panels {
            s.show_all_panels();
            self.show_toolbar = true;
            self.show_status_bar = true;
            self.panels_shown = true;
        }
        self.apply_settings(ctx, s, acts.motion);
        if !self.show_settings {
            self.leave_settings();
        }
    }

    /// Settings are closed, however that came about.
    pub(super) fn leave_settings(&mut self) {
        // What could not be asked for want of a key can be asked now.
        if let Some(v) = &mut self.viewer {
            v.names.ask_problem = None;
            if !v.names.is_running() {
                v.names.problem = None;
            }
        }
        // A key typed and not saved is not kept.
        self.ai_settings = ai::AiSettings::default();
        self.ai_backup_settings = ai::AiSettings::default();
        self.learning_settings = learning::LearningSettings::default();
        self.settings_before = None;
        self.settings_ask = false;
        self.panels_shown = false;
    }

    fn settings_header(&mut self, ui: &mut Ui, p: &Palette) {
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), 0));
        egui::Panel::top("settings-header")
            .frame(frame)
            .exact_size(5.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add(
                        Image::new(self.icons.settings.clone())
                            .fit_to_exact_size(Vec2::splat(2.0 * UNIT))
                            .tint(p.text2),
                    );
                    ui.label(RichText::new("Settings").font(theme::semibold(tokens::SIZE_BODY)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_button(ui, p)
                            .on_hover_text("Back to the photos (Esc)")
                            .clicked()
                        {
                            self.show_settings = false;
                        }
                    });
                });
            });
    }

    /// Save settings, Undo changes, Back to Imai.
    fn settings_bar(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        s: &mut Settings,
        acts: &mut Acts,
        before: &(Settings, MotionPref),
    ) {
        let changed = *s != before.0 || self.motion_pref != before.1;
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), 0));
        egui::Panel::bottom("settings-bar")
            .frame(frame)
            .exact_size(7.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(if changed {
                            "Your changes are in use already."
                        } else {
                            "Nothing changed yet."
                        })
                        .small()
                        .color(p.text2),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let save =
                            Button::new(RichText::new("Save settings").color(theme::on_accent(p)))
                                .fill(p.accent)
                                .stroke(Stroke::NONE);
                        if ui.add(save).on_hover_text("Ctrl+S").clicked() {
                            self.save_settings_now();
                        }
                        if ui
                            .add_enabled(changed, Button::new("Undo changes"))
                            .on_hover_text("Back to how the settings were when you came here")
                            .clicked()
                        {
                            s.clone_from(&before.0);
                            acts.motion = before.1;
                            self.panels_shown = false;
                        }
                    });
                });
            });
    }

    /// Writes the settings down now and asks whether to go back to the photos.
    pub(super) fn save_settings_now(&mut self) {
        self.store
            .save(None, crate::settings::FILE, self.settings.to_json());
        self.settings_saved = self.settings.clone();
        self.settings_before = None;
        self.settings_ask = true;
    }

    fn settings_saved_window(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.settings_ask {
            return;
        }
        let icon = self.icons.settings.clone();
        let (mut back, mut stay) = (false, false);
        let open = dialog(ctx, "Settings saved", &icon, |ui| {
            ui.label("Close Settings and go back to Imai?");
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                back = ui.add(go_button(p, "Close Settings")).clicked();
                stay = ui.button("Stay here").clicked();
            });
            // Enter answers yes, unless a button is reached with Tab.
            if ui.ctx().memory(|m| m.focused().is_none()) {
                back |= ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            }
        });
        if back {
            self.show_settings = false;
        }
        self.settings_ask = open && !back && !stay;
    }

    fn settings_box(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        group: Group,
        s: &mut Settings,
        acts: &mut Acts,
    ) {
        Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(tokens::HAIRLINE, p.border))
            .corner_radius(CornerRadius::same(tokens::RADIUS))
            .inner_margin(Margin::same(grid(1)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = UNIT * 0.75;
                match group {
                    Group::Look => {
                        Self::look_settings(ui, p, s, acts);
                        acts.updates = Self::update_settings(ui, p, s);
                    }
                    Group::Photos => Self::photo_settings(ui, p, s),
                    Group::Saving => Self::saving_settings(ui, p, s, acts),
                    Group::Culling => Self::culling_settings(ui, p, s, acts),
                    Group::Quality => {
                        score::settings(ui, p, s);
                        Self::peaking_settings(ui, p, s);
                    }
                    Group::Speed => self.speed_settings(ui, p, s),
                    Group::Panels => self.panel_settings(ui, p, s, acts),
                    Group::Editors => Self::editor_settings(ui, p, s),
                    Group::Ai => {
                        self.ai_settings.ui(ui, &mut s.ai, &self.keys);
                        self.ai_backup_settings
                            .backup_ui(ui, &mut s.ai_backup, &self.keys);
                    }
                    Group::Learning => {
                        self.learning_settings
                            .culling(ui, &mut s.learn_culling, &mut self.tastes);
                        self.learning_settings.faces(ui, &mut self.shown);
                        self.learning_settings
                            .ui(ui, &mut s.learn, &mut self.learning);
                    }
                }
            });
    }

    fn look_settings(ui: &mut Ui, p: &Palette, s: &mut Settings, acts: &mut Acts) {
        section(ui, p, "Appearance");
        egui::Grid::new("settings-appearance")
            .num_columns(2)
            .spacing(Vec2::new(3.0 * UNIT, UNIT))
            .show(ui, |ui| {
                ui.label("Theme");
                ui.horizontal(|ui| {
                    for (pref, label) in THEMES {
                        ui.selectable_value(&mut s.theme, pref, label);
                    }
                });
                ui.end_row();
                ui.label("Motion");
                ui.horizontal(|ui| {
                    for (pref, label) in MOTIONS {
                        ui.selectable_value(&mut acts.motion, pref, label);
                    }
                });
                ui.end_row();
            });
        section(ui, p, "Keyboard");
        ui.horizontal_wrapped(|ui| {
            acts.show_keys = ui.button("Keyboard shortcuts…").clicked();
            ui.checkbox(&mut s.keys_at_start, super::shortcuts::AT_START);
        });
    }

    fn photo_settings(ui: &mut Ui, p: &Palette, s: &mut Settings) {
        section(ui, p, "Photos");
        let mut files = s.files();
        for (f, name, about) in super::start::FILES {
            ui.radio_value(&mut files, f, name).on_hover_text(about);
        }
        s.set_files(files);
        if files != Files::Jpeg {
            ui.label("Photos that exist only as JPEG").on_hover_text(
            "Imai culls RAW files. A Z 8 saves pre-capture frames as JPEG only, so these are kept.",
        );
            ui.horizontal(|ui| {
                for v in [
                    StandaloneJpegs::All,
                    StandaloneJpegs::PreCaptureOnly,
                    StandaloneJpegs::Off,
                ] {
                    ui.selectable_value(&mut s.standalone_jpegs, v, v.label());
                }
            });
        }
        ui.checkbox(&mut s.recursive, "Include subfolders when opening a folder");
        ui.checkbox(
            &mut s.auto_advance,
            "Move to the next photo after a decision",
        );
    }

    fn saving_settings(ui: &mut Ui, p: &Palette, s: &mut Settings, acts: &mut Acts) {
        section(ui, p, "Saving");
        ui.checkbox(
            &mut s.finish_by_itself,
            "When every photo is decided: save, then offer to sort",
        );
        ui.horizontal(|ui| {
            ui.label("Keepers folder");
            let home = s.keepers_home.as_deref().unwrap_or("not chosen yet");
            if ui.button("Change…").clicked() {
                acts.choose_home = true;
            }
            ui.add(egui::Label::new(RichText::new(home).small()).truncate());
        });
        egui::Grid::new("settings-saving")
            .num_columns(2)
            .spacing(Vec2::new(3.0 * UNIT, UNIT))
            .show(ui, |ui| {
                ui.label("Copy keepers");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut s.save_mode, SaveMode::Live, "As I cull")
                        .on_hover_text("Each pick is copied and verified as soon as you press P");
                    ui.selectable_value(&mut s.save_mode, SaveMode::Batch, "When I save")
                        .on_hover_text("Marks are recorded; copies are made with Save keepers");
                });
                ui.end_row();
            });
        ui.checkbox(
            &mut s.copy_rejects,
            "Copy rejects too, into a Rejects folder",
        );
        ui.label(
            RichText::new(
                "Picks go to Picks/ in the output folder, with XMP sidecars holding the \
                     rating and label. Changing a decision moves Imai's copy; the card is never \
                     changed.",
            )
            .small()
            .color(p.text2),
        );
    }

    fn editor_settings(ui: &mut Ui, p: &Palette, s: &mut Settings) {
        section(ui, p, "Image editors");
        ui.label(
            RichText::new(
                "Which editors do you open the picks in? Sidecars are written so each reads \
                     the stars and labels.",
            )
            .small()
            .color(p.text2),
        );
        egui::Grid::new("settings-editors")
            .num_columns(2)
            .spacing(Vec2::new(3.0 * UNIT, UNIT / 2.0))
            .show(ui, |ui| {
                for (i, e) in crate::settings::Editor::ALL.into_iter().enumerate() {
                    let mut on = s.editors.contains(&e);
                    if ui.checkbox(&mut on, e.name()).changed() {
                        if on {
                            s.editors.push(e);
                        } else {
                            s.editors.retain(|x| *x != e);
                        }
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        let sc = s.sidecars();
        let mut names = Vec::new();
        if sc.stem {
            names.push("DSC_0001.xmp");
        }
        if sc.with_extension {
            names.push("DSC_0001.NEF.xmp");
        }
        ui.label(
            RichText::new(format!("Writes {}", names.join(" and ")))
                .small()
                .color(p.text2),
        );
    }

    fn culling_settings(ui: &mut Ui, p: &Palette, s: &mut Settings, acts: &mut Acts) {
        section(ui, p, "Bursts and suggestions");
        ui.horizontal_wrapped(|ui| {
            ui.label("Cull");
            for (by, name, about) in super::groups::WAYS {
                let now = s.cull_by.unwrap_or(crate::settings::CullBy::All);
                if ui.radio(now == by, name).on_hover_text(about).clicked() {
                    s.cull_by = Some(by);
                }
            }
        });
        ui.label("At a burst, show");
        acts.burst_choice = Self::burst_view_list(ui, &mut s.burst_view);
        let mut suggest = s.suggest_keepers == Some(true);
        if ui
            .checkbox(&mut suggest, super::start::SUGGEST)
            .on_hover_text(super::start::SUGGEST_ABOUT)
            .changed()
        {
            s.suggest_keepers = Some(suggest);
        }
        ui.checkbox(&mut s.mouse_cull, super::mouse::WORDS)
            .on_hover_text(super::mouse::ABOUT);
        ui.horizontal_wrapped(|ui| {
            ui.label("Frames up to");
            ui.add(
                egui::DragValue::new(&mut s.burst_gap)
                    .range(imai_vision::bursts::BURST_GAP_RANGE)
                    .speed(0.05)
                    .fixed_decimals(2)
                    .suffix(" s"),
            );
            ui.label("apart are one burst");
        });
        ui.label(
            RichText::new(
                "A burst splits into moments where you paused or the focus point jumped \
                     across the frame.",
            )
            .small()
            .color(p.text2),
        );
        ui.checkbox(
            &mut s.space_peek,
            "Hold Space to peek at 100 % (Space is then not “next photo”)",
        );
        ui.checkbox(
            &mut s.first_pass,
            "First pass: mark each moment's best frame in focus, and soft frames",
        );
        ui.add_enabled(
            s.first_pass,
            egui::Checkbox::new(
                &mut s.first_pass_rejects,
                "Put soft frames at the end of the filmstrip as suggested rejects",
            ),
        );
        ui.label(
            RichText::new(
                "Suggested rejects are not copied until you confirm them (Ctrl+Shift+A).",
            )
            .small()
            .color(p.text2),
        );
    }

    fn peaking_settings(ui: &mut Ui, p: &Palette, s: &mut Settings) {
        section(ui, p, "Focus peaking");
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Colour")
                .selected_text(s.peaking_colour.name())
                .show_ui(ui, |ui| {
                    for c in crate::settings::PeakingColour::ALL {
                        ui.selectable_value(&mut s.peaking_colour, c, c.name());
                    }
                });
            egui::ComboBox::from_label("Sensitivity")
                .selected_text(s.peaking_sensitivity.name())
                .show_ui(ui, |ui| {
                    for c in imai_vision::overlay::Sensitivity::ALL {
                        ui.selectable_value(&mut s.peaking_sensitivity, c, c.name());
                    }
                });
        });
    }

    fn speed_settings(&self, ui: &mut Ui, p: &Palette, s: &mut Settings) {
        section(ui, p, "Speed and memory");
        egui::Grid::new("settings-cache")
            .num_columns(2)
            .spacing(Vec2::new(3.0 * UNIT, UNIT))
            .show(ui, |ui| {
                let cache_label = ui.label("Image cache");
                ui.horizontal(|ui| {
                    let mut auto = s.cache_mb == 0;
                    if ui.checkbox(&mut auto, "Automatic").changed() {
                        s.cache_mb = if auto { 0 } else { 1024 };
                    }
                    if !auto {
                        ui.add(
                            egui::Slider::new(
                                &mut s.cache_mb,
                                crate::settings::CACHE_MB.0..=crate::settings::CACHE_MB.1,
                            )
                            .suffix(" MB")
                            .logarithmic(true),
                        )
                        .labelled_by(cache_label.id);
                    }
                });
                ui.end_row();
                let ahead_label = ui.label("Read ahead");
                ui.add(
                    egui::Slider::new(
                        &mut s.read_ahead,
                        crate::settings::READ_AHEAD.0..=crate::settings::READ_AHEAD.1,
                    )
                    .suffix(" photos"),
                )
                .labelled_by(ahead_label.id);
                ui.end_row();
            });
        if self.viewer.is_some() || s.cache_mb == 0 {
            let mb = s.cache_bytes(self.available_memory) >> 20;
            ui.label(
                RichText::new(format!(
                    "{mb} MB in use for decoded photos at most. Read ahead decodes the next \
                         photos (and keeps the previous one) so moving on is instant."
                ))
                .small()
                .color(p.text2),
            );
        }
    }

    fn panel_settings(&self, ui: &mut Ui, p: &Palette, s: &mut Settings, acts: &mut Acts) {
        section(ui, p, "Panels");
        ui.label(
            RichText::new(
                "Histogram, Info and Close-up sit in the right-hand panel, beside the photo. Drag \
                 an edge to resize them.",
            )
            .small()
            .color(p.text2),
        );
        ui.horizontal_wrapped(|ui| {
            for (name, title) in PANELS {
                let mut state = s.panel(name);
                if ui.checkbox(&mut state.open, title).changed() {
                    s.panels.insert(name.to_owned(), state);
                }
            }
            ui.checkbox(&mut s.show_filmstrip, "Filmstrip");
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Show all panels").clicked() {
                acts.all_panels = true;
            }
            if self.panels_shown {
                ui.label(
                    RichText::new("All open, at their usual sizes.")
                        .small()
                        .color(p.text2),
                );
            }
        });
    }

    /// Takes the settings into use where they are not simply read.
    pub(super) fn apply_settings(&mut self, ctx: &egui::Context, s: Settings, motion: MotionPref) {
        if s.theme != self.settings.theme {
            self.set_theme(ctx, s.theme);
        }
        if motion != self.motion_pref {
            self.set_motion(ctx, motion);
        }
        let mut again = self
            .opening
            .as_ref()
            .filter(|_| s.files() != self.settings.files())
            .map(|o| (o.root.clone(), o.from_card));
        if let Some(v) = &mut self.viewer {
            // Also while photos are still being read: the setting is applied again, with
            // the pre-capture flags, once they all are.
            let only = |s: &Settings| s.files() == Files::Jpeg;
            if only(&s) != only(&self.settings) {
                // Other files are the photos now: the folder is opened anew.
                again = Some((v.lib.root.clone(), v.from_card));
            } else if s.standalone_jpegs != self.settings.standalone_jpegs {
                v.set_standalone(s.standalone_jpegs);
            }
            if s.cache_mb != self.settings.cache_mb {
                v.set_cache_bytes(s.cache_bytes(self.available_memory));
            }
            v.read_ahead = usize::from(s.read_ahead);
            if s.save_mode != self.settings.save_mode
                || s.copy_rejects != self.settings.copy_rejects
            {
                let all = v.all_photos();
                v.cull.set_mode(s.save_mode, s.copy_rejects, &all);
            }
            if s.copy_jpegs != self.settings.copy_jpegs {
                let all = v.all_photos();
                v.cull.set_copy_jpegs(s.copy_jpegs, &all);
            }
            if s.editors != self.settings.editors {
                let all = v.all_photos();
                v.cull.set_sidecars(s.sidecars(), &all);
            }
        }
        self.settings = s;
        if let Some((root, from_card)) = again {
            let page = self.show_settings;
            self.open_again(root, from_card);
            self.show_settings = page;
        }
    }
}

pub(super) const THEMES: [(ThemeSetting, &str); 3] = [
    (ThemeSetting::System, "Follow system"),
    (ThemeSetting::Dark, "Dark"),
    (ThemeSetting::Light, "Light"),
];

pub(super) const MOTIONS: [(MotionPref, &str); 3] = [
    (MotionPref::System, "Follow system"),
    (MotionPref::Reduce, "Reduce"),
    (MotionPref::Full, "Full"),
];
