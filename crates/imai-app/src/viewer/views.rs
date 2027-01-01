// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moments in the viewer: the analysis tick, jump to the suggested frame (J), keep this frame
//! and reject the rest of its moment (K), and the three moment views drawn in the photo's
//! place: Compare (C), Survey (V) and the Burst view (B).

use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use imai_cull::book::{Decision, Edit};

use super::Viewer;
use super::keep::Suggestion;
use crate::pipeline::{Key, Level};
use crate::session;
use crate::theme::{self, UNIT, tokens};

/// What the photo area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The current photo.
    Single,
    /// Compare (C): the pinned frame (the suggested one, or one pinned with Shift+C) first,
    /// then up to three more of the same moment, at one zoom and place.
    Compare {
        /// The moment compared.
        moment: usize,
        /// A frame pinned with Shift+C, instead of the suggested one.
        pinned: Option<usize>,
    },
    /// Survey (V): every frame of a moment; zoom goes to each frame's own focus point.
    Survey {
        /// The moment surveyed.
        moment: usize,
    },
    /// Burst view (B): every frame of a burst, its moments marked.
    Burst {
        /// Any frame of the burst (index), to find it again.
        burst: usize,
    },
    /// The face grid (T): the animal's face in every frame of a burst, to click those to keep.
    Faces {
        /// Any frame of the burst (index), to find it again.
        burst: usize,
    },
    /// Two frames of a burst at a time, the better one staying ([`super::winner`]).
    Winner {
        /// Any frame of the burst (index), to find it again.
        burst: usize,
    },
}

/// How tiles are zoomed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum TileZoom {
    /// Each tile fits.
    Fit,
    /// All at this scale and centre (image pixels).
    Synced(f32, Vec2),
    /// Each at this scale, at its own focus point.
    Own(f32),
}

/// The most frames Compare shows.
pub const COMPARE_MAX: usize = 4;
/// How often the analysis is saved while measurements come in.
const SAVE_EVERY: Duration = Duration::from_secs(5);

impl Viewer {
    /// Takes in the analysis's new results, closes a moment view whose moment the current
    /// photo has left, and saves the measurements now and then. Call once per frame.
    pub(super) fn analysis_tick(&mut self, ctx: &egui::Context) {
        let ready = self.ready;
        let cur = self.cur;
        let gap = self.burst_gap;
        self.focus_tick(ctx);
        self.analysis.tick(&self.lib.photos, ready, cur, gap);
        if self.analysis.pending() {
            ctx.request_repaint_after(Duration::from_millis(220));
        }
        let moment = self.analysis.place(cur).map(|p| p.moment);
        let burst = self.analysis.place(cur).and_then(|p| p.burst);
        let left = match self.view {
            View::Compare { moment: m, .. } | View::Survey { moment: m } => {
                moment.is_some_and(|x| x != m)
            }
            View::Burst { burst: b } | View::Faces { burst: b } | View::Winner { burst: b } => {
                burst.is_none() || self.analysis.place(b).and_then(|p| p.burst) != burst
            }
            View::Single => false,
        };
        if left && (self.shows_faces() || self.shows_winner()) {
            self.view = View::Single;
        } else if left {
            self.note = Some(match self.view {
                View::Burst { .. } => "Burst view closed: the burst ended".to_owned(),
                View::Survey { .. } => "Survey closed: the moment ended".to_owned(),
                _ => "Compare closed: the moment ended".to_owned(),
            });
            self.view = View::Single;
        }
    }

    /// The measurements to save to Imai's data folder (`analysis/`), every few seconds while
    /// they come in, or now with `force` (when the folder closes): (file name, bytes).
    pub fn analysis_to_save(&mut self, force: bool) -> Option<(String, Vec<u8>)> {
        if !self.analysis.dirty || (!force && self.analysis_saved.elapsed() < SAVE_EVERY) {
            return None;
        }
        self.analysis_saved = Instant::now();
        let bytes = self.analysis.cache_bytes(&self.lib.photos, self.ready);
        Some((crate::analysis::Analysis::cache_name(&self.lib.root), bytes))
    }

