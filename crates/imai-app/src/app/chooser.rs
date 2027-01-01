// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The folder chooser's window: places, subfolders, and, where photos are going to, making and
//! renaming folders.

use std::path::PathBuf;

use egui::{Align, Button, Key, Layout, Modifiers, RichText, Ui, Vec2};

use super::ImaiApp;
use super::saving::show_folder;
use super::widgets::{dialog, dialog_size, go_button};
use crate::picker::{Picker, Purpose};
use crate::theme::{self, Palette, UNIT, tokens};

/// The title above, and the rows below the list of folders.
const AROUND: f32 = 23.0 * UNIT;

/// What the user did in the window.
#[derive(Default)]
struct Did {
    close: bool,
    /// The confirm button, or Ctrl+Enter.
    choose: bool,
    /// Make or rename the folder as typed.
    arrange: bool,
    /// Show this folder in the system's file manager.
    outside: Option<PathBuf>,
}

/// What the system's file manager is called.
const FILES: &str = if cfg!(windows) {
    "Open in File Explorer"
} else {
    "Open in file manager"
};

impl ImaiApp {
    /// The folder chooser.
    pub(super) fn picker_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let icon = self.icons.folder.clone();
        let Some(picker) = &mut self.picker else {
            return;
        };
        let mut did = Did::default();
        let renamed = picker.arranged();
        // Back from the file manager, or another program: what is there may have changed.
        if ctx.input(|i| i.raw.events.contains(&egui::Event::WindowFocused(true))) {
            picker.refresh();
        }
        let size = dialog_size(ctx);
        let open = dialog(ctx, picker.purpose.title(), &icon, |ui| {
            let top = ui.cursor().top();
            address(ui, picker);
            ui.add_space(UNIT / 2.0);
            tools(ui, picker, &mut did);
            // The folders take what the rows above and below leave.
            let above = ui.cursor().top() - top;
            let height = (size.y - above - AROUND).max(8.0 * UNIT);
            // Bounded, or the line between them would push the buttons out of sight.
            let room = Vec2::new(ui.available_width(), height + 5.0 * UNIT);
            ui.allocate_ui_with_layout(room, Layout::left_to_right(Align::Min), |ui| {
                places(ui, &p, picker, height);
                ui.separator();
                ui.vertical(|ui| folders(ui, &p, picker, height, &mut did));
            });
            ui.separator();
            bottom(ui, &p, picker, &mut did);
            keys(ui, picker, &mut did);
        });
        did.close |= !open;
        if picker.is_arranging() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let (purpose, dir, recursive) = (picker.purpose, picker.chosen(), picker.recursive);
        if let Some((Some(old), new)) = &renamed {
            self.follow_rename(old, new);
        }
        if did.arrange {
            let (reading, in_use) = self.folders_in_use();
            if let Some(picker) = &mut self.picker {
                picker.arrange(reading, in_use);
            }
        }
        if let Some(dir) = did.outside {
            show_folder(dir);
        }
        if did.close || did.choose {
            self.picker = None;
        }
        if did.choose {
            self.folder_chosen(ctx, purpose, dir, recursive);
        }
    }

    fn folder_chosen(
        &mut self,
        ctx: &egui::Context,
        purpose: Purpose,
        dir: PathBuf,
        recursive: bool,
    ) {
        match purpose {
            Purpose::Open => {
                self.settings.recursive = recursive;
                self.open_path(dir);
            }
            Purpose::Sort => self.sort_folder(dir),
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

    /// The folders photos are read from now, and those Imai writes to now.
    fn folders_in_use(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let (mut reading, mut writing) = (Vec::new(), Vec::new());
        if let Some(op) = &self.opening {
            reading.push(op.root.clone());
        }
        if let Some(v) = &self.viewer {
            reading.push(v.lib.root.clone());
            writing.extend(v.cull.output().map(std::path::Path::to_path_buf));
        }
        if let Some(w) = &self.import {
            reading.extend(w.card.clone());
            if w.running() {
                let into = w.went().into_iter();
                writing.extend(into.chain(w.backup.as_ref()).cloned());
            }
        }
        (reading, writing)
    }

    /// Settings that name a folder that has another name now, or one inside it.
    fn follow_rename(&mut self, old: &std::path::Path, new: &std::path::Path) {
        let s = &mut self.settings;
        for path in [
            &mut s.keepers_home,
            &mut s.last_output,
            &mut s.last_input,
            &mut s.import_working,
            &mut s.import_backup,
            &mut s.card_backups,
        ]
        .into_iter()
        .flatten()
        .chain(&mut s.library)
        {
            if let Ok(rest) = std::path::Path::new(path.as_str()).strip_prefix(old) {
                let now = if rest.as_os_str().is_empty() {
                    new.to_path_buf()
                } else {
                    new.join(rest)
                };
                *path = now.to_string_lossy().into_owned();
            }
        }
        if let Some(w) = &mut self.import {
            for path in [&mut w.working, &mut w.backup, &mut w.keep]
                .into_iter()
                .flatten()
            {
                if let Ok(rest) = path.strip_prefix(old) {
                    *path = new.components().chain(rest.components()).collect();
                }
            }
        }
    }
}

/// Back, Up and the path.
fn address(ui: &mut Ui, picker: &mut Picker) {
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!picker.back.is_empty(), Button::new("Back"))
            .on_hover_text("The folder before (Alt+Left)")
            .clicked()
        {
            picker.go_back();
        }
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
}

