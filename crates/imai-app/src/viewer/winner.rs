// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Two at a time: the best of the burst so far on the left, the next on the right. The better one
//! stays, so every photo is looked at once and nobody goes back. At the end the one left is kept,
//! with those kept on the way, and the rest of the burst is rejected, as one undoable step.
//! Frames decided before are not asked about, and stay as they are.

use std::collections::HashSet;

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{
    Align, Align2, Button, Color32, FontId, Layout, Pos2, Rect, RichText, Sense, Ui, UiBuilder,
    Vec2,
};

use super::Viewer;
use super::views::View;
use crate::pipeline::Level;
use crate::theme::{self, UNIT, tokens};

/// The words above, and the buttons below.
const TOP: f32 = 4.0 * UNIT;
const BAR: f32 = 7.0 * UNIT;
/// Photos after the next whose faces are made ready.
const AHEAD: usize = 4;
/// Faces kept beside those, to go back to.
const SPARE: usize = 6;
/// A click this soon after the pictures changed was meant for the ones before.
const SEEN: std::time::Duration = std::time::Duration::from_millis(150);

/// What the user says about the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Better {
    /// The best so far stays.
    Left,
    /// The next one takes its place.
    Right,
    /// Both are kept; the next one is compared on.
    Both,
}

/// Where a comparison stands, by photo ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Stand {
    /// The best so far.
    best: Option<usize>,
    /// Those that lost.
    out: HashSet<usize>,
    /// Those kept on the way.
    kept: HashSet<usize>,
}

/// The comparison under way.
#[derive(Default)]
pub(super) struct Winner {
    now: Stand,
    /// How it stood before each answer, and the photo (id) that was compared.
    before: Vec<(Stand, usize)>,
    /// The whole photos are shown, not the faces.
    whole: bool,
    /// X was pressed at this photo (index): once more rejects the burst.
    sure: Option<usize>,
}

impl Viewer {
    /// Whether two frames are being compared.
    pub fn shows_winner(&self) -> bool {
        matches!(self.view, View::Winner { .. })
    }

    fn id_of(&self, i: usize) -> Option<usize> {
        self.lib.photos.get(i).map(|p| p.id)
    }

    /// The frames of the burst without a decision: those it is between.
    fn open_frames(&mut self) -> Vec<usize> {
        let mut frames = self.burst_here();
        frames.retain(|&i| self.is_open(i));
        frames
    }

    /// Begins with the first two frames that are open.
    pub(super) fn open_winner(&mut self) {
        let frames = self.open_frames();
        if frames.len() < 2 {
            return;
        }
        let whole = self.winner.whole;
        self.winner = Winner {
            now: Stand {
                best: self.id_of(frames[0]),
                ..Stand::default()
            },
            whole,
            ..Winner::default()
        };
        self.view = View::Winner { burst: self.cur };
        if let Some((_, next)) = self.the_two()
            && next != self.cur
        {
            self.go(next);
        }
    }

    /// Frames still to be compared, in order from the one in hand on.
    fn not_compared(&mut self) -> Vec<usize> {
        let w = self.winner.now.clone();
        let cur = self.cur;
        let mut frames = self.open_frames();
        frames.retain(|&i| {
            self.id_of(i).is_some_and(|id| {
                Some(id) != w.best && !w.out.contains(&id) && !w.kept.contains(&id)
            })
        });
        frames.sort_by_key(|&i| (i < cur, i));
        frames
    }

    /// The best so far and the one to compare it with: the photo in hand, if it is not the best
    /// one (one that lost may be tried again), else the next that was not compared yet.
    pub fn the_two(&mut self) -> Option<(usize, usize)> {
        if !self.shows_winner() {
            return None;
        }
        let w = &self.winner.now;
        let (id, kept) = (w.best?, w.kept.clone());
        let frames = self.open_frames();
        let best = frames
            .iter()
            .copied()
            .find(|&i| self.id_of(i) == Some(id))?;
        let here = self.cur;
        let again = here != best
            && frames.contains(&here)
            && self.id_of(here).is_some_and(|id| !kept.contains(&id));
        if again {
            return Some((best, here));
        }
        let next = self.not_compared().first().copied()?;
        Some((best, next))
    }

    /// How many were compared, and how many there are to compare with the first.
    pub fn compared(&mut self) -> (usize, usize) {
        let all = self.open_frames().len();
        let left = self.not_compared().len();
        (all.saturating_sub(1 + left), all.saturating_sub(1))
    }

