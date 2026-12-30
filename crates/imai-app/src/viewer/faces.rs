// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The face grid (T): every frame of a burst beside the others, each cut to the animal's face.
//! The user marks those to keep; Enter keeps them and rejects the rest, as one undoable step.
//! With the option on, it opens by itself at each burst that is not decided yet.

use std::collections::{HashMap, HashSet};

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{
    Align, Align2, Button, Color32, FontId, Layout, Pos2, Rect, RichText, Sense, TextureHandle,
    TextureOptions, Ui, UiBuilder, Vec2,
};
use imai_cull::book::{Decision, Edit};

use super::{Viewer, views::View};
use crate::closeup::Ask;
use crate::pipeline::Level;
use crate::session;
use crate::theme::{self, UNIT, tokens};

/// The bar below the faces.
const BAR: f32 = 6.0 * UNIT;
/// Faces are no smaller than this: more of them are scrolled through.
const LEAST: f32 = 17.0 * UNIT;
/// Nor larger, however few there are.
const LARGEST: f32 = 60.0 * UNIT;
/// Under a face: its name, and what stands out.
const CAPTION: f32 = 2.5 * UNIT;
/// Decoders for the faces.
pub(super) const WORKERS: usize = 3;

/// A face on the graphics card, and what it was cut from.
struct Face {
    ask: Ask,
    texture: TextureHandle,
}

/// The grid's state.
#[derive(Default)]
pub(super) struct Faces {
    /// The burst (its first photo's id) it was last opened or closed for.
    of: Option<usize>,
    /// Photos (ids) the user marked to keep.
    chosen: HashSet<usize>,
    /// Enter was pressed with nothing marked: once more rejects the burst.
    sure: bool,
    shown: HashMap<usize, Face>,
    asked: Vec<Ask>,
    /// Bring the photo in hand into view.
    follow: Option<usize>,
}

/// Columns and the side of a square tile for `n` of them in `room`, each with `below` under it.
pub(super) fn squares(n: usize, room: Vec2, gap: f32, below: f32) -> (usize, f32) {
    #[allow(clippy::cast_precision_loss)] // some tens of tiles
    let side = |cols: usize| {
        let rows = n.div_ceil(cols) as f32;
        let wide = (room.x - gap) / cols as f32 - gap;
        let tall = (room.y - gap) / rows - gap - below;
        (wide.min(tall), wide)
    };
    let best = (1..=n.max(1)).max_by(|&a, &b| side(a).0.total_cmp(&side(b).0).then(b.cmp(&a)));
    let cols = best.unwrap_or(1);
    let fits = side(cols).0;
    if fits >= LEAST {
        return (cols, fits.min(LARGEST));
    }
    // Too many: as many beside each other as there is room for, and a scroll bar.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a few
    let cols = (((room.x - gap) / (LEAST + gap)).floor().max(1.0) as usize).min(n.max(1));
    (cols, side(cols).1.max(UNIT))
}

impl Viewer {
    /// The burst of the photo in hand, as the filter shows it.
    fn face_frames(&mut self) -> Vec<usize> {
        let shown: HashSet<usize> = self.order().iter().copied().collect();
        let mut frames = self.analysis.burst_frames(self.cur);
        frames.retain(|j| shown.contains(j));
        frames
    }

    /// The burst in hand, by its first photo.
    fn burst_id(&self) -> Option<usize> {
        let first = *self.analysis.burst_frames(self.cur).first()?;
        self.lib.photos.get(first).map(|p| p.id)
    }

    /// T: the faces of this burst, or back to the photo in hand.
    pub fn toggle_faces(&mut self) {
        if self.shows_faces() {
            self.view = View::Single;
        } else if self.face_frames().len() >= 2 {
            self.open_faces();
        } else {
            self.note = Some("Face grid: this photo is not part of a burst".to_owned());
        }
    }

    /// Whether the face grid is open.
    pub fn shows_faces(&self) -> bool {
        matches!(self.view, View::Faces { .. })
    }

    fn open_faces(&mut self) {
        let frames = self.face_frames();
        self.faces.of = self.burst_id();
        self.faces.sure = false;
        // Those kept already are marked.
        let kept = frames.iter().filter_map(|&i| self.lib.photos.get(i));
        self.faces.chosen = kept
            .filter(|p| self.cull.decision(p) == Some(Decision::Pick))
            .map(|p| p.id)
            .collect();
        self.view = View::Faces { burst: self.cur };
    }

