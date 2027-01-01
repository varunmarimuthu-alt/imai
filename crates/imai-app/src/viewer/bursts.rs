// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the window changes to when the photo in hand is part of a burst, as the user chose: the
//! faces before, now and next beside the photo; the faces of the burst in a row; two at a time
//! ([`super::winner`]); or all at once with a shortlist ([`super::faces`]). Single shots, and
//! anyone who chose the filmstrip, see none of it.

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Ui, UiBuilder, Vec2};
use imai_cull::book::Decision;

use super::Viewer;
use super::views::View;
use crate::settings::BurstView;
use crate::theme::{self, UNIT, tokens};

/// Less of a difference in sharpness (of 100) than this is none to the eye.
const SAME: i16 = 5;
/// Faces kept on the graphics card beside those asked for.
const SPARE: usize = 24;
/// How much smaller the other faces of the row are than the one in hand.
const SMALLER: f32 = 0.78;
/// Words under a face.
const CAPTION: f32 = 2.5 * UNIT;
/// The bars of sharpness.
const BARS: f32 = 3.0 * UNIT;

/// The burst in hand as the filter shows it, and what it was worked out from.
#[derive(Default)]
pub(super) struct Shown {
    of: Option<(usize, u64, u64)>,
    frames: Vec<usize>,
}

impl Viewer {
    /// The burst of the photo in hand, as the filter shows it; empty for a single shot.
    pub fn burst_here(&mut self) -> Vec<usize> {
        // Brings `order_times` up to date.
        self.order();
        let of = Some((self.cur, self.order_times, self.sort_generation));
        if self.burst_shown.of != of {
            let mut frames = self.analysis.burst_frames(self.cur);
            if !frames.is_empty() {
                let shown: std::collections::HashSet<usize> = self.order.iter().copied().collect();
                frames.retain(|j| shown.contains(j));
            }
            self.burst_shown = Shown { of, frames };
        }
        self.burst_shown.frames.clone()
    }

    /// What a burst is looked at with.
    pub fn burst_view(&self) -> BurstView {
        self.burst_view
    }

    /// Changes what a burst is looked at with: at once, if one is on screen.
    pub fn set_burst_view(&mut self, to: BurstView) {
        if self.burst_view == to {
            return;
        }
        self.burst_view = to;
        self.faces.of = None;
        if self.shows_faces() || self.shows_winner() {
            self.view = View::Single;
        }
    }

    /// The photo in hand is one of a burst, and bursts are looked at with `view`.
    fn is_on(&mut self, view: BurstView) -> bool {
        self.burst_view == view && self.ready && !self.reviewing && self.burst_here().len() >= 2
    }

    /// The faces before, now and next are beside the photo.
    pub fn neighbours_on(&mut self) -> bool {
        self.is_on(BurstView::Neighbours)
    }

    /// The row of faces is where the filmstrip is otherwise.
    pub fn ribbon_on(&mut self) -> bool {
        self.is_on(BurstView::Ribbon)
    }

    /// Faces are cut out for something other than the grid.
    pub(super) fn wants_faces(&mut self) -> bool {
        self.shows_winner() || self.ribbon_on()
    }

    /// Opens the grid or the comparison by itself at a burst that is not decided yet, once.
    pub(super) fn burst_tick(&mut self) {
        let view = self.burst_view;
        if !matches!(view, BurstView::Winner | BurstView::Shortlist)
            || !self.ready
            || self.reviewing
            || self.view != View::Single
        {
            return;
        }
        let here = self.burst_id();
        if here.is_none() || here == self.faces.of {
            return;
        }
        self.faces.of = here;
        let frames = self.burst_here();
        let open = frames.iter().filter(|&&i| self.is_open(i)).count();
        if view == BurstView::Shortlist && frames.len() >= 2 && open > 0 {
            self.open_faces();
        } else if view == BurstView::Winner && open >= 2 {
            self.open_winner();
        }
    }

    /// How sharp photo `i`'s face is beside that of photo `than`, in words.
    fn beside(&self, i: usize, than: usize) -> (&'static str, Color32) {
        let quiet = tokens::SUGGEST;
        let sharp = |i: usize| self.quality(i).and_then(|q| q.1.sharpness);
        let looked = |i: usize| self.assessed(i).is_some_and(|a| a.closer_tried);
        if !looked(i) || !looked(than) {
            return ("Measuring…", Color32::GRAY);
        }
        match (sharp(i), sharp(than)) {
            (Some(a), Some(b)) => match i16::from(a) - i16::from(b) {
                d if d >= SAME => ("Sharper than this one", tokens::PICK),
                d if d <= -SAME => ("Less sharp than this one", quiet),
                _ => ("As sharp as this one", Color32::GRAY),
            },
            _ => ("No face to compare", Color32::GRAY),
        }
    }

    fn decision_line(&self, i: usize) -> Option<Stroke> {
        let d = self.cull.decision(self.lib.photos.get(i)?)?;
        Some(Stroke::new(
            3.0,
            match d {
                Decision::Pick => tokens::PICK,
                Decision::Reject => tokens::REJECT,
            },
        ))
    }

