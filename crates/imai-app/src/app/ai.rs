// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Settings → Second opinion: on or off, which AI, its key and its model, and a check that it
//! answers.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Button, RichText, Ui};
use imai_id::ai::SERVICES;

use super::{UNIT, section, state_dot};
use crate::ai::{AiChoice, KeysFrom, OWN_ADDRESS};
use crate::theme::{self, tokens};

enum Done {
    /// Whether there is a key.
    Key(bool),
    /// A key was saved or removed: is there one now, and does it outlive this run?
    Saved(Result<(bool, bool), String>),
    /// The models the AI offers.
    Models(Result<Vec<String>, String>),
}

/// The section's state while Settings is open.
#[derive(Default)]
pub(super) struct AiSettings {
    /// The key being typed. Emptied as soon as it is saved.
    typed: String,
    /// The service all of this is about.
    service: String,
    /// What `has_key` was looked up for.
    asked_for: Option<String>,
    has_key: Option<bool>,
    models: Vec<String>,
    message: Option<(bool, String)>,
    rx: Option<Receiver<Done>>,
}

impl AiSettings {
    fn work(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let repaint = super::repaint_fn(ctx);
        let spawned = std::thread::Builder::new()
            .name("imai-ai-settings".into())
            .spawn(move || {
                let _ = tx.send(job());
                repaint();
            });
        if spawned.is_ok() {
            self.rx = Some(rx);
        }
    }