/// New folder, Rename, and the way to the system's file manager for everything else.
fn tools(ui: &mut Ui, picker: &mut Picker, did: &mut Did) {
    ui.horizontal(|ui| {
        if picker.purpose.arranges() {
            if ui
                .button("New folder")
                .on_hover_text("Make a folder here (Ctrl+Shift+N)")
                .clicked()
            {
                picker.ask_name(true);
            }
            let can = picker.picked && picker.selected_name().is_some();
            if ui
                .add_enabled(can, Button::new("Rename"))
                .on_hover_text("Rename the selected folder (F2)")
                .on_disabled_hover_text("Select a folder first")
                .clicked()
            {
                picker.ask_name(false);
            }
        }
        if ui
            .button(FILES)
            .on_hover_text("Copy, move or delete there; this list follows when you come back")
            .clicked()
        {
            did.outside = Some(picker.dir.clone());
        }
        if ui.button("Refresh").on_hover_text("F5").clicked() {
            picker.refresh();
        }
    });
    let busy = picker.is_arranging();
    let mut cancel = false;
    if let Some(n) = &mut picker.naming {
        ui.horizontal(|ui| {
            let what = n.folder.as_ref().map_or_else(
                || "Name of the new folder".to_owned(),
                |old| format!("New name for “{old}”"),
            );
            let label = ui.label(what);
            let field = ui
                .add_enabled(
                    !busy,
                    egui::TextEdit::singleline(&mut n.text)
                        .desired_width(36.0 * UNIT)
                        .char_limit(200),
                )
                .labelled_by(label.id);
            if n.fresh && !busy {
                field.request_focus();
                n.fresh = false;
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let go = if n.folder.is_some() {
                "Rename it"
            } else {
                "Make it"
            };
            did.arrange |= entered || ui.add_enabled(!busy, Button::new(go)).clicked();
            cancel = ui.button("Cancel name").clicked();
        });
    }
    if cancel {
        picker.naming = None;
        picker.refused = None;
    }
    if let Some(why) = &picker.refused {
        ui.label(RichText::new(why).small().color(tokens::REJECT));
    }
    ui.add_space(UNIT / 2.0);
}

fn places(ui: &mut Ui, p: &Palette, picker: &mut Picker, height: f32) {
    ui.vertical(|ui| {
        ui.set_width(22.0 * UNIT);
        ui.label(RichText::new("Places").small().color(p.text2));
        egui::ScrollArea::vertical()
            .id_salt("places")
            .max_height(height)
            .show(ui, |ui| {
                for place in picker.places.clone() {
                    let label = if place.removable {
                        format!("Card: {}", place.label)
                    } else {
                        place.label.clone()
                    };
                    let item = Button::selectable(picker.dir == place.path, label).truncate();
                    if ui
                        .add(item)
                        .on_hover_text(place.path.display().to_string())
                        .clicked()
                    {
                        picker.go(place.path);
                    }
                }
            });
    });
}

fn folders(ui: &mut Ui, p: &Palette, picker: &mut Picker, height: f32, did: &mut Did) {
    let (subdirs, photos, error) = picker.listing.as_ref().map_or_else(
        || (Vec::new(), 0, None),
        |l| (l.subdirs.clone(), l.photos, l.error.clone()),
    );
    if let Some(e) = error {
        ui.label(RichText::new(e).color(tokens::REJECT));
    } else if picker.listing.is_none() {
        ui.label(RichText::new("Listing…").color(p.text2));
    } else if subdirs.is_empty() {
        ui.label(RichText::new("No folders in here.").small().color(p.text2));
    }
    let arranges = picker.purpose.arranges();
    egui::ScrollArea::vertical()
        .id_salt("folders")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, d) in subdirs.iter().enumerate() {
                let r = ui.selectable_label(picker.picked && picker.selected == i, d);
                if r.clicked() || r.secondary_clicked() {
                    picker.select(i);
                }
                if r.double_clicked() {
                    picker.select(i);
                    picker.enter_selected();
                }
                r.context_menu(|ui| {
                    if ui.button("Open").clicked() {
                        picker.select(i);
                        picker.enter_selected();
                    }
                    if arranges && ui.button("Rename…").clicked() {
                        picker.select(i);
                        picker.ask_name(false);
                    }
                    if ui.button(FILES).clicked() {
                        did.outside = Some(picker.dir.join(d));
                    }
                });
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
}

fn bottom(ui: &mut Ui, p: &Palette, picker: &mut Picker, did: &mut Did) {
    let small = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).small().color(p.text2));
    };
    let chosen = picker.chosen();
    ui.add(
        egui::Label::new(RichText::new(format!("Folder: {}", chosen.display())).small()).truncate(),
    )
    .on_hover_text(chosen.display().to_string());
    ui.horizontal(|ui| {
        match picker.purpose {
            Purpose::Home => {
                small(
                    ui,
                    "Asked once. Every shoot gets a folder of its own in here.",
                );
            }
            Purpose::Library => small(ui, "Its subfolders are searched too."),
            Purpose::Sort => small(
                ui,
                "A shoot, or the folder its keepers are in: sorting goes on where it was left.",
            ),
            Purpose::Save | Purpose::Import(_) => {}
            Purpose::Open => {
                ui.checkbox(&mut picker.recursive, "Include subfolders");
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let go = go_button(p, picker.purpose.action());
            // Not while a name is being typed: the folder meant is not there yet.
            did.choose |= ui.add_enabled(picker.naming.is_none(), go).clicked();
            did.close |= ui.button("Cancel").clicked();
        });
    });
}

