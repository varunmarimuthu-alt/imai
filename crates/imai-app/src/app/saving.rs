// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Choosing folders, saving keepers, and what a save did.

use std::path::{Path, PathBuf};

use egui::epaint::Stroke;
use egui::{Align, Align2, Button, Key, Layout, Modifiers, RichText, Vec2};

use super::{ImaiApp, close_button, floating, repaint_fn, section};
use crate::picker::{Picker, Purpose};
use crate::theme::{self, UNIT, tokens};

impl ImaiApp {
    pub(super) fn choose(&mut self, purpose: Purpose) {
        let start = match purpose {
            Purpose::Save => self.settings.last_output.clone(),
            Purpose::Home => self.settings.keepers_home.clone(),
            Purpose::Open | Purpose::Card => self.settings.last_input.clone(),
            // Where the sorted keepers are, most likely.
            Purpose::Library => {
                let s = &self.settings;
                let home = s.keepers_home.as_ref().or(s.last_output.as_ref());
                s.library.last().or(home).cloned()
            }
            Purpose::Import(t) => self
                .import
                .as_ref()
                .and_then(|w| w.start_for(t))
                .map(|p| p.to_string_lossy().into_owned()),
        }
        .map(PathBuf::from);
        self.show_cheatsheet = false; // it would lie over the folders
        self.picker = Some(Picker::new(purpose, start, self.settings.recursive));
    }

    /// Ctrl+S: makes the output folder match the marks now and goes on to the end of the cull
    /// (`finish`), or only saves, with a summary, if that has been or is turned off.
    pub(super) fn start_save_dialog(&mut self) {
        let Some(v) = &mut self.viewer else {
            "Open a folder first.".clone_into(&mut self.status);
            return;
        };
        if self.summary.is_some() || v.cull.save_progress().is_some() {
            return;
        }
        if self.settings.finish_by_itself {
            if self.finish.step.is_none() {
                self.finish.ran |= v.decided().1 >= v.len();
                self.begin_finish();
            }
            return;
        }
        if v.cull.output().is_none() {
            self.choose(Purpose::Save);
            return;
        }
        let all = v.all_photos();
        let card = v.removable;
        tracing::info!(op = "save_keepers", "saving to the output folder");
        v.cull.save_all(&all, card);
    }

    /// Opens `output` as the folder's output: its session is resumed, and every mark made so
    /// far is copied there (in live mode).
    pub fn start_save(&mut self, ctx: &egui::Context, output: &Path) {
        // The output chooser, if open, has been answered.
        if self
            .picker
            .as_ref()
            .is_some_and(|p| matches!(p.purpose, Purpose::Save | Purpose::Home))
        {
            self.picker = None;
        }
        let repaint = repaint_fn(ctx);
        let Some(v) = &mut self.viewer else { return };
        let root = v.lib.root.clone();
        match v.cull.attach(&root, output, false, repaint) {
            Ok(()) => {
                self.settings.last_output = Some(output.to_string_lossy().into_owned());
                // The status bar names the output folder from now on.
                self.status.clear();
                self.save_session(true);
            }
            Err(e) => {
                self.status = format!("{} cannot be used: {e}", output.display());
            }
        }
    }

