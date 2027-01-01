// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looking for a newer Imai: at every start, unless that is turned off, and when asked to. The
//! browser downloads the installer; Imai itself neither downloads nor runs anything.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Align2, RichText, Ui, Vec2};
use imai_id::lists::Fetch;
use imai_id::updates::{self, Update};

use super::widgets::go_button;
use super::{ImaiApp, UNIT, floating, section};
use crate::settings::Settings;
use crate::theme::{self, Palette};

/// This Imai.
const HAVE: &str = env!("CARGO_PKG_VERSION");
/// The switch, in the basic settings and in Settings.
pub(super) const WORDS: &str = "Look for a newer Imai at every start";
pub(super) const ABOUT: &str = "Reads the list of Imai's releases on GitHub. Nothing about you or \
                                your photos is sent.";

/// How releases are looked up (tests use a pretend list). Without it nothing is looked up.
#[derive(Clone, Default)]
pub struct UpdatesFrom(pub Option<Arc<dyn Fetch + Send + Sync>>);

impl UpdatesFrom {
    /// From GitHub.
    pub fn github() -> Self {
        Self(Some(Arc::new(imai_id::download::Https::default())))
    }
}

impl std::fmt::Debug for UpdatesFrom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UpdatesFrom")
    }
}

/// What came of it.
#[derive(Default)]
enum State {
    #[default]
    NotYet,
    Looking(Receiver<Result<Option<Update>, String>>),
    Newest,
    Found(Update),
    Failed,
}

/// The look-up and its window.
#[derive(Default)]
pub(super) struct Updates {
    from: UpdatesFrom,
    state: State,
    /// The window is open.
    pub(super) open: bool,
    /// It was looked for at this start.
    begun: bool,
    /// The browser was sent for the installer.
    sent: bool,
}

impl Updates {
    pub(super) fn new(from: UpdatesFrom) -> Self {
        Self {
            from,
            ..Self::default()
        }
    }

    fn look(&mut self, repaint: Arc<dyn Fn() + Send + Sync>) {
        if matches!(self.state, State::Looking(_)) {
            return;
        }
        let Some(net) = self.from.0.clone() else {
            self.state = State::Failed;
            return;
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("imai-updates".into())
            .spawn(move || {
                let _ = tx.send(updates::look(net.as_ref(), HAVE).map_err(|e| e.to_string()));
                repaint();
            });
        self.state = if spawned.is_ok() {
            State::Looking(rx)
        } else {
            State::Failed
        };
    }
}

impl ImaiApp {
    /// Looks for a newer Imai once, after the basic settings, where the user can say no; and takes
    /// in the answer. It is told only while no folder is open: nobody is interrupted.
    pub(super) fn poll_updates(&mut self) {
        let wanted = self.settings.look_for_updates && self.settings.basics_seen;
        if wanted && !self.updates.begun && self.updates.from.0.is_some() {
            self.updates.begun = true;
            self.updates.look(Arc::clone(&self.repaint));
        }
        let State::Looking(rx) = &self.updates.state else {
            return;
        };
        let answer = match rx.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it stopped unexpectedly".to_owned()),
        };
        self.updates.state = match answer {
            Ok(Some(u)) => {
                tracing::info!(op = "look_for_updates", version = %u.version, "a newer Imai");
                let skipped = self.settings.update_skipped.as_ref() == Some(&u.version);
                let free = self.viewer.is_none() && self.opening.is_none() && !self.show_settings;
                self.updates.open |= free && !skipped;
                State::Found(u)
            }
            Ok(None) => State::Newest,
            // No internet is no fault.
            Err(e) => {
                tracing::info!(op = "look_for_updates", error = %e, "not looked up");
                State::Failed
            }
        };
    }

    /// "Check for updates".
    pub fn look_for_updates(&mut self) {
        self.updates.sent = false;
        self.updates.look(Arc::clone(&self.repaint));
        self.updates.open = true;
    }

    /// The newer version, if one is known (tests).
    pub fn newer_version(&self) -> Option<&str> {
        match &self.updates.state {
            State::Found(u) => Some(&u.version),
            _ => None,
        }
    }

    /// Beside the menus, while there is one: opens the window.
    pub(super) fn update_button(&mut self, ui: &mut Ui, p: &Palette) {
        let State::Found(u) = &self.updates.state else {
            return;
        };
        if self.settings.update_skipped.as_ref() == Some(&u.version) {
            return;
        }
        let text = RichText::new(format!("Imai {} is here", u.version)).color(p.accent);
        if ui.button(text).clicked() {
            self.updates.open = true;
        }
    }

    pub(super) fn draw_update(&mut self, ctx: &egui::Context) {
        if !self.updates.open {
            return;
        }
        let p = theme::current(ctx);
        let icon = self.icons.import.clone();
        let (mut close, mut again, mut sent) = (false, false, self.updates.sent);
        let mut skip = None;
        let state = &self.updates.state;
        let middle = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Updates", &icon, middle, |ui| {
            ui.set_width(56.0 * UNIT);
            let small = |ui: &mut Ui, text: &str| {
                ui.label(RichText::new(text).small().color(p.text2));
            };
            match state {
                State::NotYet | State::Looking(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking for a newer Imai…");
                    });
                }
                State::Newest => {
                    ui.label(theme::title("You have the newest Imai"));
                    small(ui, &format!("Version {HAVE}"));
                }
                State::Failed => {
                    ui.label(theme::title("Imai could not look for updates"));
                    small(ui, "Is this computer connected to the internet?");
                }
                State::Found(u) => {
                    ui.label(theme::title(format!("Imai {} is here", u.version)));
                    small(
                        ui,
                        &format!(
                            "You have {HAVE}. Your settings, your marks and what Imai has \
                             learned stay as they are."
                        ),
                    );
                    ui.add_space(UNIT);
                    if sent {
                        ui.label(
                            "Your browser downloads the installer. When it is done, close Imai \
                             and open the downloaded file.",
                        );
                        ui.add_space(UNIT);
                    }
                    ui.horizontal(|ui| {
                        let (words, url) = match &u.installer {
                            Some((url, bytes)) => {
                                let mb = bytes.div_ceil(1_000_000);
                                (format!("Download it  ({mb} MB)"), url)
                            }
                            None => ("Open its page".to_owned(), &u.page),
                        };
                        if ui.add(go_button(&p, &words)).on_hover_text(url).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            sent = u.installer.is_some();
                        }
                        if ui.button("What is new").on_hover_text(&u.page).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&u.page));
                        }
                        if ui.button("Later").clicked() {
                            close = true;
                        }
                        if ui.button("Skip this version").clicked() {
                            skip = Some(u.version.clone());
                        }
                    });
                }
            }
            if !matches!(state, State::Found(_)) {
                ui.add_space(UNIT);
                ui.horizontal(|ui| {
                    if matches!(state, State::Failed) {
                        again = ui.button("Try again").clicked();
                    }
                    close |= ui.add(go_button(&p, "OK")).clicked();
                });
            }
        });
        self.updates.sent = sent;
        if again {
            self.look_for_updates();
        }
        if skip.is_some() {
            self.settings.update_skipped = skip;
            close = true;
        }
        self.updates.open = open && !close;
    }

    /// Its part of Settings. Whether to look now.
    pub(super) fn update_settings(ui: &mut Ui, p: &Palette, s: &mut Settings) -> bool {
        section(ui, p, "Updates");
        ui.checkbox(&mut s.look_for_updates, WORDS);
        ui.label(RichText::new(ABOUT).small().color(p.text2));
        ui.button("Check for updates…").clicked()
    }
}
