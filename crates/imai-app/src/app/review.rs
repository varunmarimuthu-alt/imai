// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page that looks over what was sorted, species by species ([`crate::viewer::review`]).
//! Wrong photos are clicked and given their right name; the rest are accepted together.

use std::collections::HashSet;

use egui::epaint::Margin;
use egui::{Align, Button, Frame, Key, Layout, Modifiers, RichText, Ui, Vec2};

use super::finish::Step;
use super::widgets::go_button;
use super::{ImaiApp, UNIT, grid, state_dot};
use crate::naming::Name;
use crate::session::thousands;
use crate::theme::{self, tokens};
use crate::viewer::review::{Kind, Tile};

/// The list of species.
const LIST: f32 = 34.0 * UNIT;

/// The page while it is open.
#[derive(Default)]
pub(super) struct Review {
    /// The species shown, by its name.
    at: Option<Name>,
    /// Photos (indexes) whose name is wrong.
    marked: HashSet<usize>,
    /// Faces instead of whole animals.
    faces: bool,
    /// One photo large, in the usual photo area.
    large: Option<usize>,
    /// The right name is being chosen.
    moving: bool,
    typed: String,
    /// Names given in this review, the last first: likely again.
    given: Vec<Name>,
    /// Re-sorts of the photos seen, so indexes held here are dropped with them.
    sorted: u64,
}

enum Act {
    Show(Name),
    Accept,
    Move(Option<Name>),
    Large(Option<usize>),
    Close,
}

impl ImaiApp {
    /// Opens the page at the first species not looked over yet.
    pub(super) fn open_review(&mut self) {
        let Some(v) = &mut self.viewer else { return };
        v.names
            .load_list(&self.models, std::sync::Arc::clone(&self.repaint));
        v.set_reviewing(true);
        let kinds = v.kinds();
        let first = kinds.iter().find(|k| !k.is_done()).or(kinds.first());
        self.review = Some(Review {
            at: first.map(|k| k.name.clone()),
            sorted: v.sort_generation,
            ..Review::default()
        });
        self.finish.step = Some(Step::Review);
    }

    /// Whether species are being looked over.
    pub fn is_reviewing(&self) -> bool {
        self.review.is_some()
    }

    /// The species shown and how many of its photos are marked (tests).
    pub fn review_at(&self) -> Option<(String, usize)> {
        let r = self.review.as_ref()?;
        Some((r.at.as_ref()?.text(), r.marked.len()))
    }

    pub(super) fn close_review(&mut self) {
        self.review = None;
        if let Some(v) = &mut self.viewer {
            v.set_reviewing(false);
        }
    }

    /// The page's keys: Enter accepts the species, Up and Down go from one to the next, F shows
    /// faces, Space the photo in hand large, Esc a step back.
    pub(super) fn review_keys(&mut self, ctx: &egui::Context, typing: bool) {
        let Some(r) = &mut self.review else { return };
        let k = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if k(Key::Escape) {
            if r.moving {
                r.moving = false;
            } else if r.large.is_some() {
                r.large = None;
            } else if r.marked.is_empty() {
                self.close_review();
            } else {
                r.marked.clear();
            }
            return;
        }
        if typing || r.moving {
            return;
        }
        if k(Key::F) {
            r.faces = !r.faces;
        }
        let Some(v) = &mut self.viewer else { return };
        if k(Key::Space) {
            r.large = match r.large {
                Some(_) => None,
                None => r.marked.iter().min().copied(),
            };
            if let Some(i) = r.large {
                v.go(i);
                v.fit();
            }
        }
        let step = i32::from(k(Key::ArrowDown)) - i32::from(k(Key::ArrowUp));
        if step != 0 {
            let kinds = v.kinds();
            let at = kinds.iter().position(|x| r.is_at(x));
            let to = match (at, step > 0) {
                (Some(i), true) => (i + 1).min(kinds.len().saturating_sub(1)),
                (Some(i), false) => i.saturating_sub(1),
                (None, _) => 0,
            };
            if let Some(x) = kinds.get(to) {
                r.show(x.name.clone());
            }
        }
        if k(Key::Enter) {
            if r.marked.is_empty() {
                self.accept_species();
            } else {
                r.moving = true;
            }
        }
    }

    /// The species shown is right; on to the next one not looked over.
    pub fn accept_species(&mut self) {
        let (Some(r), Some(v)) = (&mut self.review, &mut self.viewer) else {
            return;
        };
        let kinds = v.kinds();
        let Some(at) = kinds.iter().position(|k| r.is_at(k)) else {
            return;
        };
        v.accept_kind(&kinds[at]);
        let kinds = v.kinds();
        let round = (0..kinds.len()).map(|i| (at + i) % kinds.len().max(1));
        match round.map(|i| &kinds[i]).find(|k| !k.is_done()) {
            Some(k) => r.show(k.name.clone()),
            None => self.close_review(),
        }
    }

