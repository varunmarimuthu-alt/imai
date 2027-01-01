// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Choosing folders, saving keepers, and what a save did.

use std::path::{Path, PathBuf};

use egui::RichText;

use super::widgets::{dialog, go_button};
use super::{ImaiApp, repaint_fn, section};
use crate::picker::{Picker, Purpose};
use crate::theme::{self, UNIT, tokens};

impl ImaiApp {
    pub(super) fn choose(&mut self, purpose: Purpose) {
        let start = match purpose {
            Purpose::Save => self.settings.last_output.clone(),
            Purpose::Home => self.settings.keepers_home.clone(),
            Purpose::Open | Purpose::Sort => self.settings.last_input.clone(),
            // Where the sorted keepers are, most likely.
            Purpose::Library => {
                let s = &self.settings;
                let home = s.keepers_home.as_ref().or(s.last_output.as_ref());
                s.library.last().or(home).cloned()
            }
            // The card that is in is found by itself.
            Purpose::Card => None,
        }
        .map(PathBuf::from);
        self.show_cheatsheet = false; // it would lie over the folders
        if purpose != Purpose::Home {
            // Something else is wanted now; only where the keepers go is asked from there.
            self.cards.asks = None;
        }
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

    /// The save summary (addendum B.8): what is safe and what is only on the card.
    pub(super) fn summary_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(summary) = self.summary.clone() else {
            return;
        };
        let icon = self.icons.pick.clone();
        let mut okay = false;
        let open = dialog(ctx, "Saved", &icon, |ui| {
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
            ui.add_space(UNIT);
            okay = ui.add(go_button(&p, "OK")).clicked();
        });
        if !open || okay {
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
pub(super) fn show_folder(dir: std::path::PathBuf) {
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
