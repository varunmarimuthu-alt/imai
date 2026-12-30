// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What was just decided, told for a moment over the photo: green for kept, red for rejected.
//! The next photo is on screen by then, so the name of the one decided is said with it.

use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{Color32, FontId, Painter, Pos2, Rect, Ui, Vec2};

use super::Viewer;
use crate::theme::{UNIT, tokens};

/// How long the words stay.
const WORDS: Duration = Duration::from_millis(900);
/// How long the edge of the photo area lights up.
const EDGE: Duration = Duration::from_millis(250);

/// A decision to be told.
#[derive(Debug, Clone)]
pub(super) struct Flash {
    kept: bool,
    words: String,
    at: Instant,
}

/// A tick around `at`, `r` in size.
pub(super) fn tick(painter: &Painter, at: Pos2, r: f32, ink: Color32) {
    let line = Stroke::new((r / 3.0).max(1.5), ink);
    let [a, b, c] = [(-0.8, 0.0), (-0.2, 0.6), (0.9, -0.7)].map(|(x, y)| at + Vec2::new(x, y) * r);
    painter.line_segment([a, b], line);
    painter.line_segment([b, c], line);
}

fn cross(painter: &Painter, at: Pos2, r: f32, ink: Color32) {
    let line = Stroke::new((r / 3.0).max(1.5), ink);
    for (x, y) in [(0.7, 0.7), (0.7, -0.7)] {
        let v = Vec2::new(x, y) * r;
        painter.line_segment([at - v, at + v], line);
    }
}

impl Viewer {
    /// Tells for a moment what was decided.
    pub(super) fn flash(&mut self, kept: bool, words: String) {
        self.flash = Some(Flash {
            kept,
            words,
            at: Instant::now(),
        });
    }

    /// What is being told, if anything (tests).
    pub fn flashes(&self) -> Option<&str> {
        self.flash.as_ref().map(|f| f.words.as_str())
    }

    /// Draws it over the photo area. With motion reduced it neither fades nor lights the edge.
    pub fn draw_flash(&mut self, ui: &Ui) {
        let (Some(f), Some(area)) = (self.flash.clone(), self.loupe_area) else {
            return;
        };
        let age = f.at.elapsed();
        if age >= WORDS {
            self.flash = None;
            return;
        }
        let still = ui.style().animation_time <= 0.0;
        let left = 1.0 - age.as_secs_f32() / WORDS.as_secs_f32();
        let fade = if still { 1.0 } else { (left * 3.0).min(1.0) };
        let colour = if f.kept { tokens::PICK } else { tokens::REJECT };
        let painter = ui.painter_at(area);
        if !still && age < EDGE {
            let edge = 1.0 - age.as_secs_f32() / EDGE.as_secs_f32();
            let line = Stroke::new(4.0, colour.gamma_multiply(edge));
            painter.rect_stroke(area, CornerRadius::ZERO, line, StrokeKind::Inside);
        }
        let ink = Color32::BLACK.gamma_multiply(fade);
        let font = FontId::proportional(tokens::SIZE_BODY);
        let text = painter.layout_no_wrap(f.words, font, ink);
        let size = text.size() + Vec2::new(5.0 * UNIT, UNIT);
        let at = Pos2::new(area.center().x, area.min.y + 2.0 * UNIT + size.y / 2.0);
        let pill = Rect::from_center_size(at, size);
        painter.rect_filled(
            pill,
            CornerRadius::same(tokens::RADIUS),
            colour.gamma_multiply(fade),
        );
        let icon = pill.left_center() + Vec2::new(2.0 * UNIT, 0.0);
        if f.kept {
            tick(&painter, icon, 0.7 * UNIT, ink);
        } else {
            cross(&painter, icon, 0.7 * UNIT, ink);
        }
        let from = Pos2::new(pill.min.x + 3.5 * UNIT, at.y - text.size().y / 2.0);
        painter.galley(from, text, ink);
        ui.ctx().request_repaint_after(if still {
            WORDS.saturating_sub(age)
        } else {
            Duration::from_millis(16)
        });
    }
}