    /// The marked photos are this species, or with `None` something still to be named.
    pub fn move_marked(&mut self, name: Option<Name>) {
        let (Some(r), Some(v)) = (&mut self.review, &mut self.viewer) else {
            return;
        };
        let frames: Vec<usize> = r.marked.drain().collect();
        v.rename_photos(&frames, name.as_ref());
        r.moving = false;
        r.typed.clear();
        r.large = None;
        if let Some(n) = name {
            r.given.retain(|g| *g != n);
            r.given.insert(0, n);
            r.given.truncate(6);
        }
        // A species with nothing left in it is gone.
        let kinds = v.kinds();
        if !kinds.iter().any(|k| r.is_at(k)) {
            match kinds.iter().find(|k| !k.is_done()) {
                Some(k) => r.show(k.name.clone()),
                None => self.close_review(),
            }
        }
    }

    /// Marks photo `i` as wrongly named, or not any more.
    pub fn mark_wrong(&mut self, i: usize) {
        if let Some(r) = &mut self.review
            && !r.marked.remove(&i)
        {
            r.marked.insert(i);
        }
    }

    /// Draws the page in place of the photo and its panels.
    pub(super) fn review_page(&mut self, ui: &mut Ui) {
        let (Some(mut r), Some(v)) = (self.review.take(), &mut self.viewer) else {
            return;
        };
        if r.sorted != v.sort_generation {
            r.sorted = v.sort_generation;
            r.marked.clear();
            r.large = None;
        }
        v.set_reviewing(true);
        let p = theme::current(ui.ctx());
        let kinds = v.kinds();
        let left = v.unnamed_rows().len();
        let mut act = None;
        let side = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::same(grid(2)));
        egui::Panel::left("review-species")
            .frame(side)
            .resizable(false)
            .exact_size(LIST)
            .show(ui, |ui| species_list(ui, &kinds, &r, left, &mut act));
        let Some(kind) = kinds.iter().find(|k| r.is_at(k)) else {
            self.review = Some(r);
            self.close_review();
            return;
        };
        egui::Panel::bottom("review-bar")
            .frame(side)
            .show(ui, |ui| {
                if r.moving {
                    choose_name(ui, v, &kinds, kind, &mut r, &mut act);
                } else {
                    bar(ui, kind, &mut r, &mut act);
                }
            });
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                if r.large.is_some() {
                    v.loupe(ui);
                    // The right button made it large, and brings all of them back.
                    if v.clicked.take().is_some_and(|(_, left)| !left) {
                        act = Some(Act::Large(None));
                    }
                    return;
                }
                let rect = ui.available_rect_before_wrap();
                let id = egui::Id::unique(&kind.name.common).value();
                match v.draw_kind(ui, rect, &kind.frames, &r.marked, r.faces, id) {
                    Some(t @ (Tile::Mark(i) | Tile::Twice(i))) => {
                        if !r.marked.remove(&i) {
                            r.marked.insert(i);
                        }
                        if matches!(t, Tile::Twice(_)) {
                            act = Some(Act::Large(Some(i)));
                        }
                    }
                    Some(Tile::Enlarge(i)) => act = Some(Act::Large(Some(i))),
                    None => {}
                }
            });
        if let Some(Act::Large(at)) = act {
            r.large = at;
            if let Some(i) = at {
                v.go(i);
                v.fit();
            }
        }
        self.review = Some(r);
        match act {
            Some(Act::Show(n)) => {
                if let Some(r) = &mut self.review {
                    r.show(n);
                }
            }
            Some(Act::Accept) => self.accept_species(),
            Some(Act::Move(name)) => self.move_marked(name),
            Some(Act::Close) => self.close_review(),
            Some(Act::Large(_)) | None => {}
        }
    }
}

impl Review {
    fn is_at(&self, k: &Kind) -> bool {
        self.at.as_ref().is_some_and(|n| k.is(n))
    }

    fn show(&mut self, name: Name) {
        self.at = Some(name);
        self.marked.clear();
        self.moving = false;
        self.large = None;
    }
}

/// Every species with its photos counted; green once it was looked over.
fn species_list(ui: &mut Ui, kinds: &[Kind], r: &Review, unnamed: usize, act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    ui.label(theme::title("Look over each species"));
    let done = kinds.iter().filter(|k| k.is_done()).count();
    ui.label(
        RichText::new(format!("{done} of {} done", kinds.len()))
            .small()
            .color(p.text2),
    );
    ui.add_space(UNIT);
    let below = 7.0 * UNIT;
    egui::ScrollArea::vertical()
        .max_height((ui.available_height() - below).max(10.0 * UNIT))
        .show(ui, |ui| {
            for k in kinds {
                ui.horizontal(|ui| {
                    let dot = if k.is_done() {
                        tokens::PICK
                    } else {
                        tokens::SUGGEST
                    };
                    state_dot(ui, Some(dot));
                    let all = thousands(k.frames.len());
                    let n = if k.new > 0 {
                        let words = format!("{} new  ·  {all}", thousands(k.new));
                        RichText::new(words).small().color(p.accent)
                    } else {
                        RichText::new(all).small().color(p.text2)
                    };
                    let b = Button::new(k.name.text())
                        .right_text(n)
                        .selected(r.is_at(k))
                        .truncate()
                        .min_size(Vec2::new(ui.available_width(), 3.5 * UNIT));
                    if ui.add(b).clicked() {
                        *act = Some(Act::Show(k.name.clone()));
                    }
                });
            }
        });
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        if ui
            .button("Close  (Esc)")
            .on_hover_text("What you changed is kept. Go on at any time.")
            .clicked()
        {
            *act = Some(Act::Close);
        }
        if unnamed > 0 {
            let words = format!("{unnamed} more without a name");
            ui.label(RichText::new(words).small().color(p.text2));
        }
    });
}

