// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Close-up panel: the animal's face, wherever the camera focused; without a face, the whole
//! animal. The user can drag it to another place, or click a spot to see it at 100 %; that place
//! is then kept for every frame of the burst. Thin circles show the face and the eye.

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{Color32, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2};
use imai_vision::clarity::Verdict;

use super::{CLOSEUP_DWELL, Viewer};
use crate::analysis::captured_seconds;
use crate::closeup::Ask;
use crate::library::Photo;
use crate::notes::assess::ToldFace;
use crate::notes::report::Assessed;
use crate::pipeline::Level;
use crate::theme::{self, UNIT, tokens};

/// How much of the face's surroundings is shown, as times its size.
const FACE: f32 = 1.7;
/// How much of the photo's short side is shown around a focus point.
const AROUND_FOCUS: f32 = 0.2;
/// The room left around everything in a wide view, as times its size.
const ROOM: f32 = 1.25;
/// Parts kept on the graphics card, each no bigger than the panel.
const KEPT: usize = 32;

/// The Close-up can be this much closer than usual, and this much wider.
const ZOOM: (f32, f32) = (0.5, 12.0);
/// A turn of the wheel by this many points looks e times closer.
const WHEEL: f32 = 250.0;
/// With the wheel turned this near the middle (of the panel's size), the place stays the same.
const MIDDLE: f32 = 0.15;
/// Bursts this many seconds later are still of the same animal, as far as anyone knows.
const SAME_SCENE: f64 = 600.0;

/// Where the user put the Close-up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hand {
    /// The photo it was in, by its id.
    pub of: usize,
    /// As fractions of the frame.
    pub at: Vec2,
}

/// A part of a photo on the graphics card.
pub(super) struct Shown {
    ask: Ask,
    area: [f32; 4],
    texture: TextureHandle,
}

/// Where the Close-up looks, in full-preview pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// The middle.
    pub at: Vec2,
    /// How many pixels high.
    pub high: f32,
    /// What is there.
    pub what: &'static str,
    /// More than the face: nothing of it may be cut off, so bars beside the photo are fine, and
    /// what matters is marked.
    pub wide: bool,
}

/// What is known about where a photo is sharp, as fractions of the frame.
#[derive(Debug, Clone, Copy, Default)]
struct Known {
    /// Middle and half size (of the width).
    head: Option<[f32; 3]>,
    /// It surely is a face.
    sure: bool,
    eye: Option<[f32; 3]>,
    animal: Option<[f32; 4]>,
    /// Where the camera focused: middle and size (of the width and the height; 0 if only a point
    /// is known).
    focus: Option<[f32; 4]>,
    /// Where the user put the Close-up.
    hand: Option<[f32; 2]>,
}

impl Known {
    /// Where to look in a photo of size `full`, shown in `shape` screen pixels.
    fn look(&self, full: Vec2, shape: Vec2) -> Look {
        let short = full.min_elem();
        let actual = shape.y.min(short);
        let on = |[x, y, r]: [f32; 3]| {
            let half = Vec2::splat(r * full.x);
            Rect::from_center_size((Vec2::new(x, y) * full).to_pos2(), half * 2.0)
        };
        // All of `r` in view, but never blown up beyond 100 %.
        let all_of = |r: Rect, what| {
            let size = r.size() * ROOM;
            Look {
                at: r.center().to_vec2(),
                high: size.y.max(size.x * shape.y / shape.x).max(actual),
                what,
                wide: true,
            }
        };
        let spot = self
            .focus
            .map(|[x, y, ..]| (Vec2::new(x, y) * full).to_pos2());
        let animal = self.animal.map(|[x0, y0, x1, y1]| {
            Rect::from_min_max(
                (Vec2::new(x0, y0) * full).to_pos2(),
                (Vec2::new(x1, y1) * full).to_pos2(),
            )
        });
        let around = |at: Vec2, what| Look {
            at,
            high: (short * AROUND_FOCUS).max(actual),
            what,
            wide: false,
        };
        // The whole face with a little around it.
        let face = |h: [f32; 3]| (h[2] * full.x * 2.0 * FACE).clamp(actual, short);
        if let Some([x, y]) = self.hand {
            return Look {
                at: Vec2::new(x, y) * full,
                high: self.head.map_or((short * AROUND_FOCUS).max(actual), face),
                what: "Where you put it",
                wide: false,
            };
        }
        match (self.head, animal, spot) {
            (Some(h), _, _) => Look {
                at: on(h).center().to_vec2(),
                high: face(h),
                what: if self.sure { "The face" } else { "The animal" },
                wide: false,
            },
            (None, Some(a), f) => {
                let all = f.map_or(a, |f| a.union(Rect::from_pos(f)));
                all_of(all, "The animal, no face found")
            }
            // Not looked at yet, or nothing found: with eye detection the face is there.
            (None, None, Some(f)) => around(f.to_vec2(), "The focus point"),
            (None, None, None) => around(full / 2.0, "The centre (no focus point shown)"),
        }
    }
}