    /// With the option on, opens the grid at a burst that is not decided yet, once.
    pub(super) fn faces_tick(&mut self) {
        if !self.face_grid || !self.ready || self.reviewing || self.view != View::Single {
            return;
        }
        let here = self.burst_id();
        if here.is_none() || here == self.faces.of {
            return;
        }
        self.faces.of = here;
        let frames = self.face_frames();
        let open = |i: &usize| {
            let p = self.lib.photos.get(*i);
            p.is_some_and(|p| self.cull.decision(p).is_none())
        };
        if frames.len() >= 2 && frames.iter().any(open) {
            self.open_faces();
        }
    }

    /// Marks photo `i` to keep, or not, or the other way round.
    pub fn choose_face(&mut self, i: usize, keep: Option<bool>) {
        let Some(id) = self.lib.photos.get(i).map(|p| p.id) else {
            return;
        };
        self.faces.sure = false;
        if keep.unwrap_or(!self.faces.chosen.contains(&id)) {
            self.faces.chosen.insert(id);
        } else {
            self.faces.chosen.remove(&id);
        }
    }

    /// How many of the burst are marked, and how many there are.
    pub fn faces_chosen(&mut self) -> (usize, usize) {
        let frames = self.face_frames();
        let ids = frames.iter().filter_map(|&i| self.lib.photos.get(i));
        let n = ids.filter(|p| self.faces.chosen.contains(&p.id)).count();
        (n, frames.len())
    }

    /// Enter: keeps the frames marked, rejects the others, and goes on. With none marked it asks
    /// for a second time first.
    pub fn finish_faces(&mut self) {
        if self.faces_chosen().0 == 0 && !self.faces.sure {
            self.faces.sure = true;
            return;
        }
        self.decide_faces();
    }

    fn decide_faces(&mut self) {
        let frames = self.face_frames();
        let mut edits = Vec::new();
        let mut kept = 0;
        for &i in &frames {
            let Some(p) = self.lib.photos.get(i) else {
                continue;
            };
            let keep = self.faces.chosen.contains(&p.id);
            kept += usize::from(keep);
            let d = if keep {
                Decision::Pick
            } else {
                Decision::Reject
            };
            if self.cull.marks(p).decision != Some(d) {
                edits.push((i, (session::key(p), Edit::Decide(Some(d)))));
            }
        }
        // As the filmstrip stands now: once decided, the frames may leave it.
        let next = if self.by_group {
            self.after_in_groups(&frames)
        } else {
            self.after(&frames)
        };
        let next = self.onwards(next, &frames);
        for (i, _) in &edits {
            self.remember(*i, "faces");
        }
        let all = self.all_photos();
        self.apply_edits(edits.into_iter().map(|e| e.1).collect(), &all);
        self.note_decision(true);
        self.view = View::Single;
        if let Some(next) = next {
            self.go(next);
        }
        let words = match (kept, frames.len() - kept) {
            (0, n) => format!("Rejected all {n}"),
            (k, 0) => format!("Kept all {k}"),
            (k, n) => format!("Kept {k}, rejected {n}"),
        };
        self.flash(kept > 0, words);
    }

    /// Takes in faces that are ready and asks for those in `asks` that are not there. Up to
    /// `keep` others stay on the graphics card.
    pub(super) fn fetch_faces(&mut self, ctx: &egui::Context, asks: Vec<Ask>, keep: usize) {
        for part in self.face_parts.take() {
            let texture = ctx.load_texture(
                format!("face-{}", part.ask.id),
                egui::ImageData::Color(part.image),
                TextureOptions::LINEAR,
            );
            let face = Face {
                ask: part.ask,
                texture,
            };
            self.faces.shown.insert(face.ask.id, face);
        }
        if self.faces.asked != asks {
            let spare = self.faces.shown.len().saturating_sub(asks.len()) > keep;
            self.faces
                .shown
                .retain(|id, _| !spare || asks.iter().any(|a| a.id == *id));
            let missing = asks.iter().filter(|a| {
                let have = self.faces.shown.get(&a.id);
                have.is_none_or(|f| f.ask != **a)
            });
            self.face_parts.ask_all(missing.cloned().collect());
            self.faces.asked = asks;
        }
    }

    /// Whether every face of the grid is there in full detail (tests).
    pub fn faces_ready(&self) -> bool {
        let there = |a: &Ask| self.faces.shown.get(&a.id).is_some_and(|f| f.ask == *a);
        !self.faces.asked.is_empty() && self.faces.asked.iter().all(there)
    }

    /// Lets the pictures go while the grid is not shown.
    pub(super) fn forget_faces(&mut self) {
        if !self.faces.asked.is_empty() || !self.faces.shown.is_empty() {
            self.face_parts.forget();
            self.faces.shown.clear();
            self.faces.asked.clear();
        }
    }

