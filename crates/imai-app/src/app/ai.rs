// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Settings → Second opinion: on or off, which AI, its key and its model, and a check that it
//! answers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align, Button, Layout, RichText, Ui};
use imai_id::ai::SERVICES;

use super::{UNIT, section, state_dot};
use crate::ai::{AiChoice, KeysFrom, OWN_ADDRESS};
use crate::theme::{self, tokens};

const OLLAMA: &str = "ollama";
const GET_OLLAMA: &str = "https://ollama.com/download";

enum Done {
    /// Whether there is a key.
    Key(bool),
    /// A key was saved or removed: is there one now, and does it outlive this run?
    Saved(Result<(bool, bool), String>),
    /// The models the AI offers.
    Models(Result<Vec<String>, String>),
}

/// The models offered for Ollama: its name for them, and what to expect.
const FOR_OLLAMA: [(&str, &str); 2] = [
    ("qwen3-vl:8b-instruct", "Best, 6.1 GB"),
    ("qwen3-vl:4b-instruct", "Smaller, 3.3 GB"),
];

/// Which of the models for Ollama, and what to expect of them.
fn choose_size(ui: &mut Ui, choice: &mut AiChoice) {
    ui.horizontal(|ui| {
        for (i, (model, about)) in FOR_OLLAMA.into_iter().enumerate() {
            let tip = "A larger model names species better, but needs more memory and time.";
            let is = choice.model_used() == model;
            if ui.selectable_label(is, about).on_hover_text(tip).clicked() {
                // The first is its usual one.
                choice.model = if i == 0 { String::new() } else { model.into() };
            }
        }
    });
    ui.label(
        RichText::new(
            "These name common birds but are often wrong, and always sure. So Imai only shows \
             what they say as a suggestion.",
        )
        .small()
        .color(theme::current(ui.ctx()).text2),
    );
}

/// A model Ollama is downloading. It goes on when Settings is closed.
pub(super) struct Pull {
    model: String,
    stop: Arc<AtomicBool>,
    /// Bytes there, and bytes in all.
    seen: Arc<Mutex<(u64, u64)>>,
    rx: Receiver<Result<(), String>>,
}

impl Drop for Pull {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Pull {
    fn start(ctx: &egui::Context, choice: &AiChoice) -> Result<Self, String> {
        let ai = choice.connect(None)?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new((0, 0)));
        let (s, n) = (Arc::clone(&stop), Arc::clone(&seen));
        let repaint = super::repaint_fn(ctx);
        std::thread::Builder::new()
            .name("imai-ollama".into())
            .spawn(move || {
                let mut told = std::time::Instant::now();
                let r = ai.pull(&s, &mut |done, all| {
                    *n.lock().unwrap_or_else(PoisonError::into_inner) = (done, all);
                    if told.elapsed().as_millis() > 250 {
                        told = std::time::Instant::now();
                        repaint();
                    }
                });
                tracing::info!(op = "ollama", ok = r.is_ok(), "download ended");
                let _ = tx.send(r.map_err(|e| e.to_string()));
                repaint();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            model: choice.model_used().to_owned(),
            stop,
            seen,
            rx,
        })
    }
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
    /// Whether Ollama answered; `None` until it was tried.
    ollama: Option<bool>,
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

