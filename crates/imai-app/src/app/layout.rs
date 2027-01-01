// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panels beside the photo. They keep their share of the window whatever its size, and what
//! is in them is made to fit: everything is shown, nothing is cut off and nothing scrolls.

use std::sync::Arc;

use egui::{Color32, CursorIcon, FontId, Frame, Galley, Id, Margin, Pos2, Rect, Sense, Stroke};
use egui::{Ui, UiBuilder, Vec2};

use super::{ImaiApp, PANELS, UNIT, apply, grid, panel_header};
use crate::settings::{SIDE_SHARE, STRIP_SHARE};
use crate::theme::{self, tokens};

/// The order in the right-hand panel, top to bottom, and the share of its height each gets when
/// all are open.
const SIDE: [(&str, f32); 3] = [("close-up", 0.36), ("histogram", 0.20), ("info", 0.44)];
/// The right-hand panel's narrowest: room for the Info rows.
const SIDE_MIN: f32 = 28.0 * UNIT;
/// The filmstrip's lowest: thumbnails still recognisable.
const STRIP_MIN: f32 = 9.0 * UNIT;
/// The row of faces of a burst is this much higher than the filmstrip, and its lowest.
const RIBBON: f32 = 2.2;
const RIBBON_MIN: f32 = 22.0 * UNIT;
/// A panel's header, and the space below its body.
const HEADER: f32 = 5.0 * UNIT;
const FOLDED: f32 = 4.0 * UNIT;
/// The smallest Close-up and Histogram.
const LEAST: f32 = 6.0 * UNIT;
/// The Info text: never smaller unless even that does not fit.
const TEXT_SMALL: f32 = 9.0;
const TEXT_LEAST: f32 = 7.0;
/// How near the edge a drag takes hold of it.
const GRIP: f32 = 4.0;

/// How the Info panel's text fits. It only grows tighter while the panel keeps its size, so
/// nothing jumps from photo to photo.
#[derive(Default)]
pub(super) struct Fit {
    /// What it was worked out for: the panel's size and what is open in it.
    of: (i32, i32, usize),
    /// The height the text needs.
    need: f32,
    size: f32,
}

/// Rows of names and values, laid out in a width.
struct Rows {
    /// The name, the value, and the row's height.
    each: Vec<(Arc<Galley>, Arc<Galley>, f32)>,
    /// Where the values start.
    split: f32,
    height: f32,
}

fn lay_out(ui: &Ui, rows: &[(&str, String)], width: f32, size: f32) -> Rows {
    let p = theme::current(ui.ctx());
    let font = FontId::proportional(size);
    ui.ctx().fonts_mut(|f| {
        let names: Vec<Arc<Galley>> = rows
            .iter()
            .map(|(k, _)| f.layout_no_wrap((*k).to_owned(), font.clone(), p.text2))
            .collect();
        let widest = names.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let split = widest.ceil() + UNIT;
        let room = (width - split).max(UNIT);
        let each: Vec<_> = names
            .into_iter()
            .zip(rows)
            .map(|(name, (_, v))| {
                let value = f.layout(v.clone(), font.clone(), p.text, room);
                let h = name.size().y.max(value.size().y).ceil() + size / 6.0;
                (name, value, h)
            })
            .collect();
        let height = each.iter().map(|r| r.2).sum();
        Rows {
            each,
            split,
            height,
        }
    })
}

/// Painted, not laid out again as widgets: this is drawn in every frame.
fn draw_rows(ui: &Ui, rows: Rows) {
    let area = ui.max_rect();
    let mut y = area.min.y;
    for (n, (name, value, h)) in rows.each.into_iter().enumerate() {
        for (k, galley, x) in [(0, name, 0.0), (1, value, rows.split)] {
            let at = Pos2::new(area.min.x + x, y);
            let r = Rect::from_min_size(at, galley.size());
            let text = galley.job.text.clone();
            ui.interact(r, ui.scope_id().with((n, k)), Sense::hover())
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
            ui.painter().galley(at, galley, Color32::PLACEHOLDER);
        }
        y += h;
    }
}

/// An edge that can be dragged: nothing to see but a thin line under the pointer.
fn edge(ui: &Ui, id: &str, line: Rect, upright: bool) -> f32 {
    let r = ui.interact(
        line.expand(GRIP),
        Id::unique(("imai-edge", id)),
        Sense::drag(),
    );
    if r.hovered() || r.dragged() {
        let (icon, a, b) = if upright {
            (
                CursorIcon::ResizeHorizontal,
                line.left_top(),
                line.left_bottom(),
            )
        } else {
            (
                CursorIcon::ResizeVertical,
                line.left_top(),
                line.right_top(),
            )
        };
        ui.ctx().set_cursor_icon(icon);
        let ink = theme::current(ui.ctx()).accent;
        ui.painter().line_segment([a, b], Stroke::new(1.0, ink));
    }
    if upright {
        r.drag_delta().x
    } else {
        r.drag_delta().y
    }
}