    /// Draws the grid in `rect`; false if there is nothing to show.
    pub(super) fn face_grid_view(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let frames = self.face_frames();
        if frames.len() < 2 {
            self.view = View::Single;
            return false;
        }
        let gap = UNIT;
        let mut area = rect;
        area.max.y -= BAR;
        let (cols, side) = squares(frames.len(), area.size(), gap, CAPTION);
        let px = side * ui.ctx().pixels_per_point();
        let asks = frames
            .iter()
            .filter_map(|&i| {
                let full = super::views::upright_size(self.lib.photos.get(i)?)?;
                self.cut_part(i, full, Vec2::splat(px.round()), true)
            })
            .collect();
        self.fetch_faces(ui.ctx(), asks, 0);
        let star = self.star(self.cur);
        let follow = self.faces.follow != Some(self.cur);
        self.faces.follow = Some(self.cur);
        let mut tiles = Vec::with_capacity(frames.len());
        let mut clicked = None;
        let mut inner = ui.new_child(UiBuilder::new().max_rect(area));
        egui::ScrollArea::vertical()
            .id_salt("face-grid")
            .auto_shrink(false)
            .show(&mut inner, |ui| {
                #[allow(clippy::cast_precision_loss)] // some tens of tiles
                let (wide, rows) = (cols as f32, frames.len().div_ceil(cols) as f32);
                let step = Vec2::new(side + gap, side + CAPTION + gap);
                let need = Vec2::new(wide * step.x + gap, rows * step.y + gap);
                let room = need.max(ui.available_size());
                let (all, _) = ui.allocate_exact_size(room, Sense::hover());
                let left = (all.width() - wide * step.x - gap).max(0.0) / 2.0;
                let top = (all.height() - rows * step.y - gap).max(0.0) / 2.0;
                for (n, &i) in frames.iter().enumerate() {
                    #[allow(clippy::cast_precision_loss)]
                    let at = Vec2::new((n % cols) as f32 * step.x, (n / cols) as f32 * step.y);
                    let min = all.min + Vec2::new(left + gap, top + gap) + at;
                    let t = Rect::from_min_size(min, Vec2::new(side, side + CAPTION));
                    if follow && i == self.cur {
                        ui.scroll_to_rect(t.expand(gap), None);
                    }
                    tiles.push((i, t));
                    if self.face_tile(ui, i, t, star == Some(i)) {
                        clicked = Some(i);
                    }
                }
            });
        self.view_tiles = tiles;
        if let Some(i) = clicked {
            self.go(i);
            self.choose_face(i, None);
        }
        let bar = Rect::from_min_max(Pos2::new(rect.min.x, area.max.y), rect.max);
        self.face_bar(ui, bar);
        true
    }

