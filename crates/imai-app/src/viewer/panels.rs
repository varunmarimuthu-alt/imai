// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Histogram and Close-up panels.

use egui::epaint::{CornerRadius, Stroke};
use egui::{Color32, Pos2, Rect, RichText, Sense, Ui, Vec2};

use super::Viewer;
use crate::library::Kind;
use crate::notes::report::Eye;
use crate::pipeline::Level;
use crate::theme::{self, UNIT, tokens};

impl Viewer {
    /// The Histogram panel.
    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // one drawing; p, w, h, f, k, v
    pub fn histogram_panel(&self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let Some(photo) = self.current() else { return };
        #[allow(clippy::cast_precision_loss)]
        let f64s = |v: &Vec<u64>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
        let lum = |r: &[f32], g: &[f32], b: &[f32]| -> Vec<f32> {
            (0..256)
                .map(|i| 0.2126 * r[i] + 0.7152 * g[i] + 0.0722 * b[i])
                .collect()
        };
        // What the graph shows, named above it; the RAW histogram whenever it can be read, the
        // camera's JPEG only when it cannot (and why, below it).
        let (source, source_colour, series, note): (
            String,
            Color32,
            Option<[Vec<f32>; 4]>,
            String,
        ) = if photo.kind == Kind::Jpeg {
            let screen = self.pipeline.get((photo.id, Level::Screen));
            let s = screen.as_ref().and_then(|d| d.histogram.clone()).map(|hh| {
                #[allow(clippy::cast_precision_loss)]
                let f = |v: &Vec<u32>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
                [f(&hh[0]), f(&hh[1]), f(&hh[2]), f(&hh[3])]
            });
            ("JPEG (no RAW file)".to_owned(), p.text2, s, String::new())
        } else {
            match self.raw_hist.get(&photo.id) {
                Some(Ok(hist)) => {
                    let (r, g, b) = (f64s(&hist.red), f64s(&hist.green), f64s(&hist.blue));
                    let l = lum(&r, &g, &b);
                    let clipped = format!(
                        "Clipped: R {:.1} %  G {:.1} %  B {:.1} %",
                        hist.clipped[0] * 100.0,
                        hist.clipped[1] * 100.0,
                        hist.clipped[2] * 100.0
                    );
                    match &hist.source {
                        imai_raw::HistogramSource::Raw => (
                            "RAW data".to_owned(),
                            tokens::PICK,
                            Some([l, r, g, b]),
                            clipped,
                        ),
                        imai_raw::HistogramSource::EmbeddedJpeg { reason } => {
                            // The decoder's own words go to the log; the panel stays short.
                            let short = reason.split(" (").next().unwrap_or(reason);
                            (
                                "Embedded JPEG (RAW could not be read)".to_owned(),
                                tokens::SUGGEST,
                                Some([l, r, g, b]),
                                format!("{clipped}\n{short}"),
                            )
                        }
                    }
                }
                Some(Err(e)) => {
                    // No RAW histogram at all: the preview's, said plainly.
                    let screen = self.pipeline.get((photo.id, Level::Screen));
                    let s = screen.as_ref().and_then(|d| d.histogram.clone()).map(|hh| {
                        #[allow(clippy::cast_precision_loss)]
                        let f = |v: &Vec<u32>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
                        [f(&hh[0]), f(&hh[1]), f(&hh[2]), f(&hh[3])]
                    });
                    (
                        "Embedded JPEG (RAW could not be read)".to_owned(),
                        tokens::SUGGEST,
                        s,
                        e.clone(),
                    )
                }
                None => (
                    "RAW data: reading…".to_owned(),
                    p.text2,
                    None,
                    String::new(),
                ),
            }
        };
        ui.label(
            RichText::new(source)
                .font(theme::semibold(tokens::SIZE_SMALL))
                .color(source_colour),
        );
        // The words below it first, then the graph has the rest.
        let w = ui.available_width();
        let size = theme::fitting(ui, &note, w, note.lines().count());
        let words = if note.is_empty() {
            0.0
        } else {
            height(ui, &note, size, w) + ui.spacing().item_spacing.y
        };
        let h = (ui.available_height() - words).clamp(2.0 * UNIT, w * 0.75);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let label = note;
        if let Some(series) = series {
            let max = series[1..]
                .iter()
                .flat_map(|v| v[2..254].iter().copied())
                .fold(1.0f32, f32::max);
            let colours = [
                p.text2.gamma_multiply(0.5),
                Color32::from_rgb(220, 80, 80),
                Color32::from_rgb(90, 190, 110),
                Color32::from_rgb(90, 140, 230),
            ];
            for (k, v) in series.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let pts: Vec<Pos2> = v
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| {
                        Pos2::new(
                            rect.min.x + i as f32 / 255.0 * rect.width(),
                            rect.max.y - (c / max).min(1.0) * (rect.height() - 4.0),
                        )
                    })
                    .collect();
                if k == 0 {
                    let mut poly = pts.clone();
                    poly.push(rect.right_bottom());
                    poly.push(rect.left_bottom());
                    for w in pts.windows(2) {
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                w[0],
                                w[1],
                                Pos2::new(w[1].x, rect.max.y),
                                Pos2::new(w[0].x, rect.max.y),
                            ],
                            colours[0],
                            Stroke::NONE,
                        ));
                    }
                } else {
                    painter.add(egui::Shape::line(pts, Stroke::new(1.2, colours[k])));
                }
            }
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Reading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
        }
        if !label.is_empty() {
            ui.label(RichText::new(label).size(size).color(p.text2));
        }
    }

    /// Where the Close-up looks: its middle and side in full-preview pixels, and what is there.
    pub fn closeup_at(&self, full: Vec2, px: f32) -> (Vec2, f32, &'static str) {
        let short = full.min_elem();
        let actual = px.min(short);
        let head = self.head(self.cur);
        let (at, side, what) = if let Some([x, y, r]) = head {
            // The whole face with a little around it, but never blown up beyond 100 %.
            let side = (r * full.x * 2.0 * FACE).clamp(actual, short);
            (Vec2::new(x * full.x, y * full.y), side, "The face")
        } else if let Some(c) = self.focus_center() {
            // Not looked for yet, or not found: with eye detection the face is there.
            (c, (short * AROUND_FOCUS).max(actual), "The focus point")
        } else {
            let side = (short * AROUND_FOCUS).max(actual);
            (full / 2.0, side, "The centre (no focus point shown)")
        };
        if self.closeup_actual {
            (at, actual, what)
        } else {
            (at, side, what)
        }
    }

    /// The Close-up panel: the animal's face, following the current photo. A click shows it at
    /// 100 % and back.
    pub fn closeup_panel(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        // All of the panel but a line of words below it.
        let wide = ui.available_width();
        let line = tokens::SIZE_SMALL * 1.5 + ui.spacing().item_spacing.y;
        let shape = Vec2::new(
            wide,
            (ui.available_height() - line).clamp(2.0 * UNIT, wide.max(2.0 * UNIT)),
        );
        let (rect, response) = ui.allocate_exact_size(shape, Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let Some(photo) = self.current().cloned() else {
            return;
        };
        if response.clicked() {
            self.closeup_actual = !self.closeup_actual;
        }
        let full_tex = self.textures.get((photo.id, Level::Full));
        let tex = full_tex
            .clone()
            .or_else(|| self.textures.get((photo.id, Level::Screen)));
        let Some(tex) = tex else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
            return;
        };
        let full = self.full_size().unwrap_or_else(|| tex.resolution_vec2());
        let px = shape.y * ui.ctx().pixels_per_point();
        let (center, high, what) = self.closeup_at(full, px);
        let (min, crop) = cut_out(full, shape, center, high);
        let uv = Rect::from_min_max(
            Pos2::new(min.x / full.x, min.y / full.y),
            Pos2::new((min.x + crop.x) / full.x, (min.y + crop.y) / full.y),
        );
        painter.image(tex.id(), rect, uv, Color32::WHITE);
        let eye = match self.eye(self.cur) {
            Eye::NotSeen => " · eye not seen",
            e if e.is_sharp() == Some(true) => " · eye sharp",
            e if e.is_sharp() == Some(false) => " · eye soft",
            _ => "",
        };
        let note = if full_tex.is_some() {
            format!("{what} at {:.0} %{eye}", px / crop.y.max(1.0) * 100.0)
        } else {
            format!("{what} · loading the full preview…")
        };
        let size = theme::fitting(ui, &note, wide, 1);
        ui.label(RichText::new(note).size(size).color(p.text2));
        response.on_hover_text(if self.closeup_actual {
            "Click for the whole face"
        } else {
            "Click for 100 %"
        });
    }
}