impl Viewer {
    fn known(&self) -> Known {
        self.known_of(self.cur)
    }

    /// Where to look in photo `i` of size `full`, in a box of `shape` screen pixels, and the part
    /// of it to cut out: the face, or without `face` the whole animal.
    pub(super) fn cut_part(&self, i: usize, full: Vec2, shape: Vec2, face: bool) -> Option<Ask> {
        let mut known = self.known_of(i);
        known.hand = None;
        if !face && known.animal.is_some() {
            (known.head, known.eye, known.focus) = (None, None, None);
        }
        let (corner, size) = cut_out(full, shape, known.look(full, shape));
        Some(part_of(self.lib.photos.get(i)?, full, corner, size, shape))
    }

    /// Where the face of the photo in hand is, whatever the Close-up panel shows.
    pub(super) fn face_look(&self, full: Vec2, shape: Vec2) -> Look {
        let mut known = self.known();
        known.hand = None;
        known.look(full, shape)
    }

    #[allow(clippy::cast_possible_truncation)] // fractions
    fn known_of(&self, i: usize) -> Known {
        let photo = self.lib.photos.get(i);
        let focus = photo
            .and_then(focus_of)
            .map(|f| [f.x, f.y, f.width, f.height].map(|v| v as f32))
            .filter(|f| f.iter().all(|v| (0.0..=1.0).contains(v)));
        let hand = self.hand_in(i).map(|v| [v.x, v.y]).or_else(|| {
            // Shown as the face, and not measured there yet.
            let told = self.notes.told_face(&super::notes::id(photo?))?;
            self.assessed(i).is_none().then_some(told.at)
        });
        let Some(a) = self.assessed(i) else {
            return Known {
                focus,
                hand,
                ..Known::default()
            };
        };
        Known {
            head: a.head,
            sure: a.face().is_some(),
            eye: a.eye.at(),
            animal: a.animal,
            focus,
            hand,
        }
    }

    /// Where the user's own place for the Close-up is in photo `i`: moved with the animal in the
    /// other frames of its burst, and in the bursts after it until a face is found by itself.
    fn hand_in(&self, i: usize) -> Option<Vec2> {
        let photo = self.lib.photos.get(i)?;
        let here = self.hands.get(&photo.id);
        if let Some(h) = here.filter(|h| h.of == photo.id) {
            return Some(h.at);
        }
        let hand = here.or(self.carried.as_ref())?;
        let from = self.lib.photos.iter().position(|q| q.id == hand.of)?;
        if here.is_none() {
            let since = captured_seconds(photo)? - captured_seconds(self.lib.photos.get(from)?)?;
            if !(0.0..=SAME_SCENE).contains(&since) {
                return None;
            }
        }
        let face = |a: &Assessed| a.face();
        let animal = |a: &Assessed| {
            let [x0, y0, x1, y1] = a.animal?;
            let r = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
            (r.width() > 0.0 && r.height() > 0.0).then_some(r)
        };
        let (was, is) = (self.assessed(from), self.assessed(i));
        let (was_face, is_face) = (was.as_ref().and_then(face), is.as_ref().and_then(face));
        let to = match (was_face, is_face) {
            // Another place than the face Imai found, in the same burst: beside the face again.
            (Some(a), Some(b)) if here.is_some() && a[2] > 0.0 => {
                let off = hand.at - Vec2::new(a[0], a[1]);
                Vec2::new(b[0], b[1]) + off * (b[2] / a[2])
            }
            // Found here, though not where the user put it: what the user was looking for.
            (_, Some(_)) => return None,
            _ => {
                let was = was.as_ref().and_then(animal);
                let was = was.filter(|r| r.expand(0.05).contains(hand.at.to_pos2()));
                match (was, is.as_ref().and_then(animal)) {
                    (Some(a), Some(b)) => {
                        b.min.to_vec2() + (hand.at - a.min.to_vec2()) / a.size() * b.size()
                    }
                    _ => hand.at,
                }
            }
        };
        Some(to.clamp(Vec2::ZERO, Vec2::splat(1.0)))
    }