    /// Imai's folder chooser.
    #[allow(clippy::too_many_lines)] // one window's layout, top to bottom
    pub(super) fn picker_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<(PathBuf, bool)> = None;
        egui::Window::new(picker.purpose.title())
            .id(egui::Id::unique("picker"))
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .resizable(false)
            .collapsible(false)
            .fixed_size(Vec2::new(72.0 * UNIT, 54.0 * UNIT))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(picker.purpose.title())
                            .font(theme::semibold(tokens::SIZE_BODY)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_button(ui, &p).on_hover_text("Close (Esc)").clicked() {
                            open = false;
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Up")
                        .on_hover_text("Parent folder (Backspace)")
                        .clicked()
                    {
                        picker.up();
                    }
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut picker.typed)
                            .desired_width(f32::INFINITY)
                            .hint_text("Type a folder path and press Enter"),
                    );
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        let path = PathBuf::from(picker.typed.trim());
                        picker.go(path);
                    }
                });
                ui.add_space(UNIT / 2.0);
                ui.horizontal_top(|ui| {
                    // Places.
                    ui.vertical(|ui| {
                        ui.set_width(20.0 * UNIT);
                        ui.label(RichText::new("Places").small().color(p.text2));
                        let places = picker.places.clone();
                        for place in places {
                            let label = if place.removable {
                                format!("Card: {}", place.label)
                            } else {
                                place.label.clone()
                            };
                            let item = egui::Button::selectable(picker.dir == place.path, label)
                                .truncate();
                            if ui
                                .add(item)
                                .on_hover_text(place.path.display().to_string())
                                .clicked()
                            {
                                picker.go(place.path);
                            }
                        }
                    });
                    ui.separator();
                    // Subfolders.
                    ui.vertical(|ui| {
                        let (subdirs, photos, error) = picker.listing.as_ref().map_or_else(
                            || (Vec::new(), 0, None),
                            |l| (l.subdirs.clone(), l.photos, l.error.clone()),
                        );
                        if let Some(e) = error {
                            ui.label(RichText::new(e).color(tokens::REJECT));
                        } else if picker.listing.is_none() {
                            ui.label(RichText::new("Listing…").color(p.text2));
                        }
                        egui::ScrollArea::vertical()
                            .max_height(34.0 * UNIT)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (i, d) in subdirs.iter().enumerate() {
                                    let r = ui.selectable_label(picker.selected == i, d);
                                    if r.clicked() {
                                        picker.selected = i;
                                    }
                                    if r.double_clicked() {
                                        picker.selected = i;
                                        picker.enter_selected();
                                    }
                                }
                            });
                        ui.label(
                            RichText::new(format!(
                                "{photos} {} directly in this folder",
                                if photos == 1 { "photo" } else { "photos" }
                            ))
                            .small()
                            .color(p.text2),
                        );
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if picker.purpose == Purpose::Home {
                        ui.label(
                            RichText::new(
                                "Asked once. Every shoot gets a folder of its own in here.",
                            )
                            .small()
                            .color(p.text2),
                        );
                    } else if picker.purpose == Purpose::Library {
                        ui.label(
                            RichText::new("Its subfolders are searched too.")
                                .small()
                                .color(p.text2),
                        );
                    } else if picker.purpose != Purpose::Save {
                        ui.checkbox(&mut picker.recursive, "Include subfolders");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let go = Button::new(
                            RichText::new(picker.purpose.action()).color(theme::on_accent(&p)),
                        )
                        .fill(p.accent)
                        .stroke(Stroke::NONE);
                        if ui.add(go).clicked() {
                            chosen = Some((picker.dir.clone(), picker.recursive));
                        }
                        if ui.button("Cancel").clicked() {
                            open = false;
                        }
                    });
                });
                // Keyboard: arrows move, Enter opens the selected folder, Backspace goes up.
                if !ui.ctx().egui_wants_keyboard_input() {
                    let n = picker.listing.as_ref().map_or(0, |l| l.subdirs.len());
                    ui.input_mut(|i| {
                        if i.consume_key(Modifiers::NONE, Key::ArrowDown) && n > 0 {
                            picker.selected = (picker.selected + 1).min(n - 1);
                        }
                        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                            picker.selected = picker.selected.saturating_sub(1);
                        }
                        if i.consume_key(Modifiers::NONE, Key::Backspace) {
                            picker.up();
                        }
                        if i.consume_key(Modifiers::NONE, Key::Enter) && n > 0 {
                            picker.enter_selected();
                        }
                        if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                            chosen = Some((picker.dir.clone(), picker.recursive));
                        }
                    });
                }
            });
        let purpose = picker.purpose;
        if !open {
            self.picker = None;
        }
        if let Some((dir, recursive)) = chosen {
            self.picker = None;
            match purpose {
                Purpose::Open | Purpose::Card => {
                    self.settings.recursive = recursive;
                    self.open_path(dir);
                }
                Purpose::Save => self.start_save(ctx, &dir),
                Purpose::Home => self.set_keepers_home(&dir),
                Purpose::Library => self.add_to_library(ctx, &dir),
                Purpose::Import(target) => {
                    if let Some(w) = &mut self.import {
                        w.set_folder(target, dir);
                    }
                }
            }
        }
    }

    /// The save summary (addendum B.8): what is safe and what is only on the card.
    pub(super) fn summary_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(summary) = self.summary.clone() else {
            return;
        };
        let icon = self.icons.pick.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Saved", &icon, anchor, |ui| {
            ui.set_max_width(56.0 * UNIT);
            ui.label(summary.headline());
            if summary.removed > 0 || summary.xmp > 0 {
                ui.label(
                    RichText::new(format!(
                        "{} XMP {} written; {} earlier {} removed (photos moved or unmarked).",
                        summary.xmp,
                        if summary.xmp == 1 {
                            "sidecar"
                        } else {
                            "sidecars"
                        },
                        summary.removed,
                        if summary.removed == 1 {
                            "copy"
                        } else {
                            "copies"
                        },
                    ))
                    .small()
                    .color(p.text2),
                );
            }
            if !summary.cache_verified.is_empty() {
                section(ui, &p, "Verified from the cache, not the drive");
                for f in &summary.cache_verified {
                    ui.label(RichText::new(f).small());
                }
            }
            if !summary.failed.is_empty() {
                section(ui, &p, "Not saved");
                for (f, why) in &summary.failed {
                    ui.label(
                        RichText::new(format!("{f}: {why}"))
                            .small()
                            .color(tokens::REJECT),
                    );
                }
            }
            if !summary.left.is_empty() {
                section(ui, &p, "Left as they were");
                for (f, why) in &summary.left {
                    ui.label(RichText::new(format!("{f}: {why}")).small());
                }
            }
            ui.add_space(UNIT);
            ui.label(
                RichText::new(
                    "Each copy was read back and compared with the original before it was \
                     named. The list is in imai-checksums.csv in the output folder.",
                )
                .small()
                .color(p.text2),
            );
        });
        if !open {
            self.close_summary();
        }
    }

    /// Ctrl+E: opens the output folder in the system's file manager (on a worker: starting a
    /// program can take a moment).
    pub(super) fn show_output(&mut self) {
        let Some(dir) = self
            .viewer
            .as_ref()
            .and_then(|v| v.cull.output())
            .map(Path::to_path_buf)
        else {
            "Choose an output folder first.".clone_into(&mut self.status);
            return;
        };
        show_folder(dir);
    }

    /// Opens Imai's log folder, with what was culled so far written to the culling log.
    pub(super) fn show_logs(&mut self) {
        self.log_cull();
        match crate::logging::log_dir() {
            Some(dir) => show_folder(dir),
            None => "No folder for the logs was found.".clone_into(&mut self.status),
        }
    }

    /// Writes this folder's photos to the culling log, unless nothing changed since the last
    /// time.
    pub(super) fn log_cull(&mut self) {
        let Some(v) = &self.viewer else { return };
        let key = v.scored_key();
        if self.logged == Some(key) {
            return;
        }
        self.logged = Some(key);
        for line in v.cull_log() {
            tracing::info!(target: crate::logging::CULL_TARGET, "{line}");
        }
    }

    /// Closing the Saved summary of a save that ran to the end shows Field Notes, unless
    /// they were read already: culling is done.
    pub(super) fn close_summary(&mut self) {
        if self.finish.step == Some(super::finish::Step::Saving) {
            self.after_saving();
            return;
        }
        let finished = self.summary.take().is_some_and(|s| !s.stopped && !s.sorted);
        if finished && self.settings.notes_when_done && !self.notes_shown {
            self.open_notes();
            self.notes_shown = true;
        }
    }
}

/// Opens a folder in the system's file manager, on a worker: starting a program can take a
/// moment.
fn show_folder(dir: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("imai-show-output".into())
        .spawn(move || {
            #[cfg(target_os = "windows")]
            let program = "explorer";
            #[cfg(target_os = "macos")]
            let program = "open";
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let program = "xdg-open";
            // Waited for on this thread, so no finished process is left behind.
            match std::process::Command::new(program).arg(&dir).spawn() {
                Ok(mut child) => {
                    let _ = child.wait();
                }
                Err(e) => {
                    tracing::warn!(op = "show_output", error = %e, "file manager not started");
                }
            }
        });
}