    /// J: to the suggested frame of the current moment; says why when there is none.
    pub fn jump_suggested(&mut self) {
        if self.suggests_here() {
            match self.suggestion() {
                Some(Suggestion::Keep(i)) => self.go(i),
                Some(Suggestion::Looking(..)) => {
                    self.note = Some("Still looking at this burst".to_owned());
                }
                _ => self.note = Some("No keeper is suggested in this burst".to_owned()),
            }
            return;
        }
        let star = self.by_group.then(|| self.star(self.cur)).flatten();
        if let Some(i) = star.or_else(|| self.analysis.suggested_in(self.cur)) {
            self.go(i);
        } else {
            self.note = Some(self.no_suggestion());
        }
    }

    fn no_suggestion(&self) -> String {
        let frames = self.analysis.moment_frames(self.cur);
        if frames.len() < 2 {
            "No suggestion: a single shot".to_owned()
        } else if !self.analysis.moment_measured(self.cur) {
            "No suggestion yet: still measuring this moment".to_owned()
        } else {
            "No suggestion: every frame of this moment looks soft".to_owned()
        }
    }

    /// K: keeps the current frame and rejects the rest of its moment, as one undoable step,
    /// then moves to the first photo after the moment. Frames already picked stay picked, so a
    /// second keeper is never thrown away. Culling group by group, all of that for the group.
    pub fn keep_current(&mut self) {
        let burst = self.analysis.burst_frames(self.cur);
        let mut frames = if self.by_group && !burst.is_empty() {
            burst
        } else {
            self.analysis.moment_frames(self.cur)
        };
        // Never those a filter hides: the user has not seen them.
        let shown: std::collections::HashSet<usize> = self.order().iter().copied().collect();
        frames.retain(|j| *j == self.cur || shown.contains(j));
        if frames.len() < 2 {
            self.note = Some("Keep: this photo is a single shot".to_owned());
            return;
        }
        let mut edits = Vec::new();
        let mut kept = 0usize;
        for &j in &frames {
            let Some(p) = self.lib.photos.get(j) else {
                continue;
            };
            let d = if j == self.cur {
                Decision::Pick
            } else if self.cull.marks(p).decision == Some(Decision::Pick) {
                kept += 1;
                continue;
            } else {
                Decision::Reject
            };
            edits.push((session::key(p), Edit::Decide(Some(d))));
        }
        // The photo after the moment as the filmstrip stands now: once decided, the moment's
        // frames may leave it (under the Unmarked filter, say).
        let next = if self.by_group {
            self.after_in_groups(&frames)
        } else {
            self.after(&frames)
        };
        let next = self.onwards(next, &frames);
        let all = self.all_photos();
        self.apply_edits(edits, &all);
        for &j in &frames {
            self.remember(j, "group");
        }
        let rejected = frames.len() - 1 - kept;
        let name = self
            .lib
            .photos
            .get(self.cur)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let note = if kept > 0 {
            format!("Kept {name}; rejected {rejected} ({kept} you picked stay picked)")
        } else {
            format!("Kept {name}; rejected the other {rejected}")
        };
        if let Some(next) = next {
            self.go(next);
        }
        self.flash(true, note.clone());
        self.note = Some(note);
    }

    /// C: Compare on or off; Shift+C pins the current frame instead of the suggested one.
    pub fn toggle_compare(&mut self, pin_current: bool) {
        let moment = self.analysis.place(self.cur).map(|p| p.moment);
        match (self.view, moment) {
            (View::Compare { moment: m, .. }, _) if pin_current => {
                self.view = View::Compare {
                    moment: m,
                    pinned: Some(self.cur),
                };
            }
            (View::Compare { .. }, _) => self.view = View::Single,
            (_, Some(m)) if self.analysis.moment_frames(self.cur).len() >= 2 => {
                self.view = View::Compare {
                    moment: m,
                    pinned: pin_current.then_some(self.cur),
                };
            }
            _ => self.note = Some("Compare: this photo is a single shot".to_owned()),
        }
    }

