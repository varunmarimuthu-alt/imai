// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The photo itself.

use egui::epaint::{CornerRadius, Stroke};
use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

use super::{Viewer, filmstrip::edge_grip, views, zoom::Zoom};
use crate::decoder::CARD_REMOVED;
use crate::pipeline::Level;
use crate::theme::{self, UNIT, tokens};

/// How much one notch of the wheel zooms.
const ZOOM_STEP: f32 = 1.25;
/// The most the wheel zooms in.
const ZOOM_MOST: f32 = 4.0;

/// How many notches the wheel turned, up counted as more. Touchpads send parts of one.
fn wheel_steps(events: &[egui::Event]) -> f32 {
    let one = |e: &egui::Event| match e {
        egui::Event::MouseWheel { unit, delta, .. } => match unit {
            egui::MouseWheelUnit::Point => delta.y / 50.0,
            egui::MouseWheelUnit::Line => delta.y,
            egui::MouseWheelUnit::Page => delta.y * 4.0,
        },
        _ => 0.0,
    };
    events.iter().map(one).sum::<f32>().clamp(-4.0, 4.0)
}

impl Viewer {
    /// The loupe: the current photo at fit or zoomed, with the focus box.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn loupe(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        self.loupe_area = Some(rect);
        // Leave the panels' edges (right and bottom) to their resize grips.
        let grip = edge_grip(ui);
        let mut hit = rect;
        hit.max -= Vec2::splat(grip);
        let response = ui.allocate_rect(rect, Sense::hover());
        let response =
            response.union(ui.interact(hit, response.id.with("hit"), Sense::click_and_drag()));
        self.painted.clear();
        self.is_hovered = response.hovered();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.bg);
        if self.shows_faces() {
            // Its clicks mark frames; they never decide a photo by themselves.
            self.is_hovered = false;
            if self.face_grid_view(ui, rect) {
                return;
            }
        }
        if self.shows_winner() {
            self.is_hovered = false;
            if self.winner_view(ui, rect) {
                return;
            }
        }
        if self.view != views::View::Single && self.moment_view(ui, rect, &response) {
            return;
        }
        self.view_tiles.clear();
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let id = photo.id;
        let ppp = ui.ctx().pixels_per_point();
        let peek = self.peeking;
        let zoomed = self.zoom.scale.is_some() || peek;
        let tex = self.raw_texture(id).or_else(|| {
            if zoomed {
                self.textures
                    .get((id, Level::Full))
                    .or_else(|| self.textures.get((id, Level::Screen)))
            } else {
                self.textures.get((id, Level::Screen))
            }
            .or_else(|| self.textures.get((id, Level::Thumb)))
        });
        let Some(tex) = tex else {
            let msg = self
                .pipeline
                .error((id, Level::Screen))
                .unwrap_or_else(|| "Loading…".to_owned());
            let msg = if self.card_gone {
                CARD_REMOVED.to_owned()
            } else {
                msg
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(tokens::SIZE_BODY),
                p.text2,
            );
            return;
        };
        let tex_size = tex.resolution_vec2();
        let full = self.full_size().unwrap_or(tex_size);
        let margin = UNIT;
        let view = rect.shrink(margin);

        if self.face_zoom && !peek {
            self.zoom_to_face(id, full, view.size() * ppp);
        }
        // Where the image goes.
        let (img_rect, scale_pts) = if !peek && self.zoom.scale.is_none() {
            let s = (view.width() / full.x).min(view.height() / full.y).min(4.0);
            (Rect::from_center_size(view.center(), full * s), s)
        } else {
            {
                let factor = if peek {
                    1.0
                } else {
                    self.zoom.scale.unwrap_or(1.0)
                };
                let s = factor / ppp;
                let center = if peek {
                    self.focus_center().unwrap_or(full / 2.0)
                } else {
                    self.zoom.center
                };
                let size = full * s;
                // Clamp so the image never leaves a gap on a side it could fill.
                let mut c = center;
                for axis in 0..2 {
                    let half_view = view.size()[axis] / 2.0 / s;
                    if size[axis] <= view.size()[axis] {
                        c[axis] = full[axis] / 2.0;
                    } else {
                        c[axis] = c[axis].clamp(half_view, full[axis] - half_view);
                    }
                }
                if !peek {
                    self.zoom.center = c;
                }
                let min = view.center() - c * s;
                (Rect::from_min_size(min, size), s)
            }
        };
        self.image_rect = Some(img_rect);
        self.painted.push(id);
        if response.clicked() || response.secondary_clicked() {
            self.clicked = Some((self.cur, response.clicked()));
        }
        painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        self.overlays_on(&painter, img_rect, id, zoomed);

        // Focus box.
        if self.show_focus
            && let Some(f) = self.focus()
        {
            #[allow(clippy::cast_possible_truncation)] // fractions
            let (cx, cy, w, h) = (f.x as f32, f.y as f32, f.width as f32, f.height as f32);
            let c = img_rect.min + Vec2::new(cx * img_rect.width(), cy * img_rect.height());
            let size = Vec2::new(
                (w * img_rect.width()).max(2.0 * UNIT),
                (h * img_rect.height()).max(2.0 * UNIT),
            );
            let colour = if f.in_focus == Some(false) {
                tokens::SUGGEST
            } else {
                p.accent
            };
            painter.rect_stroke(
                Rect::from_center_size(c, size),
                CornerRadius::same(2),
                Stroke::new(1.5, colour),
                egui::StrokeKind::Outside,
            );
        }

        // Pan by dragging when zoomed.
        if self.zoom.scale.is_some() && response.dragged() {
            self.zoom.center -= response.drag_delta() / scale_pts;
        }
        // Double-click: fit ↔ 100 % at the cursor. The wheel button does the same, also when
        // clicks pick and reject.
        if response.middle_clicked() || (response.double_clicked() && !self.mouse_culls) {
            if self.zoom.scale.is_some() {
                self.zoom.scale = None;
            } else if let Some(pos) = response.interact_pointer_pos() {
                let at = (pos - img_rect.min) / scale_pts;
                self.zoom = Zoom {
                    scale: Some(1.0),
                    center: at,
                };
            }
        }
        // The wheel zooms at the pointer, from the whole photo to 400 %, with Ctrl or without
        // (egui turns Ctrl + wheel into a zoom factor, so the wheel events themselves are read).
        // Once zoomed in, dragging moves the photo.
        if let Some(pos) = response.hover_pos().filter(|_| response.hovered()) {
            let by = ui.input(|i| wheel_steps(&i.events));
            if by.abs() > 0.0 {
                let fit = (view.width() / full.x).min(view.height() / full.y).min(4.0) * ppp;
                let now = self.zoom.scale.unwrap_or(fit);
                let to = (now * ZOOM_STEP.powf(by)).min(ZOOM_MOST.max(fit));
                if to <= fit * 1.02 {
                    self.zoom.scale = None;
                } else {
                    // What is under the pointer stays there.
                    let at = (pos - img_rect.min) / scale_pts;
                    self.zoom = Zoom {
                        scale: Some(to),
                        center: at - (pos - view.center()) / (to / ppp),
                    };
                }
                ui.ctx().request_repaint();
            }
        }
        let label = match (peek, self.zoom.scale) {
            (true, _) => Some("100 % (Space)".to_owned()),
            (false, Some(s)) if self.face_zoom => Some(format!("Face (D) · {:.0} %", s * 100.0)),
            (false, Some(s)) => Some(format!("{:.0} %", s * 100.0)),
            (false, None) => None,
        };
        if let Some(l) = label {
            let r = Rect::from_min_size(
                rect.min + Vec2::splat(UNIT),
                Vec2::new(12.0 * UNIT, 3.0 * UNIT),
            );
            painter.rect_filled(
                r,
                CornerRadius::same(tokens::RADIUS),
                p.surface.gamma_multiply(0.9),
            );
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                l,
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text,
            );
        }
    }
}