    /// Where the Close-up looks in a photo of size `full`, shown in `shape` screen pixels.
    pub fn closeup_at(&self, full: Vec2, shape: Vec2) -> Look {
        self.closeup_of(self.cur, full, shape)
    }

    fn closeup_of(&self, i: usize, full: Vec2, shape: Vec2) -> Look {
        let k = self.known_of(i);
        let mut look = k.look(full, shape);
        if !self.closeup_actual {
            if (self.closeup_zoom - 1.0).abs() > 0.01 {
                // Closer by the wheel: twice as large as the photo's own pixels at most.
                let short = full.min_elem();
                let least = (shape.y / 2.0).min(short);
                look.high = (look.high / self.closeup_zoom).clamp(least, short.max(look.high));
                look.wide &= self.closeup_zoom < 1.0;
            }
            return look;
        }
        // 100 %, at one place rather than between two.
        let hand = k.hand.map(|[x, y]| (Vec2::new(x, y), "Where you put it"));
        let eye = k.eye.map(|[x, y, _]| (Vec2::new(x, y), "The eye"));
        let head = k.head.map(|[x, y, _]| (Vec2::new(x, y), "The face"));
        let focus = k
            .focus
            .map(|[x, y, ..]| (Vec2::new(x, y), "The focus point"));
        let (at, what) = hand
            .or(eye)
            .or(head)
            .or(focus)
            .map_or((look.at, look.what), |(at, what)| (at * full, what));
        Look {
            at,
            high: shape.y.min(full.min_elem()),
            what,
            wide: false,
        }
    }

    /// The part of photo `i` the Close-up would show in `shape` screen pixels.
    pub(super) fn ask_look(&self, i: usize, shape: Vec2) -> Option<Ask> {
        let photo = self.lib.photos.get(i)?;
        let full = super::views::upright_size(photo).filter(|s| s.min_elem() >= 1.0)?;
        let (corner, size) = cut_out(full, shape, self.closeup_of(i, full, shape));
        Some(part_of(photo, full, corner, size, shape))
    }

    /// The Close-up has photo `i`'s part, or is making it.
    pub(super) fn has_part(&self, i: usize) -> bool {
        let Some(id) = self.lib.photos.get(i).map(|p| p.id) else {
            return false;
        };
        self.parts.iter().any(|s| s.ask.id == id)
            || self.parts_ahead.iter().any(|a| a.id == id)
            || self.part_asked.as_ref().is_some_and(|a| a.id == id)
    }

    /// Photo `i` in `pic`, with the same part of it in view, from top to bottom, as the Close-up
    /// would show in `like` screen pixels: the photo as it is there already, and over it whatever
    /// was cut out of it in more detail. The painter is clipped to `pic`.
    pub(super) fn paint_look(&mut self, painter: &egui::Painter, i: usize, pic: Rect, like: Vec2) {
        let Some(photo) = self.lib.photos.get(i) else {
            return;
        };
        let (id, known) = (photo.id, super::views::upright_size(photo));
        let whole = self.textures.get((id, Level::Screen));
        let whole = whole.or_else(|| self.textures.get((id, Level::Thumb)));
        let full = known
            .or_else(|| whole.as_ref().map(TextureHandle::resolution_vec2))
            .filter(|s| s.min_elem() >= 1.0);
        let painter = painter.with_clip_rect(pic.intersect(painter.clip_rect()));
        let Some(full) = full else {
            still_loading(&painter, pic);
            return;
        };
        let look = self.closeup_of(i, full, like);
        let (corner, size) = cut_out(full, pic.size(), look);
        let scale = pic.width() / size.x;
        let img = Rect::from_min_size(pic.min - corner * scale, full * scale);
        let on = |x: f32, y: f32| img.min + Vec2::new(x, y) * img.size();
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let parts = self.parts.iter().filter(|s| s.ask.id == id);
        let mut layers: Vec<(TextureHandle, [f32; 4])> =
            parts.map(|s| (s.texture.clone(), s.area)).collect();
        layers.extend(self.face_part(id));
        // The finest on top.
        let fine =
            |(t, a): &(TextureHandle, [f32; 4])| t.resolution_vec2().x / (a[2] - a[0]).max(1e-6);
        layers.sort_by(|a, b| fine(a).total_cmp(&fine(b)));
        if whole.is_none() && layers.is_empty() {
            still_loading(&painter, pic);
            return;
        }
        if let Some(t) = whole {
            painter.image(t.id(), img, uv, Color32::WHITE);
        }
        for (t, [x0, y0, x1, y1]) in layers {
            let at = Rect::from_min_max(on(x0, y0), on(x1, y1));
            painter.image(t.id(), at, uv, Color32::WHITE);
        }
        self.painted.push(id);
    }