    fn poll(&mut self) {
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
            Done::Models(m) if self.service == OLLAMA => {
                self.ollama = Some(m.is_ok());
                self.models = m.unwrap_or_default();
            }
            Done::Models(Ok(m)) => {
                self.message = Some((true, "It answers. The key and the address work.".into()));
                self.models = m;
            }
            Done::Saved(Err(e)) | Done::Models(Err(e)) => self.message = Some((false, e)),
        }
    }

    /// Another AI: its own key and models, nothing carried over. Looks up whether it has a key.
    fn follow(&mut self, ctx: &egui::Context, choice: &mut AiChoice, keys: &KeysFrom) {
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

    /// Ollama's own rows: is it there, which model, and its download.
    fn ollama_rows(&mut self, ui: &mut Ui, choice: &mut AiChoice, pull: &mut Option<Pull>) {
        let p = theme::current(ui.ctx());
        if let Some(running) = pull {
            match running.rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    let (done, all) = *running.seen.lock().unwrap_or_else(PoisonError::into_inner);
                    #[allow(clippy::cast_precision_loss)] // for a bar and one decimal
                    let (part, gb) = (done as f32 / all.max(1) as f32, |b: u64| b as f32 / 1e9);
                    let mut stop = false;
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let cancel = ui
                                .button("Cancel")
                                .on_hover_text("It goes on from there the next time.");
                            let text = if all == 0 {
                                format!("Getting {}…", running.model)
                            } else {
                                format!("{:.1} of {:.1} GB", gb(done), gb(all))
                            };
                            ui.add(egui::ProgressBar::new(part).text(text));
                            stop = cancel.clicked();
                        });
                    });
                    if stop {
                        *pull = None;
                    }
                    return;
                }
                Ok(Ok(())) => {
                    self.message = Some((true, "The model is there.".into()));
                }
                Ok(Err(e)) => self.message = Some((false, e)),
                Err(TryRecvError::Disconnected) => {
                    self.message = Some((false, "The download stopped unexpectedly.".into()));
                }
            }
            *pull = None;
            // What is there now.
            self.ollama = None;
        }
        if self.ollama.is_none() {
            if self.rx.is_none() {
                self.look_for_models(ui.ctx(), choice, None);
            }
            ui.label(RichText::new("Looking for Ollama…").small().color(p.text2));
            return;
        }
        if self.ollama == Some(false) {
            ui.horizontal_wrapped(|ui| {
                state_dot(ui, Some(tokens::SUGGEST));
                ui.label(
                    RichText::new(
                        "Ollama is not running on this computer. It is free: install it, open \
                         it, then look again.",
                    )
                    .small(),
                );
            });
            ui.horizontal(|ui| {
                if ui.button("Get Ollama").on_hover_text(GET_OLLAMA).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(GET_OLLAMA));
                }
                if ui.button("Look again").clicked() {
                    self.ollama = None;
                }
            });
            return;
        }
        choose_size(ui, choice);
        let wanted = choice.model_used().to_owned();
        let there = self
            .models
            .iter()
            .any(|m| m.trim_end_matches(":latest") == wanted.trim_end_matches(":latest"));
        if there {
            ui.horizontal(|ui| {
                state_dot(ui, Some(tokens::PICK));
                ui.label(RichText::new(format!("Ready: {wanted}")).small());
            });
        } else if choice.stays_here()
            && ui
                .button(format!("Download {wanted}"))
                .on_hover_text("Ollama downloads it from ollama.com. Nothing else is sent.")
                .clicked()
        {
            self.message = None;
            match Pull::start(ui.ctx(), choice) {
                Ok(p) => *pull = Some(p),
                Err(e) => self.message = Some((false, e)),
            }
        }
    }

    fn look_for_models(&mut self, ctx: &egui::Context, choice: &AiChoice, keys: Option<&KeysFrom>) {
        let (k, c) = (keys.map(|k| Arc::clone(&k.0)), choice.clone());
        self.work(ctx, move || {
            Done::Models(
                k.map_or(Ok(None), |k| k.get(&c.key_id()))
                    .and_then(|key| c.connect(key.as_deref()))
                    .and_then(|ai| ai.models().map_err(|e| e.to_string())),
            )
        });
    }

    /// Draws the section.
    #[allow(clippy::too_many_lines)] // one section, top to bottom
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        choice: &mut AiChoice,
        keys: &KeysFrom,
        pull: &mut Option<Pull>,
    ) {
        let p = theme::current(ui.ctx());
        self.poll();
        section(ui, &p, "Second opinion");
        ui.checkbox(
            &mut choice.on,
            "Ask by itself about every pick Imai cannot name for sure",
        );
        let small = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).small().color(p.text2));
        };
        if !choice.on {
            small(
                ui,
                "Off: everything is named on your computer. An AI is asked only when you press \
                 Ask beside a name.",
            );
        }
        ui.horizontal(|ui| {
            let label = ui.label("AI");
            egui::ComboBox::from_id_salt("ai-service")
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
        if choice.service == OLLAMA {
            self.ollama_rows(ui, choice, pull);
        }
        self.model_row(ui, choice);
        let busy = self.rx.is_some();
        // Ollama is looked for without being asked: it is on this computer.
        if choice.service != OLLAMA {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!busy, Button::new("Check that it answers"))
                    .clicked()
                {
                    self.message = None;
                    self.look_for_models(ui.ctx(), choice, Some(keys));
                }
                if busy {
                    ui.spinner();
                }
            });
        }
        if let Some((good, text)) = &self.message {
            ui.horizontal(|ui| {
                state_dot(ui, Some(if *good { tokens::PICK } else { tokens::REJECT }));
                ui.add(egui::Label::new(RichText::new(text).small()).wrap());
            });
        }
    }

    fn key_row(&mut self, ui: &mut Ui, choice: &AiChoice, keys: &KeysFrom) {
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
                egui::ComboBox::from_id_salt("ai-models")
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