    /// The user's answer. After the last one the burst is decided and the next comes.
    pub fn better(&mut self, which: Better) {
        let Some((best, next)) = self.the_two() else {
            return;
        };
        let (Some(best), Some(id)) = (self.id_of(best), self.id_of(next)) else {
            return;
        };
        let w = &mut self.winner;
        w.sure = None;
        w.before.push((w.now.clone(), id));
        w.now.out.remove(&id);
        match which {
            Better::Left => {
                w.now.out.insert(id);
            }
            Better::Right => {
                w.now.out.insert(best);
                w.now.best = Some(id);
            }
            Better::Both => {
                w.now.kept.insert(best);
                w.now.best = Some(id);
            }
        }
        if let Some(&on) = self.not_compared().first() {
            self.go(on);
            return;
        }
        let frames = self.open_frames();
        let mut keep = self.winner.now.kept.clone();
        keep.extend(self.winner.now.best);
        self.decide_burst(&frames, &keep, "winner");
    }

    /// Takes the last answer back; false if there is none.
    pub fn better_back(&mut self) -> bool {
        let Some((stand, id)) = self.winner.before.pop() else {
            return false;
        };
        self.winner.now = stand;
        self.winner.sure = None;
        if let Some(i) = self.lib.photos.iter().position(|p| p.id == id) {
            self.go(i);
        }
        true
    }

    /// Whether there is an answer to take back.
    pub fn can_go_back_in_winner(&self) -> bool {
        !self.winner.before.is_empty()
    }

    /// X: none of them. The first time it asks; the second time the burst is rejected, but for
    /// those kept on the way.
    pub fn none_wins(&mut self) {
        if self.winner.sure != Some(self.cur) {
            self.winner.sure = Some(self.cur);
            return;
        }
        let frames = self.open_frames();
        let keep = self.winner.now.kept.clone();
        self.decide_burst(&frames, &keep, "winner");
    }

    /// Z: the whole photos, or the faces again.
    pub fn toggle_winner_whole(&mut self) {
        self.winner.whole = !self.winner.whole;
    }

    /// The photos to decode for it, the two on screen first.
    pub(super) fn winner_photos(&mut self) -> Vec<usize> {
        let Some((best, next)) = self.the_two() else {
            return Vec::new();
        };
        let mut all = vec![best, next];
        let more = self.not_compared();
        all.extend(more.into_iter().filter(|i| *i != next).take(AHEAD));
        all
    }