    /// The wheel over faces beside each other: all of them closer, or wider, as the Close-up.
    pub(super) fn zoom_looks(&mut self, turned: f32) {
        self.closeup_actual = false;
        self.closeup_zoom = (self.closeup_zoom * (turned / WHEEL).exp()).clamp(ZOOM.0, ZOOM.1);
    }

    /// Whether the eye is sharp, or else the face, in words, and whether it is a warning.
    fn sharpness_in_words(&self) -> (&'static str, bool) {
        let Some(a) = self.assessed(self.cur) else {
            return ("", false);
        };
        match (a.closer, a.verdict) {
            (Some(_), Verdict::Sharp) if a.eye_sharp() == Some(true) => (" · eye sharp", false),
            (Some(_), Verdict::Sharp) => (" · face sharp", false),
            (Some(_), Verdict::Unknown) => (" · not sure how sharp", false),
            (Some(_), _) => (" · face soft", true),
            (None, _) => ("", false),
        }
    }

    /// Puts the Close-up at `at` (fractions of the frame) for every frame of the photo's burst.
    pub fn put_closeup(&mut self, at: Vec2) {
        let mut frames = self.analysis.burst_frames(self.cur);
        if !frames.contains(&self.cur) {
            frames.push(self.cur);
        }
        let ids: Vec<usize> = frames
            .iter()
            .filter_map(|&i| self.lib.photos.get(i).map(|p| p.id))
            .collect();
        let Some(of) = self.current().map(|p| p.id) else {
            return;
        };
        let at = at.clamp(Vec2::ZERO, Vec2::splat(1.0));
        let hand = Hand { of, at };
        for id in ids {
            self.hands.insert(id, hand);
        }
        self.carried = Some(hand);
    }

    /// The Close-up looks `factor` times closer, around `spot` (fractions of the photo) if that is
    /// not near its middle. It stays so for the next photos.
    fn zoom_closeup(&mut self, factor: f32, full: Vec2, screen: Vec2, spot: Option<Vec2>) {
        let before = self.closeup_at(full, screen);
        if self.closeup_actual {
            // From 100 % on.
            self.closeup_actual = false;
            self.closeup_zoom = 1.0;
            let usual = self.closeup_at(full, screen).high;
            self.closeup_zoom = usual / before.high.max(1.0);
        }
        self.closeup_zoom = (self.closeup_zoom * factor).clamp(ZOOM.0, ZOOM.1);
        let after = self.closeup_at(full, screen);
        if let Some(spot) = spot {
            // What is under the pointer stays there.
            let middle = before.at / full;
            self.put_closeup(spot - (spot - middle) * (after.high / before.high.max(1.0)));
        }
    }

    /// The face is where the user put the Close-up: the burst is measured again there, and
    /// finding faces learns from it. In the other frames it is looked for around the same part of
    /// the animal.
    pub fn this_is_the_face(&mut self) {
        let Some(at) = self.hand_in(self.cur) else {
            return;
        };
        let mut frames = self.analysis.burst_frames(self.cur);
        if !frames.contains(&self.cur) {
            frames.push(self.cur);
        }
        let animal = |v: &Self, i: usize| {
            let [x0, y0, x1, y1] = v.assessed(i)?.animal?;
            let r = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
            (r.width() > 0.0 && r.height() > 0.0).then_some(r)
        };
        let here = animal(self, self.cur).filter(|r| r.expand(0.05).contains(at.to_pos2()));
        let mut told = Vec::new();
        for i in frames {
            let Some(p) = self.lib.photos.get(i) else {
                continue;
            };
            let exact = i == self.cur;
            let place = match (here, animal(self, i)) {
                (Some(a), Some(b)) if !exact => {
                    b.min + (at.to_pos2() - a.min) / a.size() * b.size()
                }
                _ => at.to_pos2(),
            };
            let at = [place.x.clamp(0.0, 1.0), place.y.clamp(0.0, 1.0)];
            told.push((super::notes::id(p), ToldFace { at, exact }));
            self.hands.remove(&p.id);
        }
        self.notes.tell_faces(told);
        self.carried = None;
        self.closeup_actual = false;
    }