    /// One face; whether it was clicked.
    fn face_tile(&mut self, ui: &Ui, i: usize, t: Rect, star: bool) -> bool {
        let Some(photo) = self.lib.photos.get(i) else {
            return false;
        };
        let (id, name) = (photo.id, photo.name.clone());
        let p = theme::current(ui.ctx());
        let chosen = self.faces.chosen.contains(&id);
        let any = !self.faces.chosen.is_empty();
        let words = if chosen { "Keep" } else { "Do not keep" };
        let response = ui.interact(t, ui.scope_id().with(("face", id)), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::CheckBox,
                true,
                chosen,
                format!("{words} {name}"),
            )
        });
        let tp = ui.painter_at(t.expand(3.0));
        let round = CornerRadius::same(tokens::RADIUS / 2);
        let pic = Rect::from_min_size(t.min, Vec2::splat(t.width()));
        tp.rect_filled(pic, round, p.surface);
        // Once some are marked, the others step back.
        let tint = if any && !chosen && !response.hovered() {
            Color32::from_gray(175)
        } else {
            Color32::WHITE
        };
        self.paint_face(
            &tp.with_clip_rect(pic.intersect(tp.clip_rect())),
            id,
            pic,
            tint,
        );
        let line = if chosen {
            Some(Stroke::new(3.0, tokens::PICK))
        } else if response.hovered() {
            Some(Stroke::new(1.0, p.text2))
        } else {
            None
        };
        if let Some(l) = line {
            tp.rect_stroke(pic, round, l, StrokeKind::Middle);
        }
        if chosen {
            let c = pic.left_top() + Vec2::splat(2.0 * UNIT);
            tp.circle_filled(c, 1.25 * UNIT, tokens::PICK);
            super::flash::tick(&tp, c, 0.6 * UNIT, Color32::BLACK);
        }
        let y = t.max.y - CAPTION / 2.0;
        let font = FontId::proportional(tokens::SIZE_SMALL);
        let ink = if i == self.cur { p.accent } else { p.text2 };
        let short = name.rsplit_once('.').map_or(name.as_str(), |(n, _)| n);
        let left = Pos2::new(t.min.x + 2.0, y);
        tp.text(left, Align2::LEFT_CENTER, short, font.clone(), ink);
        let soft = self.analysis.place(i).is_some_and(|a| a.marks.soft);
        let (says, ink) = match (star, soft) {
            (true, _) => ("★ Best", tokens::SUGGEST),
            (false, true) => ("Soft", p.text2),
            _ => ("", p.text2),
        };
        let right = Pos2::new(t.max.x - 2.0, y);
        tp.text(right, Align2::RIGHT_CENTER, says, font, ink);
        if i == self.cur {
            let under = Rect::from_min_max(Pos2::new(t.min.x, t.max.y - 2.0), t.max);
            tp.rect_filled(under, CornerRadius::ZERO, p.accent);
        }
        response.clicked()
    }

    /// The face in full detail once it is there, until then the same part of the thumbnail.
    pub(super) fn paint_face(
        &mut self,
        painter: &egui::Painter,
        id: usize,
        pic: Rect,
        tint: Color32,
    ) {
        let ask = self.faces.asked.iter().find(|a| a.id == id);
        let (texture, uv) = match (self.faces.shown.get(&id), ask) {
            (Some(f), Some(a)) if near(&f.ask.area, &a.area) => {
                (Some(f.texture.clone()), [0.0, 0.0, 1.0, 1.0])
            }
            (_, Some(a)) => {
                let t = self.textures.get((id, Level::Screen));
                (t.or_else(|| self.textures.get((id, Level::Thumb))), a.area)
            }
            _ => (None, [0.0; 4]),
        };
        if let Some(t) = texture {
            let [x0, y0, x1, y1] = uv;
            let uv = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
            // A whole animal may be cut wider or higher than the tile: it keeps its shape.
            let full = t.resolution_vec2() * uv.size();
            let size = full * (pic.width() / full.x.max(full.y).max(1.0));
            let at = Rect::from_center_size(pic.center(), size);
            painter.image(t.id(), at, uv, tint);
            self.painted.push(id);
        } else {
            painter.text(
                pic.center(),
                Align2::CENTER_CENTER,
                "Loading…",
                FontId::proportional(tokens::SIZE_SMALL),
                theme::current(painter.ctx()).text2,
            );
        }
    }

    /// What Enter does, and the way out.
    fn face_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let p = theme::current(ui.ctx());
        ui.painter().rect_filled(bar, CornerRadius::ZERO, p.surface);
        let (chosen, n) = self.faces_chosen();
        let mut inner = ui.new_child(
            UiBuilder::new()
                .max_rect(bar.shrink2(Vec2::new(2.0 * UNIT, UNIT)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        let ui = &mut inner;
        let words = match chosen {
            0 if self.faces.sure => format!("Reject all {n}? Enter again"),
            0 => format!("Reject all {n}  (Enter twice)"),
            k if k == n => format!("Keep all {n}  (Enter)"),
            k => format!("Keep {k}, reject {}  (Enter)", n - k),
        };
        let fill = match chosen {
            0 if self.faces.sure => Some(tokens::REJECT),
            0 => None,
            _ => Some(tokens::PICK),
        };
        let button = match fill {
            Some(c) => Button::new(RichText::new(words).strong().color(Color32::BLACK)).fill(c),
            None => Button::new(words),
        };
        let done = ui.add(button.min_size(Vec2::new(0.0, 4.0 * UNIT)));
        if done.clicked() {
            self.finish_faces();
            return;
        }
        if ui
            .button("One by one  (T)")
            .on_hover_text("Close the grid and look at this burst photo by photo")
            .clicked()
        {
            self.toggle_faces();
            return;
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let what = format!("Burst of {n}");
            ui.label(RichText::new(what).strong());
            let tell = if chosen == 0 {
                "Click the faces to keep".to_owned()
            } else {
                format!("{chosen} to keep")
            };
            ui.label(RichText::new(tell).color(p.text2));
        });
    }
}

/// The same part of the photo but for a hair: the window grew a little.
fn near(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_faces_are_as_large_as_the_room_allows_and_never_tiny() {
        let room = Vec2::new(1200.0, 700.0);
        let (cols, side) = squares(8, room, 8.0, 20.0);
        assert_eq!(cols, 4);
        assert!(side > 250.0 && side <= 300.0, "{side}");
        assert_eq!(squares(1, room, 8.0, 20.0), (1, LARGEST));
        // A long burst is scrolled through.
        let (cols, side) = squares(200, room, 8.0, 20.0);
        assert!(side >= LEAST && cols >= 7, "{cols} {side}");
        // No room at all is no reason to fail.
        assert!(squares(5, Vec2::ZERO, 8.0, 20.0).0 >= 1);
        assert_eq!(squares(0, room, 8.0, 20.0).0, 1);
    }
}