impl ImaiApp {
    /// The filmstrip, at its share of the window's height. Thumbnails follow it.
    pub(super) fn filmstrip(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let reduced = self.reduced_motion();
        let Some(v) = &mut self.viewer else { return };
        let window = ui.ctx().content_rect().height();
        let row = v.ribbon_on();
        let usual = (window * self.settings.strip_share).max(STRIP_MIN);
        let height = if row {
            // Larger than thumbnails, or the faces could not be judged.
            (usual * RIBBON).clamp(RIBBON_MIN, (window * 0.42).max(RIBBON_MIN))
        } else {
            usual
        }
        .round();
        let shown = egui::Panel::bottom("filmstrip")
            .frame(Frame::new().fill(p.surface))
            .resizable(false)
            .exact_size(height)
            .show(ui, |ui| {
                if row {
                    if let Some(i) = v.ribbon(ui, reduced) {
                        v.go(i);
                    }
                } else if let Some(i) = v.filmstrip(ui, reduced) {
                    v.go_aside(i);
                }
            });
        let r = shown.response.rect;
        let top = Rect::from_min_max(r.left_top(), r.right_top());
        let by = edge(ui, "filmstrip", top, false);
        // The edge stays under the pointer.
        let by = if row { by / RIBBON } else { by };
        if by.abs() > 0.0 {
            self.settings.strip_share = ((usual - by) / window).clamp(STRIP_SHARE.0, STRIP_SHARE.2);
        }
    }