    /// The Close-up finds its place by itself again in this burst, and a face shown is taken
    /// back.
    pub fn free_closeup(&mut self) {
        let mut frames = self.analysis.burst_frames(self.cur);
        frames.push(self.cur);
        let ids: Vec<String> = frames
            .iter()
            .filter_map(|&i| self.lib.photos.get(i).map(super::notes::id))
            .collect();
        self.notes.untell_faces(&ids);
        for i in frames {
            if let Some(p) = self.lib.photos.get(i) {
                self.hands.remove(&p.id);
            }
        }
        self.carried = None;
        self.closeup_zoom = 1.0;
        self.closeup_actual = false;
    }

    /// Whether the Close-up of photo `i` is ready to be shown (tests).
    pub fn closeup_is_ready(&self, i: usize) -> bool {
        let p = self.lib.photos.get(i);
        p.is_some_and(|p| self.parts.iter().any(|s| s.ask.id == p.id))
    }

    /// Whether the Close-up shows the current photo in full detail (tests).
    pub fn closeup_shows_current(&self) -> bool {
        self.current()
            .is_some_and(|p| self.parts.iter().any(|s| s.ask.id == p.id))
    }

    /// Forgets the parts of photos shown so far.
    pub(super) fn forget_parts(&mut self) {
        self.closeup.forget();
        self.parts.clear();
        self.part_asked = None;
        self.parts_ahead.clear();
    }

    /// Has the Close-ups of the next photos made before they are shown, each on its face. Only
    /// once this one is there, and only where Imai has looked for the face.
    fn prepare_parts(&mut self, screen: Vec2) {
        let most = if self.removable {
            AHEAD_ON_CARD
        } else {
            self.closeup.how_far_ahead()
        };
        let cur = self.cur;
        let order = self.order();
        let at = crate::pipeline::position_in(order, cur);
        let mut next: Vec<usize> = order.iter().skip(at + 1).take(most).copied().collect();
        // The one before is beside it; coming along the filmstrip it is there already.
        next.extend(at.checked_sub(1).and_then(|n| order.get(n)).copied());
        let looks = self.notes.no_finder.is_none();
        let asks: Vec<Ask> = next
            .into_iter()
            .filter(|&i| !looks || self.assessed(i).is_some())
            .filter_map(|i| {
                let photo = self.lib.photos.get(i)?;
                let full = super::views::upright_size(photo).filter(|s| s.min_elem() >= 1.0)?;
                let (corner, size) = cut_out(full, screen, self.closeup_of(i, full, screen));
                Some(part_of(photo, full, corner, size, screen))
            })
            .filter(|a| !self.parts.iter().any(|p| p.ask == *a))
            .collect();
        if asks != self.parts_ahead {
            self.closeup.ask_ahead(asks.clone());
            self.parts_ahead = asks;
        }
    }