    /// V: Survey of the current moment on or off.
    pub fn toggle_survey(&mut self) {
        match (self.view, self.analysis.place(self.cur).map(|p| p.moment)) {
            (View::Survey { .. }, _) => self.view = View::Single,
            (_, Some(m)) if self.analysis.moment_frames(self.cur).len() >= 2 => {
                self.view = View::Survey { moment: m };
            }
            _ => self.note = Some("Survey: this photo is a single shot".to_owned()),
        }
    }

    /// B: the Burst view of the current photo's burst on or off.
    pub fn toggle_burst_view(&mut self) {
        if matches!(self.view, View::Burst { .. }) {
            self.view = View::Single;
        } else if self.analysis.burst_frames(self.cur).len() >= 2 {
            self.view = View::Burst { burst: self.cur };
        } else {
            self.note = Some("Burst view: this photo is not part of a burst".to_owned());
        }
    }

    /// The frame Compare pins, among the frames the filter shows: the one pinned with Shift+C,
    /// else the suggested frame, else the sharpest measured so far, else the first.
    pub fn pinned(&mut self) -> Option<usize> {
        let View::Compare { pinned, .. } = self.view else {
            return None;
        };
        let shown: std::collections::HashSet<usize> = self.order().iter().copied().collect();
        let frames: Vec<usize> = self
            .analysis
            .moment_frames(self.cur)
            .into_iter()
            .filter(|j| shown.contains(j))
            .collect();
        pinned
            .filter(|p| frames.contains(p))
            .or_else(|| {
                self.analysis
                    .suggested_in(self.cur)
                    .filter(|s| frames.contains(s))
            })
            .or_else(|| {
                // The sharpest frame the filter shows.
                frames
                    .iter()
                    .copied()
                    .filter_map(|j| self.analysis.place(j).and_then(|p| p.rank).map(|r| (r, j)))
                    .min()
                    .map(|(_, j)| j)
            })
            .or_else(|| frames.first().copied())
    }

    /// Shift+P / Shift+X: decides the pinned frame without moving.
    pub fn decide_pinned(&mut self, d: Decision) {
        if let Some(i) = self.pinned() {
            self.decide_at(i, d);
        }
    }

    /// Decides photo `i` without moving.
    pub fn decide_at(&mut self, i: usize, d: Decision) {
        let Some(p) = self.lib.photos.get(i) else {
            return;
        };
        let k = session::key(p);
        self.remember(i, if self.by_mouse { "mouse" } else { "key" });
        let name = self.name_of(i);
        let all = self.all_photos();
        self.apply_edits(vec![(k, Edit::Decide(Some(d)))], &all);
        self.flash_decision(d, &name);
    }

    /// The frames shown by the current view, in order (empty for a single photo). Only frames
    /// the filter shows.
    pub fn view_set(&mut self) -> Vec<usize> {
        let shown: std::collections::HashSet<usize> = self.order().iter().copied().collect();
        let frames = match self.view {
            View::Single => return Vec::new(),
            View::Winner { .. } => return self.winner_photos(),
            View::Compare { .. } => {
                let pinned = self.pinned();
                let rest: Vec<usize> = self
                    .analysis
                    .moment_frames(self.cur)
                    .into_iter()
                    .filter(|j| Some(*j) != pinned && shown.contains(j))
                    .collect();
                // Pages of three beside the pinned frame, holding still while you step
                // within them; the current frame is always on screen.
                let k = (COMPARE_MAX - 1).min(rest.len()).max(1);
                let pos = rest.iter().position(|&j| j == self.cur).unwrap_or(0);
                let start = ((pos / k) * k).min(rest.len().saturating_sub(k));
                let mut set: Vec<usize> = pinned.into_iter().collect();
                set.extend(rest.iter().skip(start).take(k));
                return set;
            }
            View::Survey { .. } => self.analysis.moment_frames(self.cur),
            View::Burst { .. } | View::Faces { .. } => self.analysis.burst_frames(self.cur),
        };
        frames.into_iter().filter(|j| shown.contains(j)).collect()
    }