/// How high `text` is at this size in this width.
fn height(ui: &Ui, text: &str, size: f32, width: f32) -> f32 {
    let font = egui::FontId::proportional(size);
    ui.ctx().fonts_mut(|f| {
        f.layout(text.to_owned(), font, Color32::WHITE, width)
            .size()
            .y
    })
}

/// The part of a photo of size `full` to show in a box shaped like `shape`: `high` pixels high
/// around `center` and as much wider as the box is, within the photo. Its corner and size.
fn cut_out(full: Vec2, shape: Vec2, center: Vec2, high: f32) -> (Vec2, Vec2) {
    let fits = (full.x / shape.x).min(full.y / shape.y);
    // Rounding may leave it a hair wider than the photo.
    let size = (shape * (high / shape.y).min(fits)).min(full);
    let corner = (center - size / 2.0).clamp(Vec2::ZERO, full - size);
    (corner, size)
}

/// How much of the face's surroundings the Close-up shows, as times its size.
const FACE: f32 = 1.7;

/// How much of the photo's short side it shows around a focus point.
const AROUND_FOCUS: f32 = 0.2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_close_up_stays_within_the_photo_whatever_the_panel() {
        // Regression: rounding made the part a hair wider than the photo, which ended the app.
        for w in 0..700u16 {
            let shape = Vec2::new(1.0, 0.75) * (128.0 + f32::from(w) * 0.551);
            for full in [Vec2::new(1337.0, 1920.0), Vec2::new(8256.0, 5504.0)] {
                for high in [full.min_elem(), 400.0] {
                    let (min, size) = cut_out(full, shape, full * 0.98, high);
                    assert!(min.x >= 0.0 && min.y >= 0.0, "{shape:?} {min:?}");
                    let far = min + size;
                    assert!(far.x <= full.x + 0.01 && far.y <= full.y + 0.01);
                    assert!((size.x / size.y - shape.x / shape.y).abs() < 0.001);
                }
            }
        }
    }
}