    /// Takes in the parts that are ready, and asks for `ask` unless it is there or on its way.
    fn fetch_part(&mut self, ctx: &egui::Context, ask: Ask, screen: Vec2) {
        for part in self.closeup.take() {
            let texture = ctx.load_texture(
                format!("close-up-{}", part.ask.id),
                egui::ImageData::Color(part.image),
                TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    ..TextureOptions::LINEAR
                },
            );
            self.parts.retain(|p| p.ask.id != part.ask.id);
            if self.parts.len() >= KEPT {
                self.parts.remove(0);
            }
            self.parts.push(Shown {
                ask: part.ask,
                area: part.area,
                texture,
            });
        }
        let there = self.parts.iter().any(|p| p.ask == ask);
        if there || self.closeup.has_failed(ask.id) {
            #[allow(clippy::cast_precision_loss)] // a panel's pixels
            self.prepare_parts(screen);
        }
        if there || self.part_asked.as_ref() == Some(&ask) {
            return;
        }
        let shown = self.cur_since.elapsed();
        if shown < CLOSEUP_DWELL {
            if self.part_asked.as_ref().is_some_and(|a| a.id != ask.id) {
                self.closeup.never_mind();
                self.part_asked = None;
            }
            // Moving through photos does not decode every full preview.
            ctx.request_repaint_after(CLOSEUP_DWELL.saturating_sub(shown));
            return;
        }
        self.closeup.ask(ask.clone());
        self.part_asked = Some(ask);
    }

    /// The Close-up panel, following the current photo. Dragging moves what it shows, a click
    /// shows the spot clicked at 100 % and the next one goes back, a double click lets it find
    /// the face by itself again.
    #[allow(clippy::too_many_lines)] // one panel, top to bottom
    pub fn closeup_panel(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        // All of the panel but a line of words below it.
        let wide = ui.available_width().max(1.0);
        let line = tokens::SIZE_SMALL * 1.5 + ui.spacing().item_spacing.y;
        let shape = Vec2::new(
            wide,
            (ui.available_height() - line).clamp(2.0 * UNIT, wide.max(2.0 * UNIT)),
        );
        let (rect, response) = ui.allocate_exact_size(shape, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let whole = self
            .textures
            .get((photo.id, Level::Screen))
            .or_else(|| self.textures.get((photo.id, Level::Thumb)));
        let Some(full) = self
            .full_size()
            .or_else(|| whole.as_ref().map(TextureHandle::resolution_vec2))
            .filter(|s| s.min_elem() >= 1.0)
        else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
            return;
        };
        let screen = shape * ui.ctx().pixels_per_point();
        let look = self.closeup_at(full, screen);
        let (corner, size) = cut_out(full, screen, look);
        self.fetch_part(
            ui.ctx(),
            part_of(&photo, full, corner, size, screen),
            screen,
        );

        // The photo as it is on screen already, and over it the part in full detail.
        let scale = shape.x / size.x;
        let img = Rect::from_min_size(rect.min - corner * scale, full * scale);
        let on = |x: f32, y: f32| img.min + Vec2::new(x, y) * img.size();
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        if let Some(t) = whole {
            painter.image(t.id(), img, uv, Color32::WHITE);
        }
        // What the user does with it shows in the next frame.
        let spot = |at: Pos2| (at - img.min) / img.size();
        if response.double_clicked() {
            self.free_closeup();
        } else if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            if self.closeup_actual {
                self.closeup_actual = false;
            } else {
                self.put_closeup(spot(at));
                self.closeup_actual = true;
            }
        } else if response.dragged() && response.drag_delta() != Vec2::ZERO {
            let middle = spot(rect.center());
            self.put_closeup(middle - response.drag_delta() / img.size());
        }
        if response.hovered() {
            let turned = ui.input(|i| i.smooth_scroll_delta.y);
            if turned != 0.0 {
                // The panel, not what is around it.
                ui.input_mut(|i| i.smooth_scroll_delta.y = 0.0);
                let aside = response.hover_pos().filter(|at| {
                    let off = (*at - rect.center()) / rect.size();
                    off.abs().max_elem() > MIDDLE
                });
                self.zoom_closeup((turned / WHEEL).exp(), full, screen, aside.map(spot));
                ui.ctx().request_repaint();
            }
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let part = self.parts.iter().find(|s| s.ask.id == photo.id);
        if let Some(s) = part {
            let [x0, y0, x1, y1] = s.area;
            let at = Rect::from_min_max(on(x0, y0), on(x1, y1));
            painter.image(s.texture.id(), at, uv, Color32::WHITE);
        }

        let (words, warn) = self.sharpness_in_words();
        if self.show_focus {
            self.mark_focus(&painter, img);
        }
        if self.circles {
            self.draw_circles(&painter, img);
        }
        let note = if part.is_some() || self.closeup.has_failed(photo.id) {
            format!("{} at {:.0} %{words}", look.what, screen.x / size.x * 100.0)
        } else {
            format!("{}{words} · loading…", look.what)
        };
        let colour = if warn { tokens::SUGGEST } else { p.text2 };
        let dragged = response.dragged();
        ui.label(theme::fitted(ui, &note, wide, 1, colour));
        response.on_hover_text(if self.closeup_actual {
            "Drag to move, wheel to zoom. Click to go back. Double-click: find the face again."
        } else {
            "Drag to move, wheel to zoom. Click a spot to see it at 100 %. Both stay for the next \
             photos. Double-click: find the face again."
        });
        if self.can_be_shown && self.hand_in(self.cur).is_some() && !dragged {
            self.face_button(ui, rect, img);
        }
    }

    /// "This is the face", over the bottom of the panel, and the spot it means.
    fn face_button(&mut self, ui: &mut Ui, rect: Rect, img: Rect) {
        if let Some(at) = self.hand_in(self.cur) {
            let at = img.min + at * img.size();
            let line = Stroke::new(1.5, tokens::SUGGEST);
            let painter = ui.painter_at(rect);
            for d in [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)] {
                painter.line_segment([at - d * UNIT, at + d * UNIT], line);
            }
        }
        let size = Vec2::new((19.0 * UNIT).min(rect.width()), 3.5 * UNIT);
        let middle = rect.center_bottom() - Vec2::new(0.0, size.y / 2.0 + UNIT);
        let b = ui
            .put(
                Rect::from_center_size(middle, size),
                egui::Button::new("This is the face"),
            )
            .on_hover_text(
                "Imai measures this burst again, there, and learns where faces are. Double-click \
                 the picture to take it back.",
            );
        if b.clicked() {
            self.this_is_the_face();
        }
    }

    /// A very thin circle around the face and one around the eye.
    fn draw_circles(&self, painter: &egui::Painter, img: Rect) {
        let k = self.known();
        let line = Stroke::new(1.0, tokens::SUGGEST);
        for ([x, y, r], room) in k
            .head
            .map(|h| (h, 1.1))
            .into_iter()
            .chain(k.eye.map(|e| (e, 1.3)))
        {
            let at = img.min + Vec2::new(x, y) * img.size();
            painter.circle_stroke(at, (r * img.width() * room).max(3.0), line);
        }
    }

    /// Marks where the camera focused with a square.
    fn mark_focus(&self, painter: &egui::Painter, img: Rect) {
        let k = self.known();
        let dark = Color32::from_black_alpha(130);
        if let Some([x, y, w, h]) = k.focus {
            let middle = img.min + Vec2::new(x, y) * img.size();
            let view = painter.clip_rect();
            if !view.contains(middle) {
                // The camera focused elsewhere: which way, at the edge.
                let edge = view.shrink(1.25 * UNIT);
                let at = middle.clamp(edge.min, edge.max);
                let to = (middle - at).normalized() * UNIT;
                let side = Vec2::new(-to.y, to.x) * 0.7;
                let tip = [at + to, at - to * 0.3 + side, at - to * 0.3 - side];
                let line = Stroke::new(1.0, dark);
                let fill = theme::current(painter.ctx()).accent;
                painter.add(egui::Shape::convex_polygon(tip.to_vec(), fill, line));
                return;
            }
            // As large as the camera's focus area, as over the photo itself.
            let size = (Vec2::new(w, h) * img.size()).max(Vec2::splat(1.5 * UNIT));
            let at = Rect::from_center_size(img.min + Vec2::new(x, y) * img.size(), size);
            let missed = self.focus().is_some_and(|f| f.in_focus == Some(false));
            let colour = if missed {
                tokens::SUGGEST
            } else {
                theme::current(painter.ctx()).accent
            };
            for (w, c) in [(3.0, dark), (1.5, colour)] {
                let corner = CornerRadius::same(2);
                painter.rect_stroke(at, corner, Stroke::new(w, c), StrokeKind::Middle);
            }
        }
    }
}