    /// The Close-up with the face before it above, and the next below: the next one is in view
    /// before the user turns to it. Returns the photo clicked on.
    #[allow(clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn neighbours_panel(&mut self, ui: &mut Ui) -> Option<usize> {
        let p = theme::current(ui.ctx());
        let area = ui.available_rect_before_wrap();
        let frames = self.burst_here();
        let at = frames.iter().position(|&i| i == self.cur)?;
        let line = tokens::SIZE_SMALL * 1.5 + ui.spacing().item_spacing.y;
        // Half of the height for the one in hand, the rest for the two others.
        let now = (area.height() * 0.5).min(area.width() + line).round();
        let side = ((area.height() - now) / 2.0 - UNIT).clamp(UNIT, area.width());
        let middle = Rect::from_min_size(
            Pos2::new(area.min.x, area.min.y + side + UNIT),
            Vec2::new(area.width(), now),
        );
        ui.scope_builder(UiBuilder::new().max_rect(middle), |ui| {
            self.closeup_panel(ui);
        });
        // As the one in hand: its part is made ahead, and shown here as it is.
        let model = Vec2::new(area.width(), (now - line).max(UNIT));
        let shape = model * (side / model.y).min(area.width() * 0.6 / model.x);
        let mut clicked = None;
        let before = at.checked_sub(1).and_then(|n| frames.get(n)).copied();
        let next = frames.get(at + 1).copied();
        for (i, top, title, key) in [
            (before, area.min.y, "Before", "←"),
            (next, middle.max.y + UNIT, "Next", "→"),
        ] {
            let pic = Rect::from_min_size(Pos2::new(area.min.x, top), shape);
            let painter = ui.painter_at(area);
            let Some(i) = i else {
                let words = if title == "Next" {
                    "This is the last of the burst"
                } else {
                    "This is the first of the burst"
                };
                let font = FontId::proportional(tokens::SIZE_SMALL);
                painter.text(pic.left_center(), Align2::LEFT_CENTER, words, font, p.text2);
                continue;
            };
            let n = frames.iter().position(|&j| j == i).unwrap_or(0) + 1;
            let whole = Rect::from_min_size(pic.min, Vec2::new(area.width(), shape.y));
            let r = ui.interact(whole, ui.scope_id().with(("near", title)), Sense::click());
            r.widget_info(|| {
                let text = format!("{title}: photo {n} of {}", frames.len());
                egui::WidgetInfo::labeled(egui::Role::Button, true, text)
            });
            self.paint_look(&painter, i, pic, model * ui.ctx().pixels_per_point());
            if let Some(l) = self.decision_line(i) {
                let round = CornerRadius::same(tokens::RADIUS / 2);
                painter.rect_stroke(pic, round, l, StrokeKind::Inside);
            }
            let (says, ink) = self.beside(i, self.cur);
            let ink = if ink == Color32::GRAY { p.text2 } else { ink };
            let x = pic.max.x + 1.5 * UNIT;
            let wide = (area.max.x - x).max(UNIT);
            let step = tokens::SIZE_BODY * 1.5;
            for (row, text, size, ink) in [
                (0.0, title.to_owned(), tokens::SIZE_SMALL, p.text2),
                (1.0, format!("Photo {n}  {key}"), tokens::SIZE_BODY, p.text),
                (2.0, says.to_owned(), tokens::SIZE_SMALL, ink),
            ] {
                let g = painter.layout(text, FontId::proportional(size), ink, wide);
                let y = pic.center().y + (row - 1.5) * step;
                painter.galley(Pos2::new(x, y), g, ink);
            }
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(i);
            }
        }
        ui.advance_cursor_after_rect(area);
        clicked
    }

    /// The faces of the burst in a row, the one in hand large in the middle, and under them how
    /// sharp each face of the burst is. Returns the photo clicked on.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, left to right
    pub fn ribbon(&mut self, ui: &mut Ui, reduced_motion: bool) -> Option<usize> {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.surface);
        let frames = self.burst_here();
        let at = frames.iter().position(|&i| i == self.cur)?;
        let big = (rect.height() - CAPTION - BARS - 2.0 * UNIT).max(4.0 * UNIT);
        let small = (big * SMALLER).round();
        let step = small + UNIT;
        #[allow(clippy::cast_precision_loss)] // some tens of photos
        let place = |n: usize| n as f32;
        let to = place(at);
        if reduced_motion || (to - self.ribbon_at).abs() > 4.0 {
            self.ribbon_at = to;
        } else if (to - self.ribbon_at).abs() > 0.01 {
            self.ribbon_at += (to - self.ribbon_at) * 0.35;
            ui.ctx().request_repaint();
        } else {
            self.ribbon_at = to;
        }
        let glide = (to - self.ribbon_at) * step;
        let middle = Pos2::new(rect.center().x, rect.min.y + UNIT + big / 2.0);
        let model = Vec2::splat(big * ui.ctx().pixels_per_point()).round();
        let most = ((rect.width() / 2.0) / step).ceil().max(0.0);
        let mut clicked = None;
        let mut asks = Vec::new();
        let mut tiles = Vec::new();
        for (n, &i) in frames.iter().enumerate() {
            let off = place(n) - to;
            if off.abs() > most + 1.0 {
                continue;
            }
            let here = i == self.cur;
            let side = if here { big } else { small };
            let x = middle.x + off * step + off.signum() * (big - small) / 2.0 * f32::from(!here);
            let pic = Rect::from_center_size(Pos2::new(x + glide, middle.y), Vec2::splat(side));
            tiles.push((i, pic));
            // The Close-up's pictures do for both; only the others are cut out here.
            if !self.has_part(i) {
                asks.push((off.abs() + f32::from(off < 0.0) * 0.5, i));
            }
            let name = format!("Photo {} of {}", n + 1, frames.len());
            let r = ui.interact(
                pic.intersect(rect),
                ui.scope_id().with(("ribbon", i)),
                Sense::click(),
            );
            r.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, here, name.clone())
            });
            let tp = painter.with_clip_rect(pic.intersect(rect));
            tp.rect_filled(pic, CornerRadius::ZERO, p.bg);
            self.paint_look(&tp, i, pic, model);
            let line = self.decision_line(i);
            if let Some(l) = line {
                painter.rect_stroke(pic, CornerRadius::same(2), l, StrokeKind::Inside);
            }
            if here {
                let l = Stroke::new(2.0, p.accent);
                painter.rect_stroke(pic, CornerRadius::same(2), l, StrokeKind::Outside);
            }
            let (words, ink) = if here {
                let soft = self.analysis.place(i).is_some_and(|a| a.marks.soft);
                (
                    format!("{}{}", n + 1, if soft { "  soft" } else { "" }),
                    p.accent,
                )
            } else {
                let (w, ink) = self.beside(i, self.cur);
                let short = match w {
                    "Sharper than this one" => "  sharper",
                    "Less sharp than this one" => "  less sharp",
                    _ => "",
                };
                (format!("{}{short}", n + 1), ink)
            };
            let ink = if ink == Color32::GRAY { p.text2 } else { ink };
            painter.text(
                Pos2::new(pic.center().x, rect.min.y + UNIT + big + CAPTION / 2.0),
                Align2::CENTER_CENTER,
                words,
                FontId::proportional(tokens::SIZE_SMALL),
                ink,
            );
            if r.clicked() {
                clicked = Some(i);
            }
        }
        self.visible = tiles.iter().map(|t| t.0).collect();
        // The nearest first, those to come before those behind.
        asks.sort_by(|a, b| a.0.total_cmp(&b.0));
        let asks = asks
            .into_iter()
            .filter_map(|(_, i)| self.ask_look(i, model));
        let asks = asks.collect();
        self.fetch_faces(ui.ctx(), asks, SPARE);
        let bars = Rect::from_min_max(
            Pos2::new(rect.min.x + 2.0 * UNIT, rect.max.y - BARS),
            Pos2::new(rect.max.x - 2.0 * UNIT, rect.max.y - UNIT / 2.0),
        );
        if let Some(i) = self.sharp_bars(ui, &painter, bars, &frames) {
            clicked = Some(i);
        }
        if response.contains_pointer() {
            let s = ui.input(|i| i.smooth_scroll_delta);
            let d = if s.x.abs() > s.y.abs() { -s.x } else { -s.y };
            if d.abs() > 10.0 {
                // On to the next group at the ends, as the filmstrip does.
                if d > 0.0 { self.next() } else { self.prev() }
            }
        }
        clicked
    }

    /// A bar for each photo of the burst, as high as its face is sharp.
    fn sharp_bars(
        &self,
        ui: &Ui,
        painter: &Painter,
        area: Rect,
        frames: &[usize],
    ) -> Option<usize> {
        let p = theme::current(ui.ctx());
        #[allow(clippy::cast_precision_loss)] // some tens of photos
        let each = area.width() / frames.len().max(1) as f32;
        let gap = (each * 0.2).min(UNIT / 2.0);
        let mut left = area.min.x;
        let mut clicked = None;
        for &i in frames {
            let sharp = self.quality(i).and_then(|q| q.1.sharpness);
            let part = sharp.map_or(0.1, |s| 0.15 + 0.85 * f32::from(s) / 100.0);
            let cell =
                Rect::from_min_size(Pos2::new(left, area.min.y), Vec2::new(each, area.height()));
            let mut bar = cell;
            bar.max.x -= gap;
            bar.min.y = bar.max.y - area.height() * part;
            let ink = match self.decision_line(i) {
                _ if i == self.cur => p.accent,
                Some(l) => l.color.gamma_multiply(0.8),
                None => p.text2.gamma_multiply(0.7),
            };
            painter.rect_filled(bar, CornerRadius::same(1), ink);
            if ui
                .interact(cell, ui.scope_id().with(("bar", i)), Sense::click())
                .clicked()
            {
                clicked = Some(i);
            }
            left += each;
        }
        clicked
    }
}
