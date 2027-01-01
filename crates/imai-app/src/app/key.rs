// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A window at the start, until there is a key: an AI for the animals Imai is not sure of, and how to
//! get a key from Google, `OpenAI` or Claude. Nothing is sent anywhere from here.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{Align, Button, Layout, RichText, Vec2};
use imai_id::ai::SERVICES;

use super::ai::AiSettings;
use super::widgets::go_button;
use super::{ImaiApp, UNIT, floating};
use crate::ai::AiChoice;
use crate::theme;

/// The password store is asked for a key for no longer than this before the window goes on.
const PATIENCE: Duration = Duration::from_secs(2);

/// How to get a key, as each company describes it (December 2026).
struct HowTo {
    /// [`imai_id::ai::Service::key`].
    service: &'static str,
    /// The page for it.
    page: &'static str,
    costs: &'static str,
    steps: [&'static str; 4],
}

const HOW: [HowTo; 3] = [
    HowTo {
        service: "gemini",
        page: "https://aistudio.google.com/apikey",
        costs: "There is a free allowance.",
        steps: [
            "Open Google AI Studio (button below) and sign in with your Google account.",
            "Accept the terms. New users are given a key; otherwise press Create API key.",
            "Copy the key.",
            "Paste it in the box above and press Save key.",
        ],
    },
    HowTo {
        service: "openai",
        page: "https://platform.openai.com/api-keys",
        costs: "Paid in advance, from 5 US dollars. A ChatGPT account is not enough by itself.",
        steps: [
            "Open the OpenAI Platform (button below) and sign in.",
            "Under Billing, add your payment details and buy some credit.",
            "Under API keys, create a new key and copy it at once.",
            "Paste it in the box above and press Save key.",
        ],
    },
    HowTo {
        service: "claude",
        page: "https://platform.claude.com/settings/keys",
        costs: "Paid in advance.",
        steps: [
            "Open the Claude Console (button below) and sign in.",
            "Under Billing, buy some credit.",
            "Under API keys, press Create key and copy it at once: it is shown only then.",
            "Paste it in the box above and press Save key.",
        ],
    },
];

/// The window, and whether it is wanted.
pub(super) enum AskForKey {
    /// Whether there is a key is being looked up.
    Looking(Receiver<bool>, Instant),
    Open(Box<Open>),
    No,
}

/// What is typed and chosen while it is open.
pub(super) struct Open {
    choice: AiChoice,
    row: AiSettings,
    /// The steps are shown.
    how: bool,
    /// Ask by itself once there is a key.
    by_itself: bool,
}

impl ImaiApp {
    /// Looks up whether any AI has a key; without one, the window opens.
    pub(super) fn look_for_key(&mut self) {
        let (tx, rx) = mpsc::channel();
        let keys = Arc::clone(&self.keys.0);
        let mut ids: Vec<String> = SERVICES.iter().map(|s| s.key.to_owned()).collect();
        ids.push(self.settings.ai.key_id());
        let repaint = Arc::clone(&self.repaint);
        let own = self.settings.ai.on && self.settings.ai.stays_here();
        let spawned = std::thread::Builder::new()
            .name("imai-key".into())
            .spawn(move || {
                // A store that cannot be read has no key to be missed, nor could one be saved.
                let has = |id: &String| !matches!(keys.get(id), Ok(None));
                let _ = tx.send(own || ids.iter().any(has));
                repaint();
            });
        if spawned.is_ok() {
            self.ask_key = AskForKey::Looking(rx, Instant::now());
        }
    }

    /// One of the windows of the start is open, or about to be.
    pub(super) fn at_start_window(&self) -> bool {
        self.show_cheatsheet
            || !matches!(self.ask_key, AskForKey::No)
            || self.start.basics
            || self.start.bursts
            || self.updates.open
    }

    /// Whether there is a key is not known yet (tests).
    pub fn is_looking_for_key(&self) -> bool {
        matches!(self.ask_key, AskForKey::Looking(..))
    }

    /// The window for a key is open (tests).
    pub fn asks_for_key(&self) -> bool {
        matches!(self.ask_key, AskForKey::Open(_))
    }