/// In place of a picture that is not there yet.
pub(super) fn still_loading(painter: &egui::Painter, pic: Rect) {
    painter.text(
        pic.center(),
        egui::Align2::CENTER_CENTER,
        "Loading…",
        egui::FontId::proportional(tokens::SIZE_SMALL),
        theme::current(painter.ctx()).text2,
    );
}

/// Close-ups made ahead while photos are read from a card, which is slow and shared.
const AHEAD_ON_CARD: usize = 2;

fn focus_of(p: &Photo) -> Option<imai_raw::FocusArea> {
    p.meta.as_ref()?.inspection.as_ref()?.metadata.focus.clone()
}

/// The part of the photo in view, as asked of the worker.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a panel's pixels
fn part_of(photo: &Photo, full: Vec2, corner: Vec2, size: Vec2, screen: Vec2) -> Ask {
    let min = corner.max(Vec2::ZERO) / full;
    let max = (corner + size).min(full) / full;
    // Whole pixels of the photo, so nothing smaller asks again.
    let snap = |v: f32, n: f32| ((v * n).round() / n).clamp(0.0, 1.0);
    let most = ((max - min) * full * screen / size).round();
    Ask {
        id: photo.id,
        path: photo.path.clone(),
        area: [
            snap(min.x, full.x),
            snap(min.y, full.y),
            snap(max.x, full.x),
            snap(max.y, full.y),
        ],
        most: [most.x.max(1.0) as u32, most.y.max(1.0) as u32],
    }
}