/// Arrows move, Enter opens the selected folder, Backspace goes up, and Windows' own keys.
fn keys(ui: &Ui, picker: &mut Picker, did: &mut Did) {
    if ui.ctx().egui_wants_keyboard_input() || picker.naming.is_some() {
        return;
    }
    let n = picker.listing.as_ref().map_or(0, |l| l.subdirs.len());
    ui.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) && n > 0 {
            let next = if picker.picked {
                (picker.selected + 1).min(n - 1)
            } else {
                0
            };
            picker.select(next);
        }
        if i.consume_key(Modifiers::NONE, Key::ArrowUp) && n > 0 {
            picker.select(picker.selected.saturating_sub(1));
        }
        if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
            picker.go_back();
        }
        if i.consume_key(Modifiers::NONE, Key::Backspace) {
            picker.up();
        }
        if i.consume_key(Modifiers::COMMAND, Key::Enter) {
            did.choose = true;
        }
        if i.consume_key(Modifiers::NONE, Key::Enter) && n > 0 {
            picker.enter_selected();
        }
        if i.consume_key(Modifiers::NONE, Key::F5) {
            picker.refresh();
        }
        if picker.purpose.arranges() {
            if i.consume_key(Modifiers::NONE, Key::F2) && picker.picked {
                picker.ask_name(false);
            }
            if i.consume_key(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::N) {
                picker.ask_name(true);
            }
        }
    });
}