    /// The Close-up, Histogram and Info panels, stacked at the right edge, beside the photo
    /// rather than over it. Each can be collapsed to its header or closed (the toolbar buttons
    /// bring it back); the others then share the room.
    pub(super) fn panels(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.side_rect = None;
        let p = theme::current(ctx);
        let Some(v) = &mut self.viewer else { return };
        let neighbours = v.neighbours_on();
        let suggests = v.suggests_here();
        let open: Vec<(&str, f32)> = SIDE
            .into_iter()
            .filter(|(n, _)| self.settings.panel(n).open)
            .collect();
        if open.is_empty() && !neighbours && !suggests {
            return;
        }
        let rows = v.info_rows();
        let window = ctx.content_rect().width();
        let width = (window * self.settings.side_share)
            .max(SIDE_MIN)
            .min(window / 2.0)
            .round();
        let shown = egui::Panel::right("side")
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::same(grid(1))),
            )
            .resizable(false)
            .exact_size(width)
            .show(ui, |ui| {
                let whole = ui.available_rect_before_wrap();
                let mut area = whole;
                let small = Vec2::new(area.width(), crate::viewer::keep::HIGH);
                if suggests {
                    // Room for the suggested keeper, beside the Info.
                    area.max.y -= small.y + UNIT;
                }
                if neighbours {
                    let Some(v) = &mut self.viewer else { return };
                    let inner = UiBuilder::new().max_rect(area);
                    let mut to = ui.scope_builder(inner, |ui| v.neighbours_panel(ui)).inner;
                    if suggests {
                        let at = Pos2::new(area.min.x, area.max.y + UNIT);
                        to = v.keeper_panel(ui, Rect::from_min_size(at, small)).or(to);
                    }
                    if let Some(i) = to {
                        v.go(i);
                    }
                    ui.advance_cursor_after_rect(whole);
                    return;
                }
                let (heights, mut rows) = self.heights(ui, &open, &rows, area.size());
                let mut y = area.min.y;
                let mut left = suggests;
                let last = (!open.iter().any(|o| o.0 == "info")).then_some(open.len());
                let places = open.into_iter().zip(heights).enumerate();
                for (n, ((name, _), h)) in places {
                    if left && name == "info" {
                        y += self.keeper(ui, Rect::from_min_size(Pos2::new(area.min.x, y), small));
                        left = false;
                    }
                    let r =
                        Rect::from_min_size(Pos2::new(area.min.x, y), Vec2::new(area.width(), h));
                    ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                        self.panel(ui, name, &mut rows, r);
                    });
                    y += h;
                    if left && last == Some(n + 1) {
                        self.keeper(ui, Rect::from_min_size(Pos2::new(area.min.x, y), small));
                        left = false;
                    }
                }
                if left {
                    self.keeper(ui, Rect::from_min_size(area.min, small));
                }
                ui.advance_cursor_after_rect(whole);
            });
        let r = shown.response.rect;
        self.side_rect = Some(r);
        let left = Rect::from_min_max(r.left_top(), r.left_bottom());
        let by = edge(ui, "side", left, true);
        if by.abs() > 0.0 {
            self.settings.side_share = ((width - by) / window).clamp(SIDE_SHARE.0, SIDE_SHARE.2);
        }
    }

    /// The suggested keeper in its place; how much room it took.
    fn keeper(&mut self, ui: &mut Ui, at: Rect) -> f32 {
        if let Some(v) = &mut self.viewer
            && let Some(i) = v.keeper_panel(ui, at)
        {
            v.go(i);
        }
        at.height() + UNIT
    }

    /// How high each open panel is: its share, but the Info text always has the room it needs.
    fn heights(
        &mut self,
        ui: &Ui,
        open: &[(&str, f32)],
        rows: &[(&str, String)],
        area: Vec2,
    ) -> (Vec<f32>, Option<Rows>) {
        let folded = |n: &str| self.settings.panel(n).collapsed;
        let unfolded: Vec<(&str, f32)> = open.iter().copied().filter(|o| !folded(o.0)).collect();
        #[allow(clippy::cast_precision_loss)] // three panels
        let (many, few) = (unfolded.len() as f32, (open.len() - unfolded.len()) as f32);
        let bodies = (area.y - many * HEADER - few * FOLDED).max(0.0);
        let shares: f32 = unfolded.iter().map(|o| o.1).sum();
        let is_info = |o: &&(&str, f32)| o.0 == "info";
        let mut info = 0.0;
        let mut laid = None;
        if let Some(o) = unfolded.iter().find(is_info) {
            #[allow(clippy::cast_possible_truncation, clippy::float_cmp)] // points
            let of = (area.x as i32, area.y as i32, unfolded.len());
            if self.fit.of != of {
                // Small text is on screen already; larger only where there is room to spare.
                let small = lay_out(ui, rows, area.x, tokens::SIZE_SMALL).height;
                let more = (tokens::SIZE_BODY / tokens::SIZE_SMALL).powi(2) * 1.1;
                let roomy = small * more < bodies * o.1 / shares;
                self.fit = Fit {
                    of,
                    need: 0.0,
                    size: if roomy {
                        tokens::SIZE_BODY
                    } else {
                        tokens::SIZE_SMALL
                    },
                };
            }
            let share = bodies * o.1 / shares;
            let most = bodies - (many - 1.0) * LEAST;
            // Smaller text first; then more room, from the other two; then smaller still.
            let limit = share.max(self.fit.need).min(most);
            let fits = |size: f32, height: f32| {
                height < if size > TEXT_SMALL { limit } else { most } || size <= TEXT_LEAST
            };
            let mut size = self.fit.size;
            let mut l = lay_out(ui, rows, area.x, size);
            if !fits(size, l.height) {
                // Each new size means drawing every letter anew, so the first is a good guess:
                // text half as large takes about a quarter of the room.
                let guess = size * (limit / l.height).sqrt();
                size = (guess.ceil().min(size) - 1.0).max(TEXT_LEAST);
                l = lay_out(ui, rows, area.x, size);
            }
            while !fits(size, l.height) {
                size -= 1.0;
                l = lay_out(ui, rows, area.x, size);
            }
            self.fit.size = size;
            self.fit.need = self.fit.need.max(l.height + 1.0).min(most);
            laid = Some(l);
            info = share.max(self.fit.need);
        }
        let others: f32 = unfolded.iter().filter(|o| !is_info(o)).map(|o| o.1).sum();
        let rest = bodies - info;
        let heights = open
            .iter()
            .map(|o| {
                if folded(o.0) {
                    FOLDED
                } else if o.0 == "info" {
                    HEADER + info
                } else {
                    HEADER + rest * o.1 / others
                }
            })
            .collect();
        (heights, laid)
    }

    fn panel(&mut self, ui: &mut Ui, name: &str, rows: &mut Option<Rows>, area: Rect) {
        let p = theme::current(ui.ctx());
        let title = PANELS.iter().find(|(n, _)| *n == name).map_or("", |t| t.1);
        let mut state = self.settings.panel(name);
        let icon = self.icons.panel(name);
        let action = panel_header(ui, &p, title, &icon, state);
        let folded = state.collapsed;
        apply(&mut state, action);
        self.settings.panels.insert(name.to_owned(), state);
        let Some(v) = &mut self.viewer else { return };
        if folded {
            return;
        }
        let top = area.min.y + HEADER - UNIT / 2.0;
        let bottom = (area.max.y - UNIT / 2.0).max(top);
        let body = Rect::from_min_max(Pos2::new(area.min.x, top), Pos2::new(area.max.x, bottom));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            match name {
                "info" => {
                    if let Some(r) = rows.take() {
                        draw_rows(ui, r);
                    }
                }
                "histogram" => v.histogram_panel(ui),
                _ => v.closeup_panel(ui),
            }
        });
    }

    /// How large the Info panel's text is, and where the panel ends (tests).
    pub fn info_text(&self) -> f32 {
        self.fit.size
    }
}
