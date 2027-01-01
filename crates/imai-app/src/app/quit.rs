// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Quit asks first when there is something to lose or still to finish, however Imai is closed:
//! File → Quit, Ctrl+Q or the window's own close button. Marks themselves are never lost (they
//! are kept in Imai's settings folder as they are made); what matters is a copy that is still
//! running, or keepers that exist only on the card.

use egui::{Button, RichText, ViewportCommand};
use imai_cull::book::Decision;

use super::widgets::dialog;
use super::{ImaiApp, UNIT};
use crate::session::{SaveMode, thousands};
use crate::theme;

/// Why Quit asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitReason {
    /// A card import is running.
    Importing,
    /// A backup is running.
    BackingUp,
    /// Keepers are being copied: how many steps are left.
    Copying(usize),
    /// Picks that are not in any output folder.
    NotCopied {
        /// How many.
        picks: usize,
        /// They are on a removable card.
        card: bool,
    },
}

impl QuitReason {
    fn text(self) -> String {
        match self {
            Self::Importing => "Photos are still being imported from the card. If you quit now, \
                 what is already copied stays, and importing again carries on from there."
                .into(),
            Self::BackingUp => {
                "The backup is not finished. If you quit now, what is already copied \
                 stays, and backing up again goes on from there."
                    .into()
            }
            Self::Copying(n) => format!(
                "Keepers are still being copied ({} to go). Quitting waits until they are done \
                 and checked, so the window may take a moment to close.",
                thousands(n)
            ),
            Self::NotCopied { picks, card } => {
                let (them, are) = if picks == 1 {
                    ("pick has", "it is")
                } else {
                    ("picks have", "they are")
                };
                let place = if card {
                    format!(" So far {are} only on the card.")
                } else {
                    String::new()
                };
                format!(
                    "{} {them} not been copied to an output folder.{place} Your marks are kept: \
                     open this folder again to carry on.",
                    thousands(picks)
                )
            }
        }
    }

    fn go(self) -> &'static str {
        match self {
            Self::Importing | Self::BackingUp => "Stop and quit",
            Self::Copying(_) => "Finish and quit",
            Self::NotCopied { .. } => "Quit anyway",
        }
    }
}

impl ImaiApp {
    /// What there is to lose or finish, the most pressing first. `None`: Quit just quits.
    pub fn quit_reason(&self) -> Option<QuitReason> {
        if let Some(w) = self.import.as_ref().filter(|w| w.running()) {
            return Some(if w.was_only() {
                QuitReason::BackingUp
            } else {
                QuitReason::Importing
            });
        }
        let v = self.viewer.as_ref()?;
        if let Some((done, total)) = v.cull.save_progress() {
            return Some(QuitReason::Copying(total.saturating_sub(done).max(1)));
        }
        // One mark on its way takes a moment; only a queue is worth a question.
        if v.cull.pending() > 3 {
            return Some(QuitReason::Copying(v.cull.pending()));
        }
        let away = v.cull.output().is_none();
        let batch = v.cull.mode == SaveMode::Batch;
        let picks = v
            .cull
            .book
            .entries()
            .values()
            .filter(|e| e.marks.decision == Some(Decision::Pick))
            .count();
        (v.cull.unsaved && (away || batch) && picks > 0).then_some(QuitReason::NotCopied {
            picks,
            card: v.removable,
        })
    }

    /// True while Quit is asking.
    pub fn is_asking_to_quit(&self) -> bool {
        self.asking_to_quit
    }

    /// Holds back a close, from whichever way it came, until the user has answered.
    pub(super) fn guard_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.quit_agreed {
            return;
        }
        if self.quit_reason().is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.asking_to_quit = true;
        }
    }

    pub(super) fn quit_window(&mut self, ctx: &egui::Context) {
        // What it was waiting for may have finished meanwhile.
        let Some(why) = self.quit_reason() else {
            self.asking_to_quit = false;
            return;
        };
        let p = theme::current(ctx);
        let icon = self.icons.info.clone();
        let (mut quit, mut stay) = (false, false);
        let open = dialog(ctx, "Quit Imai?", &icon, |ui| {
            ui.label(RichText::new(why.text()).color(p.text));
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                stay = ui.add(Button::new("Stay").fill(p.border)).clicked();
                quit = ui.button(why.go()).clicked();
            });
        });
        if quit {
            tracing::info!(op = "quit", "quitting, as confirmed");
            self.quit_agreed = true;
            if let Some(w) = &self.import {
                w.stop();
            }
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.asking_to_quit = open && !stay && !quit;
    }
}
