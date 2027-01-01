// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The filmstrip.

use egui::epaint::{CornerRadius, Stroke};
use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

use super::Viewer;
use crate::library::Kind;
use crate::pipeline::{self, Level};
use crate::session::{self, Decision};
use crate::theme::{self, UNIT, tokens};

impl Viewer {
    /// The filmstrip: the current photo centred, decision borders, JPEG and Pre-capture badges.
    /// Only the visible cells are drawn and decoded.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn filmstrip(&mut self, ui: &mut Ui, reduced_motion: bool) -> Option<usize> {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        // Leave the top edge to the strip's resize grip.
        let mut hit = rect;
        hit.min.y += edge_grip(ui);
        let response = ui.allocate_rect(rect, Sense::hover());
        let response = response.union(ui.interact(hit, response.id.with("hit"), Sense::click()));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.surface);
        let order: Vec<usize> = self.order().to_vec();
        let headings = self.headings();
        let n = order.len();
        if n == 0 {
            self.visible.clear();
            if !self.lib.photos.is_empty() {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("No photos match “{}”", self.filter.name()),
                    egui::FontId::proportional(tokens::SIZE_SMALL),
                    p.text2,
                );
            }
            return None;
        }
        // The current photo's place in the shown order (where it would be, if filtered out).
        let pos = pipeline::position_in(&order, self.cur).min(n - 1);
        // Room for the headings of the groups.
        let head = if headings.is_empty() { 0.0 } else { HEADING };
        // The photo shown takes all the height there is, the others a little less.
        let whole_h = rect.height() - 2.0 * UNIT - head;
        let whole_w = (whole_h * 1.5).round();
        let cell_h = (whole_h / CURRENT).round();
        let cell_w = (cell_h * 1.5).round();
        let extra = whole_w - cell_w;
        let gap = UNIT;
        let step = cell_w + gap;
        #[allow(clippy::cast_precision_loss)] // indices far below 2^24
        let target = pos as f32 * step + whole_w / 2.0 - rect.width() / 2.0;
        if reduced_motion || (target - self.strip_offset).abs() > rect.width() * 3.0 {
            self.strip_offset = target;
        } else {
            let d = target - self.strip_offset;
            self.strip_offset += d * 0.35;
            if d.abs() > 0.5 {
                ui.ctx().request_repaint();
            } else {
                self.strip_offset = target;
            }
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let first = (((self.strip_offset - extra) / step).floor().max(0.0)) as usize;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let last =
            (((self.strip_offset + rect.width()) / step).ceil().max(0.0) as usize + 1).min(n);
        // Decode a little beyond the edges so scrolling shows thumbnails at once.
        // Decode around the shown cells: the photos in them, not those the filter hides.
        let lo = first.saturating_sub(4).min(n);
        let hi = (last + 4).min(n).max(lo);
        self.visible = order[lo..hi].to_vec();
        let mut clicked = None;
        self.strip_area = Some((rect, None));
        let offset = self.strip_offset;
        #[allow(clippy::cast_precision_loss)] // indices far below 2^24
        let x_of = |i: usize| {
            let wider = if i > pos { extra } else { 0.0 };
            rect.min.x + i as f32 * step + wider - offset
        };
        draw_headings(&painter, rect, &headings, x_of, gap, &p);
        let lit = headings.iter().find(|h| h.here).map(|h| h.at.clone());
        for (i, &idx) in order.iter().enumerate().take(last).skip(first) {
            let Some(photo) = self.lib.photos.get(idx).cloned() else {
                break;
            };
            let size = if i == pos && idx == self.cur {
                Vec2::new(whole_w, whole_h)
            } else {
                Vec2::new(cell_w, cell_h)
            };
            let top = rect.min.y + UNIT + head + ((whole_h - size.y) / 2.0).round();
            let cell = Rect::from_min_size(Pos2::new(x_of(i), top), size);
            painter.rect_filled(cell, CornerRadius::same(tokens::RADIUS / 2), p.bg);
            if i == pos {
                self.strip_area = Some((rect, Some(cell)));
            }
            if let Some(t) = self.textures.get((photo.id, Level::Thumb)) {
                let s = t.resolution_vec2();
                let k = (cell.width() / s.x).min(cell.height() / s.y);
                let r = Rect::from_center_size(cell.center(), s * k);
                painter.image(
                    t.id(),
                    r,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            if lit.as_ref().is_some_and(|r| !r.contains(&i)) {
                // The other groups stand back.
                painter.rect_filled(
                    cell,
                    CornerRadius::same(tokens::RADIUS / 2),
                    p.surface.gamma_multiply(0.45),
                );
            }
            let marks = self.cull.marks(&photo);
            let decision = marks.decision;
            let border = match decision {
                Some(Decision::Pick) => Some(tokens::PICK),
                Some(Decision::Reject) => Some(tokens::REJECT),
                None => None,
            };
            if let Some(c) = border {
                painter.rect_stroke(
                    cell,
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(3.0, c),
                    egui::StrokeKind::Inside,
                );
            }
            if decision == Some(Decision::Reject) {
                painter.rect_filled(
                    cell.shrink(3.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Color32::from_black_alpha(90),
                );
            }
            // Stars and label along the bottom edge.
            if marks.rating > 0 || marks.label.is_some() {
                let mut x = cell.min.x + UNIT / 2.0;
                let y = cell.max.y - UNIT / 2.0 - 12.0;
                if let Some(l) = marks.label {
                    let c = theme::label_colour(l);
                    painter.circle_filled(Pos2::new(x + 6.0, y + 6.0), 5.0, c);
                    painter.circle_stroke(
                        Pos2::new(x + 6.0, y + 6.0),
                        5.0,
                        Stroke::new(1.0, Color32::from_black_alpha(160)),
                    );
                    x += 15.0;
                }
                if marks.rating > 0 {
                    let font = egui::FontId::proportional(11.0);
                    let galley =
                        painter.layout_no_wrap(session::stars(marks.rating), font, Color32::WHITE);
                    let r =
                        Rect::from_min_size(Pos2::new(x, y), galley.size() + Vec2::new(6.0, 1.0));
                    painter.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(170));
                    painter.galley(r.min + Vec2::new(3.0, 0.0), galley, Color32::WHITE);
                }
            }
            // Bottom right the quality score, on the accent colour; until it is known, the
            // sharpness on black. The best frame of a moment in amber top right, soft frames
            // marked; a line under a burst's frames, broken between moments.
            let place = self.analysis.place(idx).cloned().unwrap_or_default();
            let quality = self.quality(idx).map(|q| q.0);
            if let Some(score) = quality.or(place.score.filter(|_| !self.analysis.by_face)) {
                let font = egui::FontId::proportional(11.0);
                let galley = painter.layout_no_wrap(score.to_string(), font, Color32::PLACEHOLDER);
                let size = galley.size() + Vec2::new(6.0, 1.0);
                let r = Rect::from_min_size(
                    Pos2::new(
                        cell.max.x - UNIT / 2.0 - size.x,
                        cell.max.y - UNIT / 2.0 - 12.0,
                    ),
                    size,
                );
                let (fill, ink) = if quality.is_some() {
                    (p.accent, theme::on_accent(&p))
                } else {
                    (Color32::from_black_alpha(170), Color32::WHITE)
                };
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 0.0), galley, ink);
            }
            let star = self.by_group && place.burst.is_some() && self.star(idx) == Some(idx);
            let tag = if star {
                Some(("★ Best", tokens::SUGGEST, Color32::BLACK))
            } else if place.marks.suggested && !self.by_group {
                Some(("★ Best focus", tokens::SUGGEST, Color32::BLACK))
            } else if place.marks.soft {
                Some(("Soft", Color32::from_black_alpha(170), Color32::WHITE))
            } else {
                None
            };
            if let Some((text, fill, ink)) = tag {
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap(text.to_owned(), font, ink);
                let size = galley.size() + Vec2::new(6.0, 2.0);
                let r = Rect::from_min_size(
                    Pos2::new(cell.max.x - UNIT / 2.0 - size.x, cell.min.y + UNIT / 2.0),
                    size,
                );
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 1.0), galley, ink);
            }
            if self.flagged_last.contains(&idx) {
                // Flagged by the last pass: a dashed red frame.
                let r = cell.expand(1.0);
                let corners = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ];
                painter.extend(egui::Shape::dashed_line(
                    &corners,
                    Stroke::new(2.0, tokens::REJECT),
                    6.0,
                    4.0,
                ));
            }
            if star || (place.marks.suggested && !self.by_group) {
                painter.rect_stroke(
                    cell.shrink(1.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(1.5, tokens::SUGGEST),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(b) = place.burst {
                let next = order.get(i + 1).and_then(|&n| self.analysis.place(n));
                let same_moment =
                    next.is_some_and(|n| n.burst == Some(b) && n.moment == place.moment);
                let same_burst = next.is_some_and(|n| n.burst == Some(b));
                let right = if same_moment { x_of(i + 1) } else { cell.max.x };
                let y = rect.max.y - UNIT / 2.0;
                painter.line_segment(
                    [Pos2::new(cell.min.x, y), Pos2::new(right, y)],
                    Stroke::new(2.0, p.accent.gamma_multiply(0.7)),
                );
                // Between two moments of one burst: a short tick, so the burst still reads as one.
                if same_burst && !same_moment {
                    let x = cell.max.x + gap / 2.0;
                    painter.line_segment(
                        [Pos2::new(x, y - 3.0), Pos2::new(x, y + 3.0)],
                        Stroke::new(1.5, p.accent.gamma_multiply(0.7)),
                    );
                }
            }
            if idx == self.cur {
                painter.rect_stroke(
                    cell.expand(2.0),
                    CornerRadius::same(tokens::RADIUS / 2 + 2),
                    Stroke::new(2.0, p.accent),
                    egui::StrokeKind::Outside,
                );
            }
            // Badges.
            let mut bx = cell.min.x + UNIT / 2.0;
            let pre = photo.meta.as_ref().is_some_and(|m| m.pre_capture);
            for (show, text) in [
                (photo.kind == Kind::Jpeg, "JPEG"),
                (pre, "Pre-capture"),
                (self.is_auto(idx), "Auto"),
            ] {
                if !show {
                    continue;
                }
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
                let r = Rect::from_min_size(
                    Pos2::new(bx, cell.min.y + UNIT / 2.0),
                    galley.size() + Vec2::new(6.0, 2.0),
                );
                let fill = if text == "Pre-capture" {
                    tokens::SUGGEST.gamma_multiply(0.9)
                } else {
                    Color32::from_black_alpha(170)
                };
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 1.0), galley, Color32::WHITE);
                bx = r.max.x + 3.0;
            }
            if response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
                && cell.contains(pos)
            {
                clicked = Some(idx);
            }
        }
        // Wheel over the filmstrip steps through photos.
        if response.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta);
            let d = if s.x.abs() > s.y.abs() { -s.x } else { -s.y };
            let at = pipeline::position_in(&order, self.cur);
            let here = order.get(at) == Some(&self.cur);
            if d > 10.0 {
                clicked = order.get(if here { at + 1 } else { at }).copied();
            } else if d < -10.0 {
                clicked = at.checked_sub(1).and_then(|p| order.get(p)).copied();
            }
        }
        clicked
    }
}