    /// Where each tile of the moment view was drawn in the last frame, with its photo (tests).
    pub fn view_rects(&self) -> &[(usize, Rect)] {
        &self.view_tiles
    }

    /// What to decode for the moment view: its frames, at the size they are drawn.
    pub(super) fn view_wants(&mut self, wanted: Vec<Key>) -> Vec<Key> {
        if self.view == View::Single {
            return wanted;
        }
        let set = self.view_set();
        let level = match set.len() {
            // The faces are cut out by themselves.
            0..=9 if !self.shows_faces() => Level::Screen,
            _ => Level::Thumb,
        };
        let full = self.zoom.scale.is_some() && set.len() <= COMPARE_MAX;
        let mut w: Vec<Key> = Vec::with_capacity(wanted.len() + 2 * set.len());
        w.extend(wanted.iter().take(3).copied());
        for &i in &set {
            if let Some(p) = self.lib.photos.get(i) {
                if full {
                    w.push((p.id, Level::Full));
                }
                w.push((p.id, level));
            }
        }
        for k in wanted.into_iter().skip(3) {
            if !w.contains(&k) {
                w.push(k);
            }
        }
        w
    }

    /// Draws the moment view in `rect`; false (and back to a single photo) if there is
    /// nothing to show.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub(super) fn moment_view(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        response: &egui::Response,
    ) -> bool {
        let set = self.view_set();
        if set.len() < 2 {
            self.view = View::Single;
            return false;
        }
        let p = theme::current(ui.ctx());
        let painter = ui.painter_at(rect);
        let ppp = ui.ctx().pixels_per_point();
        let n = set.len();
        // Compare: a row, or 2 × 2 when the area is not wide. Survey and Burst: a grid as
        // square as the area allows.
        let (cols, rows) = if matches!(self.view, View::Compare { .. }) {
            if n <= 2 || rect.width() > rect.height() * 2.2 {
                (n, 1)
            } else {
                (2, n.div_ceil(2))
            }
        } else {
            grid_for(n, rect.size())
        };
        let gap = UNIT / 2.0;
        #[allow(clippy::cast_precision_loss)] // a few tiles
        let tile = Vec2::new(
            (rect.width() - gap * (cols as f32 + 1.0)) / cols as f32,
            (rect.height() - gap * (rows as f32 + 1.0)) / rows as f32,
        );
        let tz = match (self.view, self.zoom.scale) {
            (_, None) => TileZoom::Fit,
            (View::Compare { .. }, Some(s)) => TileZoom::Synced(s / ppp, self.zoom.center),
            (_, Some(s)) => TileZoom::Own(s / ppp),
        };
        let pinned = self.pinned();
        let small = tile.y < 10.0 * UNIT;
        let mut tiles = Vec::with_capacity(n);
        let mut clicked = None;
        let mut prev_moment = None;
        for (k, &idx) in set.iter().enumerate() {
            let Some(photo) = self.lib.photos.get(idx).cloned() else {
                continue;
            };
            #[allow(clippy::cast_precision_loss)]
            let min = rect.min
                + Vec2::new(
                    gap + (k % cols) as f32 * (tile.x + gap),
                    gap + (k / cols) as f32 * (tile.y + gap),
                );
            let t = Rect::from_min_size(min, tile);
            tiles.push((idx, t));
            let tp = painter.with_clip_rect(t);
            tp.rect_filled(t, CornerRadius::same(tokens::RADIUS / 2), p.surface);
            let bar_h = if small { 2.0 * UNIT } else { 3.0 * UNIT };
            let tex = match tz {
                TileZoom::Fit => self.textures.get((photo.id, Level::Screen)),
                _ => self
                    .textures
                    .get((photo.id, Level::Full))
                    .or_else(|| self.textures.get((photo.id, Level::Screen))),
            }
            .or_else(|| self.textures.get((photo.id, Level::Thumb)));
            if let Some(tex) = tex {
                let size = upright_size(&photo).unwrap_or_else(|| tex.resolution_vec2());
                let mut view = t.shrink(UNIT / 2.0);
                let img = match tz {
                    TileZoom::Fit => {
                        view.min.y = t.min.y + bar_h;
                        let s = (view.width() / size.x).min(view.height() / size.y);
                        Rect::from_center_size(view.center(), size * s)
                    }
                    TileZoom::Synced(s, _) | TileZoom::Own(s) if s > 0.0 => {
                        let mut c = match tz {
                            TileZoom::Synced(_, c) => c,
                            _ => focus_at(&photo).map_or(size / 2.0, |f| f * size),
                        };
                        for axis in 0..2 {
                            let half = view.size()[axis] / 2.0 / s;
                            c[axis] = if size[axis] * s <= view.size()[axis] {
                                size[axis] / 2.0
                            } else {
                                c[axis].clamp(half, size[axis] - half)
                            };
                        }
                        Rect::from_min_size(view.center() - c * s, size * s)
                    }
                    _ => Rect::from_center_size(view.center(), size),
                };
                tp.image(
                    tex.id(),
                    img,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                self.painted.push(photo.id);
                self.overlays_on(&tp, img, photo.id, tz != TileZoom::Fit);
            } else {
                tp.text(
                    t.center(),
                    egui::Align2::CENTER_CENTER,
                    "Loading…",
                    egui::FontId::proportional(tokens::SIZE_SMALL),
                    p.text2,
                );
            }
            // The strip on top: name, score and rank; the suggested frame marked in amber.
            let place = self.analysis.place(idx).cloned().unwrap_or_default();
            let bar = Rect::from_min_size(t.min, Vec2::new(t.width(), bar_h));
            tp.rect_filled(bar, CornerRadius::ZERO, p.surface.gamma_multiply(0.85));
            let font = egui::FontId::proportional(if small { 10.0 } else { tokens::SIZE_SMALL });
            let compare = matches!(self.view, View::Compare { .. });
            let score = match (place.score, self.analysis.measured(photo.id)) {
                _ if self.analysis.by_face => match self.quality(idx) {
                    Some((s, _)) => s.to_string(),
                    None => "–".to_owned(),
                },
                (Some(s), _) => match place.of_best {
                    Some(b) if compare && !small => format!("{s} · {b} % of best"),
                    _ => s.to_string(),
                },
                (None, Some(None)) => "not measured".to_owned(),
                _ => "measuring…".to_owned(),
            };
            // Tags from the right first, so the name and score can stop short of them.
            let mut tag_x = bar.max.x - UNIT / 2.0;
            let mut tag = |text: &str, fill: Color32| {
                let galley = tp.layout_no_wrap(text.to_owned(), font.clone(), Color32::BLACK);
                let size = galley.size() + Vec2::new(8.0, 2.0);
                let r = Rect::from_min_size(
                    Pos2::new(tag_x - size.x, bar.center().y - size.y / 2.0),
                    size,
                );
                tp.rect_filled(r, CornerRadius::same(3), fill);
                tp.galley(r.min + Vec2::new(4.0, 1.0), galley, Color32::BLACK);
                tag_x = r.min.x - 4.0;
            };
            if place.marks.suggested {
                tag(if small { "◆" } else { "Suggested" }, tokens::SUGGEST);
            }
            if pinned == Some(idx) && !small {
                tag("Pinned", p.accent);
            }
            if place.marks.soft && !small {
                tag("Soft", p.text2);
            }
            let label = if small {
                score
            } else {
                format!("{}  ·  {score}", photo.name)
            };
            let text_clip = Rect::from_min_max(bar.min, Pos2::new(tag_x, bar.max.y));
            painter.with_clip_rect(text_clip.intersect(t)).text(
                bar.left_center() + Vec2::new(UNIT / 2.0, 0.0),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                p.text,
            );
            // A new moment in the Burst view: a bar on its first frame's left edge.
            if matches!(self.view, View::Burst { .. }) {
                if prev_moment.is_none_or(|m| m != place.moment) {
                    painter.rect_filled(
                        Rect::from_min_size(
                            t.min - Vec2::new(gap * 0.75, 0.0),
                            Vec2::new(3.0, t.height()),
                        ),
                        CornerRadius::same(1),
                        tokens::SUGGEST.gamma_multiply(0.8),
                    );
                }
                prev_moment = Some(place.moment);
            }
            let border = match self.cull.marks(&photo).decision {
                Some(Decision::Pick) => Some(tokens::PICK),
                Some(Decision::Reject) => Some(tokens::REJECT),
                None => None,
            };
            if let Some(c) = border {
                tp.rect_stroke(
                    t.shrink(1.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(2.0, c),
                    egui::StrokeKind::Inside,
                );
            }
            if idx == self.cur {
                painter.rect_stroke(
                    t,
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(2.0, p.accent),
                    egui::StrokeKind::Outside,
                );
            }
            if (response.clicked() || response.secondary_clicked())
                && response
                    .interact_pointer_pos()
                    .is_some_and(|pos| t.contains(pos))
            {
                clicked = Some(idx);
            }
            let name = photo.name.clone();
            ui.interact(t, response.id.with(("tile", idx)), Sense::hover())
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Frame {name}"))
                });
        }
        self.view_tiles = tiles;
        if let Some(i) = clicked {
            if self.mouse_culls {
                self.clicked = Some((i, response.clicked()));
            } else if response.clicked() {
                self.go(i);
            }
        }
        if let TileZoom::Synced(s, _) = tz
            && response.dragged()
        {
            self.zoom.center -= response.drag_delta() / s;
        }
        if response.middle_clicked() || (response.double_clicked() && !self.mouse_culls) {
            self.toggle_zoom();
        }
        true
    }
}