    /// Draws it in `rect`; false (and back to one photo) if there is nothing to compare.
    pub(super) fn winner_view(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let Some((best, next)) = self.the_two() else {
            self.view = View::Single;
            return false;
        };
        let p = theme::current(ui.ctx());
        let gap = UNIT;
        let wide = ((rect.width() - 3.0 * gap) / 2.0).max(UNIT);
        let high = (rect.height() - TOP - BAR - gap).max(UNIT);
        let model = (Vec2::new(wide, high) * ui.ctx().pixels_per_point()).round();
        let whole = self.winner.whole;
        let asks = if whole {
            Vec::new()
        } else {
            let all = self.winner_photos();
            all.into_iter()
                .filter_map(|i| self.ask_look(i, model))
                .collect()
        };
        self.fetch_faces(ui.ctx(), asks, SPARE);
        let frames = self.burst_here();
        let mut answer = None;
        let mut tiles = Vec::new();
        for (n, (i, title, label, ink)) in [
            (best, "The best so far", "This one stays", tokens::PICK),
            (next, "The next", "This one is better", p.accent),
        ]
        .into_iter()
        .enumerate()
        {
            #[allow(clippy::cast_precision_loss)] // two
            let x = rect.min.x + gap + n as f32 * (wide + gap);
            let pic = Rect::from_min_size(Pos2::new(x, rect.min.y + TOP), Vec2::new(wide, high));
            let r = ui.interact(pic, ui.scope_id().with(("winner", n)), Sense::click());
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{title}, picture"))
            });
            let painter = ui.painter_at(pic);
            painter.rect_filled(pic, CornerRadius::ZERO, p.surface);
            if whole {
                self.paint_whole(&painter, i, pic);
            } else {
                self.paint_look(&painter, i, pic, model);
            }
            let on = r.hovered();
            let line = Stroke::new(if on { 3.0 } else { 1.5 }, ink);
            ui.painter()
                .rect_stroke(pic, CornerRadius::same(2), line, StrokeKind::Outside);
            let y = rect.min.y + TOP / 2.0;
            let top = ui.painter_at(Rect::from_min_size(
                Pos2::new(x, rect.min.y),
                Vec2::new(wide, TOP),
            ));
            top.text(
                Pos2::new(x, y),
                Align2::LEFT_CENTER,
                title,
                theme::semibold(tokens::SIZE_BODY),
                p.text,
            );
            let at = frames.iter().position(|&j| j == i).unwrap_or(0) + 1;
            top.text(
                Pos2::new(x + wide, y),
                Align2::RIGHT_CENTER,
                format!("Photo {at} of {} · {}", frames.len(), self.face_in_words(i)),
                FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
            tiles.push((i, pic));
            let seen = self.looked_at_for() >= SEEN;
            let (this, other) = if n == 0 {
                (Better::Left, Better::Right)
            } else {
                (Better::Right, Better::Left)
            };
            if r.clicked() && seen {
                answer = Some(this);
            } else if r.secondary_clicked() && seen && self.mouse_culls {
                // Rejected, so the other one it is.
                answer = Some(other);
            }
            let turned = if on {
                ui.input(|i| i.smooth_scroll_delta.y)
            } else {
                0.0
            };
            if turned.abs() > 0.0 && !whole {
                self.zoom_looks(turned);
            }
            r.on_hover_text(format!("{label} (click). Wheel: closer, for both."));
        }
        self.view_tiles = tiles;
        let bar = Rect::from_min_max(Pos2::new(rect.min.x, rect.max.y - BAR), rect.max);
        answer = self.winner_bar(ui, bar).or(answer);
        if let Some(a) = answer {
            self.better(a);
        }
        true
    }

    /// The whole photo in `pic`.
    fn paint_whole(&mut self, painter: &egui::Painter, i: usize, pic: Rect) {
        let Some(id) = self.id_of(i) else { return };
        let t = self.textures.get((id, Level::Screen));
        let Some(t) = t.or_else(|| self.textures.get((id, Level::Thumb))) else {
            super::closeup::still_loading(painter, pic);
            return;
        };
        let size = t.resolution_vec2();
        let k = (pic.width() / size.x).min(pic.height() / size.y);
        let at = Rect::from_center_size(pic.center(), size * k);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        painter.image(t.id(), at, uv, Color32::WHITE);
        self.painted.push(id);
    }

    /// The answers as buttons, how far it is, and the way out.
    fn winner_bar(&mut self, ui: &mut Ui, bar: Rect) -> Option<Better> {
        let p = theme::current(ui.ctx());
        ui.painter().rect_filled(bar, CornerRadius::ZERO, p.surface);
        let (done, all) = self.compared();
        let mut answer = None;
        let mut inner = ui.new_child(
            UiBuilder::new()
                .max_rect(bar.shrink2(Vec2::new(UNIT, UNIT)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let ui = &mut inner;
        let high = Vec2::new(0.0, 4.5 * UNIT);
        let dark = |t: &str| RichText::new(t.to_owned()).strong().color(Color32::BLACK);
        let stays = Button::new(dark("←  This one stays")).fill(tokens::PICK);
        if ui.add(stays.min_size(high)).clicked() {
            answer = Some(Better::Left);
        }
        if ui.add(Button::new("↑  Keep both").min_size(high)).clicked() {
            answer = Some(Better::Both);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let better = Button::new(dark("This one is better  →")).fill(p.accent);
            if ui.add(better.min_size(high)).clicked() {
                answer = Some(Better::Right);
            }
            if ui
                .button("One by one")
                .on_hover_text("Esc: this burst photo by photo")
                .clicked()
            {
                self.view = View::Single;
            }
            let words = if self.winner.whole {
                "Faces  (Z)"
            } else {
                "Whole photos  (Z)"
            };
            if ui.button(words).clicked() {
                self.toggle_winner_whole();
            }
            let none = if self.winner.sure == Some(self.cur) {
                let words = if self.winner.now.kept.is_empty() {
                    "Reject all? X again"
                } else {
                    "Reject the rest? X again"
                };
                Button::new(dark(words)).fill(tokens::REJECT)
            } else {
                Button::new("None  (X)")
            };
            if ui.add(none).clicked() {
                self.none_wins();
            }
            let back = ui.add_enabled(!self.winner.before.is_empty(), Button::new("Back"));
            if back.on_hover_text("Backspace or Ctrl+Z").clicked() {
                self.better_back();
            }
            ui.label(RichText::new(format!("{done} of {all} compared")).color(p.text2));
        });
        // What one of the other buttons did is not answered as well.
        answer.filter(|_| self.shows_winner())
    }
}