    #[allow(clippy::too_many_lines)] // one window, top to bottom
    /// Draws the window. Returns whether what comes after it has to wait.
    pub(super) fn draw_ask_key(&mut self, ctx: &egui::Context) -> bool {
        if let AskForKey::Looking(rx, since) = &self.ask_key {
            let has = match rx.try_recv() {
                Ok(has) => has,
                Err(TryRecvError::Empty) if since.elapsed() < PATIENCE => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return true;
                }
                Err(_) => true,
            };
            self.ask_key = if has {
                AskForKey::No
            } else {
                let service = HOW[0].service.to_owned();
                AskForKey::Open(Box::new(Open {
                    choice: AiChoice {
                        service,
                        ..AiChoice::default()
                    },
                    row: AiSettings::default(),
                    how: false,
                    by_itself: true,
                }))
            };
        }
        let AskForKey::Open(w) = &mut self.ask_key else {
            return false;
        };
        let p = theme::current(ctx);
        let icon = self.icons.names.clone();
        let keys = self.keys.clone();
        let anchor = (egui::Align2::CENTER_CENTER, Vec2::ZERO);
        w.row.poll();
        w.row.follow(ctx, &mut w.choice, &keys);
        let saved = w.row.has_key();
        let mut close = false;
        let open = floating(ctx, "An AI for the difficult ones", &icon, anchor, |ui| {
            ui.set_width(62.0 * UNIT);
            let small = |ui: &mut egui::Ui, text: &str| {
                ui.label(RichText::new(text).small().color(p.text2));
            };
            ui.label(
                "Imai names most animals on this computer, without the internet. For the few it \
                 is not sure of, it can ask an AI, with your own key.",
            );
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                for h in &HOW {
                    let s = SERVICES.iter().find(|s| s.key == h.service);
                    let name = s.map_or(h.service, |s| s.name);
                    ui.selectable_value(&mut w.choice.service, h.service.to_owned(), name);
                }
            });
            ui.add_space(UNIT / 2.0);
            w.row.key_row(ui, &w.choice, &keys);
            w.row.message(ui);
            ui.add_space(UNIT / 2.0);
            ui.checkbox(
                &mut w.by_itself,
                "Ask by itself about every pick Imai cannot name for sure",
            );
            small(
                ui,
                &format!(
                    "{} then gets a small picture of the animal, the state and country, the month \
                     and Imai's guesses. Not the photo, its name or its GPS. The key stays in \
                     your computer's password store.",
                    w.choice.name()
                ),
            );
            ui.add_space(UNIT);
            ui.separator();
            ui.add_space(UNIT / 2.0);
            if w.how
                && let Some(h) = HOW.iter().find(|h| h.service == w.choice.service)
            {
                for (n, step) in h.steps.iter().enumerate() {
                    ui.label(format!("{}.  {step}", n + 1));
                }
                small(ui, h.costs);
                ui.add_space(UNIT / 2.0);
                if ui
                    .button("Open the page in the browser")
                    .on_hover_text(h.page)
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(h.page));
                }
                ui.add_space(UNIT);
            }
            ui.horizontal(|ui| {
                let words = if w.how {
                    "Hide the steps"
                } else {
                    "How do I get a key?"
                };
                if ui.button(words).clicked() {
                    w.how = !w.how;
                }
                small(ui, "Other AIs: Settings → Second opinion");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = if saved {
                        ui.add(go_button(&p, "Done")).clicked()
                    } else {
                        ui.add(Button::new("Not now")).clicked()
                    };
                });
            });
        });
        if close || !open {
            self.close_ask_key();
        }
        true
    }

    /// Closes it, if it is open. Only now, with a key and what is sent read, is an AI chosen.
    pub(super) fn close_ask_key(&mut self) -> bool {
        let AskForKey::Open(w) = &self.ask_key else {
            return false;
        };
        if w.row.has_key() {
            let ai = &mut self.settings.ai;
            if ai.service != w.choice.service {
                *ai = AiChoice {
                    service: w.choice.service.clone(),
                    ..AiChoice::default()
                };
            }
            ai.on = w.by_itself;
        }
        self.ask_key = AskForKey::No;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_leads_to_a_service_imai_can_ask_over_https() {
        for h in &HOW {
            assert!(SERVICES.iter().any(|s| s.key == h.service), "{}", h.service);
            assert!(h.page.starts_with("https://"));
        }
    }
}