/// The part of a photo of size `full` to show in a box shaped like `shape`: as high as the look
/// says and as much wider as the box is. Within the photo, unless the look is wide: then the
/// photo may leave room beside it, in the middle, but is never shown smaller than it fits.
/// Its corner and size.
fn cut_out(full: Vec2, shape: Vec2, look: Look) -> (Vec2, Vec2) {
    let each = full / shape;
    let most = if look.wide {
        each.max_elem()
    } else {
        each.min_elem()
    };
    let mut size = shape * (look.high / shape.y).min(most);
    if !look.wide {
        // Rounding may leave it a hair wider than the photo.
        size = size.min(full);
    }
    let mut corner = look.at - size / 2.0;
    for axis in 0..2 {
        let room = full[axis] - size[axis];
        corner[axis] = if room < 0.0 {
            room / 2.0
        } else {
            corner[axis].clamp(0.0, room)
        };
    }
    (corner, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z8: Vec2 = Vec2::new(8256.0, 5504.0);
    const PANEL: Vec2 = Vec2::new(400.0, 300.0);

    /// A bird on the left of the frame, looking left.
    fn bird(focus: (f32, f32)) -> Known {
        Known {
            head: Some([0.30, 0.40, 0.02]),
            sure: true,
            eye: None,
            animal: Some([0.27, 0.35, 0.60, 0.65]),
            focus: Some([focus.0, focus.1, 0.0, 0.0]),
            hand: None,
        }
    }

    fn seen(look: Look, full: Vec2, shape: Vec2, x: f32, y: f32) -> bool {
        let (min, size) = cut_out(full, shape, look);
        let p = Vec2::new(x, y) * full - min;
        p.x > 0.0 && p.y > 0.0 && p.x < size.x && p.y < size.y
    }

    #[test]
    fn the_face_is_shown_wherever_the_camera_focused_unless_the_user_moved_it() {
        for focus in [(0.30, 0.41), (0.55, 0.6), (0.99, 0.02)] {
            let mut k = bird(focus);
            let l = k.look(Z8, PANEL);
            assert_eq!((l.what, l.wide), ("The face", false));
            assert!(l.high < 0.12 * Z8.y, "{l:?}");
            assert!(seen(l, Z8, PANEL, 0.30, 0.40));
            k.hand = Some([0.5, 0.6]);
            let moved = k.look(Z8, PANEL);
            assert_eq!((moved.at, moved.high), (Z8 * Vec2::new(0.5, 0.6), l.high));
        }
    }

    #[test]
    fn whatever_was_measured_there_is_something_to_show() {
        // Places at and over the edges, no size at all, all shapes of panel: always numbers.
        let vals = [0.0, 0.003, 0.5, 1.0];
        for full in [Z8, Vec2::new(5504.0, 8256.0), Vec2::new(1.0, 1.0)] {
            for shape in [PANEL, Vec2::new(1.0, 16.0), Vec2::new(3000.0, 16.0)] {
                for (n, x) in vals.iter().enumerate() {
                    for y in vals {
                        for hand in [None, Some([*x, y])] {
                            let k = Known {
                                head: (n != 1).then_some([*x, y, *x]),
                                sure: false,
                                eye: None,
                                animal: (n != 2).then_some([*x, y, *x, y]),
                                focus: Some([y, *x, y, 0.0]),
                                hand,
                            };
                            let l = k.look(full, shape);
                            let (at, size) = cut_out(full, shape, l);
                            assert!(at.is_finite() && size.is_finite(), "{k:?} {l:?}");
                            assert!(size.min_elem() > 0.0, "{k:?} {full:?} {shape:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn without_a_face_the_whole_animal_is_shown() {
        let mut k = bird((0.4, 0.5));
        k.head = None;
        let l = k.look(Z8, PANEL);
        assert_eq!(l.what, "The animal, no face found");
        for (x, y) in [(0.27, 0.35), (0.60, 0.65)] {
            assert!(seen(l, Z8, PANEL, x, y));
        }
        // Not looked at yet.
        k.animal = None;
        assert_eq!(k.look(Z8, PANEL).what, "The focus point");
        k.focus = None;
        assert_eq!(k.look(Z8, PANEL).at, Z8 / 2.0);
    }

    #[test]
    fn the_close_up_stays_within_the_photo_whatever_the_panel() {
        // Regression: rounding made the part a hair wider than the photo, which ended the app.
        for w in 0..700u16 {
            let shape = Vec2::new(1.0, 0.75) * (128.0 + f32::from(w) * 0.551);
            for full in [Vec2::new(1337.0, 1920.0), Z8] {
                for high in [full.min_elem(), 400.0] {
                    let look = Look {
                        at: full * 0.98,
                        high,
                        what: "",
                        wide: false,
                    };
                    let (min, size) = cut_out(full, shape, look);
                    assert!(min.x >= 0.0 && min.y >= 0.0, "{shape:?} {min:?}");
                    let far = min + size;
                    assert!(far.x <= full.x + 0.01 && far.y <= full.y + 0.01);
                    assert!((size.x / size.y - shape.x / shape.y).abs() < 0.001);
                }
            }
        }
    }
}
