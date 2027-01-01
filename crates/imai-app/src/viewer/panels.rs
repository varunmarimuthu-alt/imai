// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Histogram panel.

use egui::epaint::{CornerRadius, Stroke};
use egui::{Color32, Pos2, RichText, Sense, Ui, Vec2};

use super::Viewer;
use crate::library::Kind;
use crate::pipeline::Level;
use crate::theme::{self, UNIT, tokens};

/// Above a histogram made from the preview that a RAW file holds.
const IN_RAW: &str = "RAW file, from the preview inside it";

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
        // preview inside the RAW file only when it cannot (and why, below it). The photo is the RAW
        // either way, so this is no warning.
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
                            let short = if reason.contains("High Efficiency") {
                                "High Efficiency RAW data cannot be opened by Imai"
                            } else {
                                reason.split(" (").next().unwrap_or(reason)
                            };
                            (
                                IN_RAW.to_owned(),
                                p.text2,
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
                    (IN_RAW.to_owned(), p.text2, s, e.clone())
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
        let note = theme::fitted(ui, &note, w, note.lines().count().max(1), p.text2);
        let words = if note.is_empty() {
            0.0
        } else {
            note.size().y + ui.spacing().item_spacing.y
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
            ui.label(label);
        }
    }
}
