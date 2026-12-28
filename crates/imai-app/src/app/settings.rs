// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Settings window.

use egui::{RichText, Vec2};

use super::{ImaiApp, MotionPref, SETTINGS_TITLE, ai, floating, learning, score, section};
use crate::library::StandaloneJpegs;
use crate::session::SaveMode;
use crate::settings::ThemeSetting;
use crate::theme::{self, UNIT};

impl ImaiApp {
    #[allow(clippy::too_many_lines)] // one form
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let anchor = self.beside(ctx, SETTINGS_TITLE);
        let icon = self.icons.settings.clone();
        let mut s = self.settings.clone();
        let mut motion = self.motion_pref;
        let mut reset_panels = false;
        let mut choose_home = false;
        let mut show_keys = false;
        let used = self.viewer.as_ref().map(|_| ());
        self.show_settings = floating(ctx, SETTINGS_TITLE, &icon, anchor, |ui| {
            // Taller than a small window: the sections scroll.
            let max_h = (ui.ctx().content_rect().height() - 14.0 * UNIT).max(20.0 * UNIT);
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .show(ui, |ui| {
                    section(ui, &p, "Appearance");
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
                                    ui.selectable_value(&mut motion, pref, label);
                                }
                            });
                            ui.end_row();
                        });
                    section(ui, &p, "Keyboard");
                    ui.horizontal(|ui| {
                        show_keys = ui.button("Keyboard shortcuts…").clicked();
                        ui.checkbox(&mut s.keys_at_start, super::shortcuts::AT_START);
                    });
                    section(ui, &p, "Photos");
                    egui::Grid::new("settings-photos")
                        .num_columns(2)
                        .spacing(Vec2::new(3.0 * UNIT, UNIT))
                        .show(ui, |ui| {
                            ui.label("Standalone JPEGs");
                            ui.horizontal(|ui| {
                                for v in [
                                    StandaloneJpegs::All,
                                    StandaloneJpegs::PreCaptureOnly,
                                    StandaloneJpegs::Off,
                                ] {
                                    ui.selectable_value(&mut s.standalone_jpegs, v, v.label());
                                }
                            });
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(
                                &mut s.recursive,
                                "Include subfolders when opening a folder",
                            );
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(
                                &mut s.auto_advance,
                                "Move to the next photo after a decision",
                            );
                            ui.end_row();
                        });
                    section(ui, &p, "Saving");
                    ui.checkbox(
                        &mut s.finish_by_itself,
                        "When every photo is decided: save, then offer to sort",
                    );
                    ui.horizontal(|ui| {
                        ui.label("Keepers folder");
                        let home = s.keepers_home.as_deref().unwrap_or("not chosen yet");
                        if ui.button("Change…").clicked() {
                            choose_home = true;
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
                                    .on_hover_text(
                                        "Each pick is copied and verified as soon as you press P",
                                    );
                                ui.selectable_value(
                                    &mut s.save_mode,
                                    SaveMode::Batch,
                                    "When I save",
                                )
                                .on_hover_text(
                                    "Marks are recorded; copies are made with Save keepers",
                                );
                            });
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(
                                &mut s.copy_rejects,
                                "Copy rejects too, into a Rejects folder",
                            );
                            ui.end_row();
                        });
                    ui.label(
                RichText::new(
                    "Picks go to Picks/ in the output folder, with XMP sidecars holding the \
                     rating and label. Changing a decision moves Imai's copy; the card is never \
                     changed.",
                )
                .small()
                .color(p.text2),
            );
                    section(ui, &p, "Image editors");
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
                    self.ai_settings.ui(ui, &mut s.ai, &self.keys);
                    self.ai_backup_settings
                        .backup_ui(ui, &mut s.ai_backup, &self.keys);
                    self.learning_settings
                        .culling(ui, &mut s.learn_culling, &mut self.tastes);
                    self.learning_settings
                        .ui(ui, &mut s.learn, &mut self.learning);
                    section(ui, &p, "Bursts and suggestions");
                    ui.horizontal(|ui| {
                        ui.label("Cull");
                        for (by, name, about) in super::groups::WAYS {
                            let now = s.cull_by.unwrap_or(crate::settings::CullBy::All);
                            if ui.radio(now == by, name).on_hover_text(about).clicked() {
                                s.cull_by = Some(by);
                            }
                        }
                    });
                    ui.checkbox(&mut s.mouse_cull, super::mouse::WORDS)
                        .on_hover_text(super::mouse::ABOUT);
                    ui.horizontal(|ui| {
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
                    score::settings(ui, &p, &mut s);
                    section(ui, &p, "Focus peaking");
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
                    section(ui, &p, "Speed and memory");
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
                                            crate::settings::CACHE_MB.0
                                                ..=crate::settings::CACHE_MB.1,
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
                    if used.is_some() || s.cache_mb == 0 {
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
                    section(ui, &p, "Panels");
                    ui.label(
                RichText::new(
                    "Histogram, Info and Close-up sit in the right-hand panel, beside the photo.",
                )
                .small()
                .color(p.text2),
            );
                    if ui.button("Show all panels").clicked() {
                        reset_panels = true;
                    }
                    ui.add_space(UNIT);
                    ui.label(
                        RichText::new("Settings are saved as you change them.")
                            .small()
                            .color(p.text2),
                    );
                });
        });
        if !self.show_settings {
            // A key typed and not saved is not kept.
            self.ai_settings = ai::AiSettings::default();
            self.learning_settings = learning::LearningSettings::default();
        }
        if choose_home {
            self.choose(crate::picker::Purpose::Home);
        }
        if show_keys {
            self.show_cheatsheet = true;
        }
        if reset_panels {
            s.panels.clear();
        }
        if s.theme != self.settings.theme {
            self.set_theme(ctx, s.theme);
        }
        if motion != self.motion_pref {
            self.set_motion(ctx, motion);
        }
        if let Some(v) = &mut self.viewer {
            // Also while photos are still being read: the setting is applied again, with
            // the pre-capture flags, once they all are.
            if s.standalone_jpegs != self.settings.standalone_jpegs {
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
            if s.editors != self.settings.editors {
                let all = v.all_photos();
                v.cull.set_sidecars(s.sidecars(), &all);
            }
        }
        self.settings = s;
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