/// Columns and rows for `n` tiles in `area`, keeping tiles near the photos' 3:2 shape.
fn grid_for(n: usize, area: Vec2) -> (usize, usize) {
    let mut best = (n, 1);
    let mut best_size = 0.0f32;
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        #[allow(clippy::cast_precision_loss)] // a few tiles
        let (w, h) = (area.x / cols as f32, area.y / rows as f32);
        // The largest 3:2 photo that fits the tile.
        let size = (w / 1.5).min(h);
        if size > best_size {
            best_size = size;
            best = (cols, rows);
        }
    }
    best
}

/// A photo's upright preview size, when known.
pub(super) fn upright_size(p: &crate::library::Photo) -> Option<Vec2> {
    let i = p.meta.as_ref()?.inspection.as_ref()?;
    let (w, h) = i.preview.as_ref()?.upright_size(i.metadata.orientation);
    #[allow(clippy::cast_precision_loss)] // image sizes are far below 2^24
    Some(Vec2::new(w as f32, h as f32))
}

/// A photo's focus point as fractions of the frame.
fn focus_at(p: &crate::library::Photo) -> Option<Vec2> {
    let f = p
        .meta
        .as_ref()?
        .inspection
        .as_ref()?
        .metadata
        .focus
        .as_ref()?;
    #[allow(clippy::cast_possible_truncation)] // fractions
    Some(Vec2::new(f.x as f32, f.y as f32))
}
