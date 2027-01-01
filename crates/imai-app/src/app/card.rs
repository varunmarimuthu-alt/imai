// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling straight from a camera's card. It is asked about first, every time: it is slower than
//! culling from the computer, and a card at work gets warm. Nothing is ever written to the card:
//! it is opened read-only, like every folder, and an output folder on it is refused.

use std::path::PathBuf;

use egui::{Align, Button, Layout, RichText, Ui};

use super::start::FILES;
use super::widgets::{dialog, go_button};
use super::{ImaiApp, UNIT};
use crate::picker::Purpose;
use crate::settings::Files;
use crate::theme::{self, tokens};

/// The window's title.
pub(super) const TITLE: &str = "Cull from a card";
/// The button that begins.
pub(super) const BEGIN: &str = "Start culling from the card";
/// Said in the status bar while something else goes on.
pub(super) const FOUND: &str = "Card found: cull from it";

/// What the user should know before, and what they need not fear.
const WARNING: [&str; 3] = [
    "It is slower than from your computer: a card takes longer to read.",
    "The card is read all the time and may get warm. Leave it in until your keepers are saved, \
     and sorted if you sort them.",
    "Imai makes no backup. If these photos are nowhere else yet, copy the card to your computer \
     first, and cull that folder.",
];
const SAFE: [&str; 3] = [
    "Imai only reads it: nothing on the card is written, moved, renamed or deleted.",
    "Only your keepers are copied, to the folder you choose, and each copy is checked against the \
     card.",
    "Rejects stay on the card as they are.",
];

/// The cards there are, and the question about one.
pub(super) struct Cards {
    /// Tells of cards put in.
    found: std::sync::mpsc::Receiver<Option<PathBuf>>,
    /// The camera's card that is in now.
    card: Option<PathBuf>,
    /// It was just put in: offer to cull from it, when nothing else is going on.
    pub(super) new: bool,
    /// The card the window asks about, while it is open.
    pub(super) asks: Option<PathBuf>,
    /// What is chosen there to cull and keep. It counts from *Start culling* on: the folder that
    /// is open meanwhile, and its keepers, are not to change with it.
    files: Option<Files>,
}

impl Cards {
    pub(super) fn new(ctx: &egui::Context) -> Self {
        Self {
            found: crate::cards::watch(ctx.clone()),
            card: None,
            new: false,
            asks: None,
            files: None,
        }
    }
}

impl ImaiApp {
    /// Cull from a card: the question about the one that is in, or which folder it is.
    pub fn cull_from_card(&mut self) {
        self.show_cheatsheet = false; // it would lie over the question
        match self.cards.card.clone() {
            Some(card) => self.ask_about_card(card),
            None => self.choose(Purpose::Card),
        }
    }

    /// Opens the question about this card.
    pub(super) fn ask_about_card(&mut self, card: PathBuf) {
        self.cards.new = false;
        self.cards.files = None;
        self.cards.asks = Some(card);
    }

    /// The card that is asked about, if one is.
    pub fn asks_about_card(&self) -> Option<&std::path::Path> {
        self.cards.asks.as_deref()
    }

    /// A card put in is offered, unless the user is busy: then the status bar says it.
    pub(super) fn poll_cards(&mut self) {
        while let Ok(card) = self.cards.found.try_recv() {
            self.card_found(card);
        }
        if self.cards.new
            && self.cards.asks.is_none()
            && self.viewer.is_none()
            && self.opening.is_none()
            && !self.is_page_open()
            && !self.at_start_window()
            && let Some(card) = self.cards.card.clone()
        {
            self.ask_about_card(card);
        }
    }

    /// A card was put in, or taken out.
    pub fn card_found(&mut self, card: Option<PathBuf>) {
        // The question about a card that is gone goes with it.
        let on = |c: &PathBuf| self.cards.asks.as_ref().is_some_and(|a| a.starts_with(c));
        if card.is_none() && self.cards.card.as_ref().is_some_and(on) {
            self.cards.asks = None;
        }
        self.cards.new = card.is_some();
        self.cards.card = card;
    }

    /// Opens the card, for what was chosen. The folder open until now is closed first, so that
    /// choosing other files touches none of its keepers.
    fn start_from_card(&mut self, card: PathBuf, files: Files) {
        let before = self.settings.files();
        if files != before && !self.is_saving() {
            self.close_folder();
            self.settings.set_files(files);
        }
        self.open_from_card(card);
    }

    /// The warning, the promise, and what to cull.
    pub(super) fn card_window(&mut self, ctx: &egui::Context) {
        let Some(card) = self.cards.asks.clone() else {
            return;
        };
        let p = theme::current(ctx);
        let icon = self.icons.import.clone();
        let mut files = self.cards.files.unwrap_or(self.settings.files());
        let (mut begin, mut other, mut folder, mut home, mut close) =
            (false, false, false, false, false);
        let open = dialog(ctx, TITLE, &icon, |ui| {
            // Words stand level with the buttons after them.
            let line = ui.text_style_height(&egui::TextStyle::Button);
            let tall = line + 2.0 * ui.spacing().button_padding.y;
            ui.spacing_mut().interact_size.y = tall.max(ui.spacing().interact_size.y);
            ui.horizontal(|ui| {
                ui.label(RichText::new("The card").strong());
                other = ui.button("Another card…").clicked();
                ui.add(egui::Label::new(card.display().to_string()).truncate());
            });
            points(ui, "Before you begin", tokens::SUGGEST, &WARNING);
            points(ui, "Your card is safe", tokens::PICK, &SAFE);
            ui.add_space(UNIT);
            ui.label(RichText::new("What to cull, and what to keep").strong());
            ui.horizontal_wrapped(|ui| {
                for (value, name, about) in FILES {
                    ui.radio_value(&mut files, value, name).on_hover_text(about);
                }
            });
            ui.add_space(UNIT / 2.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Keepers go to").strong());
                home = ui.button("Choose…").clicked();
                let now = self.settings.keepers_home.as_deref();
                let now = now.unwrap_or("asked at your first keeper");
                ui.add(egui::Label::new(RichText::new(now).color(p.text2)).truncate());
            });
            ui.add_space(UNIT);
            ui.separator();
            ui.horizontal(|ui| {
                folder = ui
                    .button("Cull a folder instead…")
                    .on_hover_text("Faster, and your card is free")
                    .clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    begin = ui.add(go_button(&p, BEGIN)).clicked();
                    close = ui.add(Button::new("Cancel")).clicked();
                });
            });
        });
        self.cards.files = Some(files);
        if home {
            self.choose(Purpose::Home);
        } else if begin {
            self.cards.asks = None;
            self.start_from_card(card, files);
        } else if folder {
            self.cards.asks = None;
            self.choose(Purpose::Open);
        } else if other {
            self.cards.asks = None;
            self.choose(Purpose::Card);
        } else if close || !open {
            self.cards.asks = None;
        }
    }
}

fn points(ui: &mut Ui, title: &str, ink: egui::Color32, lines: &[&str]) {
    ui.add_space(UNIT);
    ui.label(RichText::new(title).strong().color(ink));
    for l in lines {
        ui.horizontal_top(|ui| {
            ui.label("•");
            ui.add(egui::Label::new(*l).wrap());
        });
    }
}