/// What can be done with the species shown, or with the photos marked.
fn bar(ui: &mut Ui, kind: &Kind, r: &mut Review, act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(5.0 * UNIT);
        ui.label(theme::title(kind.name.text()));
        let n = kind.frames.len();
        ui.label(
            RichText::new(format!(
                "{} photo{}",
                thousands(n),
                if n == 1 { "" } else { "s" }
            ))
            .color(p.text2),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let tall = Vec2::new(0.0, 4.0 * UNIT);
            if let Some(i) = r.large {
                let wrong = r.marked.contains(&i);
                if ui
                    .add(go_button(&p, "Back to all  (right-click or Space)").min_size(tall))
                    .clicked()
                {
                    *act = Some(Act::Large(None));
                }
                let mut mark = wrong;
                if ui.checkbox(&mut mark, "Wrong name").changed() && !r.marked.remove(&i) {
                    r.marked.insert(i);
                }
                return;
            }
            if r.marked.is_empty() {
                let words = format!("All {} right  (Enter)", kind.name.text());
                if ui.add(go_button(&p, &words).min_size(tall)).clicked() {
                    *act = Some(Act::Accept);
                }
                ui.label(
                    RichText::new("Click those that are something else. Right-click: larger.")
                        .color(p.text2),
                );
            } else {
                let m = r.marked.len();
                let words = format!(
                    "Give {} photo{} another name  (Enter)",
                    thousands(m),
                    if m == 1 { "" } else { "s" }
                );
                if ui.add(go_button(&p, &words).min_size(tall)).clicked() {
                    r.moving = true;
                }
                if ui.button("Clear").clicked() {
                    r.marked.clear();
                }
            }
            ui.checkbox(&mut r.faces, "Faces  (F)");
        });
    });
}

/// The right name for the photos marked: species of this shoot, or any other.
#[allow(clippy::many_single_char_names)] // as in the other windows
fn choose_name(
    ui: &mut Ui,
    v: &crate::viewer::Viewer,
    kinds: &[Kind],
    kind: &Kind,
    r: &mut Review,
    act: &mut Option<Act>,
) {
    let p = theme::current(ui.ctx());
    let m = r.marked.len();
    ui.horizontal(|ui| {
        ui.label(theme::title(match m {
            1 => "What is this?".to_owned(),
            m => format!("What are these {} photos?", thousands(m)),
        }));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Cancel").clicked() {
                r.moving = false;
            }
            if ui
                .button("I do not know")
                .on_hover_text(
                    "They go to “To name” in the same folder, to be named later or by an AI",
                )
                .clicked()
            {
                *act = Some(Act::Move(None));
            }
        });
    });
    let field = ui.add(
        egui::TextEdit::singleline(&mut r.typed)
            .hint_text("Type the species…")
            .char_limit(80)
            .desired_width(50.0 * UNIT),
    );
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Right name"));
    if r.typed.is_empty() && ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
    let mut names: Vec<Name> = Vec::new();
    let mut add = |n: &Name| {
        if !kind.is(n) && !names.contains(n) {
            names.push(n.clone());
        }
    };
    if r.typed.trim().is_empty() {
        // Given before, Imai's own next guesses for these photos, then what else was seen.
        r.given.iter().for_each(&mut add);
        for g in v.guesses_for(&r.marked) {
            add(&g);
        }
        for k in kinds {
            add(&k.name);
        }
        names.truncate(10);
    } else {
        let list = v.names.list.as_ref();
        let found = list.map(|l| l.search(&r.typed, 8)).unwrap_or_default();
        found.into_iter().for_each(&mut add);
        if let Some(own) = Name::typed(&r.typed)
            && !names
                .iter()
                .any(|n| n.common.eq_ignore_ascii_case(&own.common))
        {
            names.push(own);
        }
    }
    let known = |n: &Name| !n.group.is_empty();
    if field.lost_focus()
        && ui.input(|i| i.key_pressed(Key::Enter))
        && !r.typed.trim().is_empty()
        && let Some(n) = names.first().filter(|n| known(n))
    {
        *act = Some(Act::Move(Some(n.clone())));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.set_min_height(4.0 * UNIT);
        for n in &names {
            let text = if known(n) {
                RichText::new(n.text())
            } else {
                RichText::new(format!("“{}” as typed", n.common)).color(p.text2)
            };
            let b = ui.button(text);
            if b.on_hover_text(RichText::new(&n.scientific).italics())
                .clicked()
            {
                *act = Some(Act::Move(Some(n.clone())));
            }
        }
    });
}