    pub(super) fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let done = match rx.try_recv() {
            Ok(d) => d,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                return;
            }
        };
        self.rx = None;
        match done {
            Done::Key(k) => self.has_key = Some(k),
            Done::Saved(Ok((has, kept))) => {
                self.has_key = Some(has);
                self.message = Some(match (has, kept) {
                    (false, _) => (true, "Key removed.".into()),
                    (true, true) => (true, "Key saved in your system's password store.".into()),
                    (true, false) => (
                        true,
                        "No password store was found, so the key is kept only until Imai closes."
                            .into(),
                    ),
                });
            }
            Done::Models(Ok(m)) => {
                self.message = Some((true, "It answers. The key and the address work.".into()));
                self.models = m;
            }
            Done::Saved(Err(e)) | Done::Models(Err(e)) => self.message = Some((false, e)),
        }
    }

    /// Another AI: its own key and models, nothing carried over. Looks up whether it has a key.
    pub(super) fn follow(&mut self, ctx: &egui::Context, choice: &mut AiChoice, keys: &KeysFrom) {
        if self.service != choice.service {
            // Not when Settings has just been opened.
            if !self.service.is_empty() {
                choice.model.clear();
            }
            *self = Self {
                service: choice.service.clone(),
                ..Self::default()
            };
        }
        let id = choice.key_id();
        if self.asked_for.as_ref() != Some(&id) && self.rx.is_none() {
            self.asked_for = Some(id.clone());
            self.has_key = None;
            let k = Arc::clone(&keys.0);
            self.work(ctx, move || Done::Key(matches!(k.get(&id), Ok(Some(_)))));
        }
    }

    fn look_for_models(&mut self, ctx: &egui::Context, choice: &AiChoice, keys: &KeysFrom) {
        let (k, c) = (Arc::clone(&keys.0), choice.clone());
        self.work(ctx, move || {
            Done::Models(
                k.get(&c.key_id())
                    .and_then(|key| c.connect(key.as_deref()))
                    .and_then(|ai| ai.models().map_err(|e| e.to_string())),
            )
        });
    }

    /// Draws the section for the AI asked first.
    pub(super) fn ui(&mut self, ui: &mut Ui, choice: &mut AiChoice, keys: &KeysFrom) {
        let p = theme::current(ui.ctx());
        section(ui, &p, "Second opinion");
        ui.checkbox(
            &mut choice.on,
            "Ask by itself about every pick Imai cannot name for sure",
        );
        if !choice.on {
            ui.label(
                RichText::new(
                    "Off: everything is named on your computer. An AI is asked only when you \
                     press Ask beside a name.",
                )
                .small()
                .color(p.text2),
            );
        }
        self.rows(ui, choice, keys, "AI");
    }

    /// Draws the rows for the AI asked when the first gives no answer.
    pub(super) fn backup_ui(&mut self, ui: &mut Ui, choice: &mut AiChoice, keys: &KeysFrom) {
        ui.checkbox(
            &mut choice.on,
            "Ask another AI when that one gives no answer",
        )
        .on_hover_text("When it is down, refuses the key or its quota is used up.");
        if choice.on {
            self.rows(ui, choice, keys, "Second AI");
        }
    }

    /// Which AI, its key, its model, and whether it answers.
    fn rows(&mut self, ui: &mut Ui, choice: &mut AiChoice, keys: &KeysFrom, name: &str) {
        let p = theme::current(ui.ctx());
        self.poll();
        let small = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).small().color(p.text2));
        };
        ui.horizontal(|ui| {
            let label = ui.label(name);
            egui::ComboBox::from_id_salt(name)
                .selected_text(choice.name())
                .show_ui(ui, |ui| {
                    for s in SERVICES {
                        ui.selectable_value(&mut choice.service, s.key.into(), s.name)
                            .on_hover_text(s.about);
                    }
                    ui.selectable_value(
                        &mut choice.service,
                        OWN_ADDRESS.into(),
                        "Another, by its address",
                    );
                })
                .response
                .labelled_by(label.id);
        });
        self.follow(ui.ctx(), choice, keys);
        let here = choice.stays_here();
        small(
            ui,
            &if here {
                "This one runs on your computer. Nothing leaves it.".to_owned()
            } else {
                format!(
                    "For each pick asked about, {} gets a small picture of the animal, the state \
                     and country, the month and Imai's guesses. Not the photo, its name, its GPS \
                     or the town. Photos where Imai sees a person but no animal are sent only if \
                     you press Ask yourself. You pay {0} for what you use.",
                    choice.name()
                )
            },
        );
        if choice.known().is_none() {
            ui.horizontal(|ui| {
                let label = ui.label("Address");
                ui.add(
                    egui::TextEdit::singleline(&mut choice.address)
                        .hint_text("https://…/v1")
                        .char_limit(200),
                )
                .labelled_by(label.id);
            });
        }
        if choice.needs_key() || choice.known().is_none() {
            self.key_row(ui, choice, keys);
        }
        self.model_row(ui, choice);
        let busy = self.rx.is_some();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy, Button::new("Check that it answers"))
                .clicked()
            {
                self.message = None;
                self.look_for_models(ui.ctx(), choice, keys);
            }
            if busy {
                ui.spinner();
            }
        });
        self.message(ui);
    }

    /// How the last thing asked for went.
    pub(super) fn message(&self, ui: &mut Ui) {
        if let Some((good, text)) = &self.message {
            ui.horizontal(|ui| {
                state_dot(ui, Some(if *good { tokens::PICK } else { tokens::REJECT }));
                ui.add(egui::Label::new(RichText::new(text).small()).wrap());
            });
        }
    }

    /// There is a key for the AI chosen.
    pub(super) fn has_key(&self) -> bool {
        self.has_key == Some(true)
    }

    pub(super) fn key_row(&mut self, ui: &mut Ui, choice: &AiChoice, keys: &KeysFrom) {
        let p = theme::current(ui.ctx());
        ui.horizontal(|ui| {
            let label = ui.label("Key");
            if self.has_key == Some(true) {
                ui.label(RichText::new("saved").color(p.text2));
                if ui.button("Remove key").clicked() {
                    self.message = None;
                    let (k, s) = (Arc::clone(&keys.0), choice.key_id());
                    self.work(ui.ctx(), move || {
                        Done::Saved(k.set(&s, None).map(|kept| (false, kept)))
                    });
                }
                return;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.typed)
                    .password(true)
                    .hint_text("Paste your own key")
                    .char_limit(400)
                    .desired_width(28.0 * UNIT),
            )
            .labelled_by(label.id);
            let ready = !self.typed.trim().is_empty() && self.rx.is_none();
            if ui.add_enabled(ready, Button::new("Save key")).clicked() {
                self.message = None;
                let typed = std::mem::take(&mut self.typed);
                let (k, c) = (Arc::clone(&keys.0), choice.clone());
                self.work(ui.ctx(), move || {
                    let key = typed.trim();
                    // Refused here if it cannot be a key, before it is kept.
                    let looks_right = c.known().is_none() || c.connect(Some(key)).is_ok();
                    Done::Saved(if looks_right {
                        k.set(&c.key_id(), Some(key)).map(|kept| (true, kept))
                    } else {
                        Err("That is not a key.".into())
                    })
                });
            }
        });
    }

    fn model_row(&mut self, ui: &mut Ui, choice: &mut AiChoice) {
        ui.horizontal(|ui| {
            let label = ui.label("Model");
            let usual = choice.known().map_or("", |s| s.model);
            let hint = if usual.is_empty() {
                "One that sees pictures"
            } else {
                usual
            };
            ui.add(
                egui::TextEdit::singleline(&mut choice.model)
                    .hint_text(hint)
                    .char_limit(160)
                    .desired_width(28.0 * UNIT),
            )
            .labelled_by(label.id);
            if !self.models.is_empty() {
                egui::ComboBox::from_id_salt(("ai-models", &self.service))
                    .selected_text("Choose…")
                    .show_ui(ui, |ui| {
                        if !usual.is_empty() && ui.button(format!("Usual: {usual}")).clicked() {
                            choice.model.clear();
                        }
                        for m in &self.models {
                            if ui.button(m).clicked() {
                                choice.model.clone_from(m);
                            }
                        }
                    });
            }
        });
    }
}