/// How much bigger the photo shown is than the others.
const CURRENT: f32 = 1.2;
/// How high the headings of the groups are.
const HEADING: f32 = 16.0;

/// The headings of the groups in sight, each over its photos. `x_of` says where a place in the
/// filmstrip begins, `step` how far it is to the next.
fn draw_headings(
    painter: &egui::Painter,
    rect: Rect,
    headings: &[super::groups::Heading],
    x_of: impl Fn(usize) -> f32,
    gap: f32,
    p: &theme::Palette,
) {
    let y = rect.min.y + UNIT / 2.0;
    for h in headings {
        let (left, right) = (x_of(h.at.start), x_of(h.at.end) - gap);
        if right < rect.min.x || left > rect.max.x {
            continue;
        }
        let area = Rect::from_min_max(
            Pos2::new(left, y),
            Pos2::new(right, rect.max.y - UNIT / 4.0),
        );
        if h.here {
            painter.rect_filled(
                area.expand2(Vec2::new(gap / 2.0, 0.0)),
                CornerRadius::same(tokens::RADIUS / 2),
                p.accent.gamma_multiply(0.16),
            );
        }
        // It stays in sight while its group is.
        let bar = Rect::from_min_max(
            Pos2::new(left.max(rect.min.x + UNIT / 2.0), y),
            Pos2::new(right, y + HEADING),
        );
        let ink = if h.here { p.text } else { p.text2 };
        let font = egui::FontId::proportional(11.0);
        painter.with_clip_rect(bar.intersect(rect)).text(
            bar.left_center() + Vec2::new(UNIT / 4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            h.text(),
            font,
            ink,
        );
    }
}

/// How far from a panel's edge its resize grip reaches; clicks there are left to the grip.
pub(super) fn edge_grip(ui: &Ui) -> f32 {
    ui.style().interaction.resize_grab_radius_side + 1.0
}
