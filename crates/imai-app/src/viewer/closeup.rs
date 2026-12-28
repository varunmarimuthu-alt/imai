// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Close-up panel: the animal's face while it is sharp. When it is not and the camera
//! focused elsewhere, the head and the focus point together, both marked; without a face, the
//! whole animal.

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{Color32, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2};
use imai_vision::clarity::Verdict;

use super::{CLOSEUP_DWELL, Viewer};
use crate::closeup::Ask;
use crate::library::Photo;
use crate::notes::report::Eye;
use crate::pipeline::Level;
use crate::theme::{self, UNIT, tokens};

/// How much of the face's surroundings is shown, as times its size.
const FACE: f32 = 1.7;
/// How much of the photo's short side is shown around a focus point.
const AROUND_FOCUS: f32 = 0.2;
/// How far from the middle of the head the focus still counts as on it, as times half its size.
const ON_HEAD: f32 = 1.25;
/// The room left around everything in a wide view, as times its size.
const ROOM: f32 = 1.25;
/// Parts kept on the graphics card, each no bigger than the panel.
const KEPT: usize = 12;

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
    eye: Option<[f32; 3]>,
    animal: Option<[f32; 4]>,
    /// Where the camera focused: middle and size (of the width and the height; 0 if only a point
    /// is known).
    focus: Option<[f32; 4]>,
    /// The eye is sharp or, when that was not measured, the face is.
    sharp: bool,
}

impl Known {
    fn focus_off_head(&self, full: Vec2) -> bool {
        self.head.zip(self.focus).is_some_and(|([x, y, r], f)| {
            let away = ((Vec2::new(f[0], f[1]) - Vec2::new(x, y)) * full).abs();
            // An area that reaches the head may well have focused on it.
            let reach = Vec2::splat(r * full.x * ON_HEAD) + Vec2::new(f[2], f[3]) * full / 2.0;
            away.x > reach.x || away.y > reach.y
        })
    }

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
        match (self.head, animal, spot) {
            (Some(h), _, Some(f)) if !self.sharp && self.focus_off_head(full) => {
                let beside = animal.is_some_and(|a| !a.expand(short * 0.02).contains(f));
                let what = if beside {
                    "Focus beside the animal"
                } else {
                    "Focus off the head"
                };
                all_of(on(h).union(Rect::from_pos(f)), what)
            }
            (Some(h), _, _) => Look {
                at: on(h).center().to_vec2(),
                // The whole face with a little around it.
                high: (h[2] * full.x * 2.0 * FACE).clamp(actual, short),
                what: "The face",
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
    #[allow(clippy::cast_possible_truncation)] // fractions
    fn known(&self) -> Known {
        let focus = self
            .focus()
            .map(|f| [f.x, f.y, f.width, f.height].map(|v| v as f32))
            .filter(|f| f.iter().all(|v| (0.0..=1.0).contains(v)));
        let Some(a) = self.assessed(self.cur) else {
            return Known {
                focus,
                ..Known::default()
            };
        };
        Known {
            head: a.head,
            eye: a.eye.at(),
            animal: a.animal,
            focus,
            sharp: a
                .eye
                .is_sharp()
                .unwrap_or(a.on_head && a.verdict == Verdict::Sharp),
        }
    }

    /// Where the Close-up looks in a photo of size `full`, shown in `shape` screen pixels.
    pub fn closeup_at(&self, full: Vec2, shape: Vec2) -> Look {
        let k = self.known();
        let look = k.look(full, shape);
        if !self.closeup_actual {
            return look;
        }
        // 100 %, at one place rather than between two.
        let eye = k.eye.map(|[x, y, _]| (Vec2::new(x, y), "The eye"));
        let head = k.head.map(|[x, y, _]| (Vec2::new(x, y), "The face"));
        let focus = k
            .focus
            .map(|[x, y, ..]| (Vec2::new(x, y), "The focus point"));
        let (at, what) = eye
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

    /// Whether the eye is sharp, or else the face, in words, and whether it is a warning.
    fn sharpness_in_words(&self) -> (&'static str, bool) {
        let Some(a) = self.assessed(self.cur) else {
            return ("", false);
        };
        let soft = a.on_head && !matches!(a.verdict, Verdict::Sharp | Verdict::Unknown);
        match a.eye {
            e if e.is_sharp() == Some(true) => (" · eye sharp", false),
            e if e.is_sharp() == Some(false) => (" · eye soft", true),
            _ if soft => (" · face soft", true),
            Eye::NotSeen => (" · eye not seen", false),
            _ => ("", false),
        }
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
    }

    /// Takes in the parts that are ready, and asks for `ask` unless it is there or on its way.
    fn fetch_part(&mut self, ctx: &egui::Context, ask: Ask) {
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

    /// The Close-up panel, following the current photo. A click shows it at 100 % and back.
    pub fn closeup_panel(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        // All of the panel but a line of words below it.
        let wide = ui.available_width().max(1.0);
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
        self.fetch_part(ui.ctx(), part_of(&photo, full, corner, size, screen));

        // The photo as it is on screen already, and over it the part in full detail.
        let scale = shape.x / size.x;
        let img = Rect::from_min_size(rect.min - corner * scale, full * scale);
        let on = |x: f32, y: f32| img.min + Vec2::new(x, y) * img.size();
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        if let Some(t) = whole {
            painter.image(t.id(), img, uv, Color32::WHITE);
        }
        let part = self.parts.iter().find(|s| s.ask.id == photo.id);
        if let Some(s) = part {
            let [x0, y0, x1, y1] = s.area;
            let at = Rect::from_min_max(on(x0, y0), on(x1, y1));
            painter.image(s.texture.id(), at, uv, Color32::WHITE);
        }

        let (words, warn) = self.sharpness_in_words();
        if look.wide || (warn && !self.closeup_actual) {
            self.mark_closeup(&painter, img, warn);
        }
        let note = if part.is_some() || self.closeup.has_failed(photo.id) {
            format!("{} at {:.0} %{words}", look.what, screen.x / size.x * 100.0)
        } else {
            format!("{}{words} · loading…", look.what)
        };
        let colour = if warn { tokens::SUGGEST } else { p.text2 };
        ui.label(theme::fitted(ui, &note, wide, 1, colour));
        response.on_hover_text(match (self.closeup_actual, look.wide) {
            (true, _) => "Click to go back",
            (_, true) => {
                "Square: where the camera focused. Circle: the eye or face. Click for 100 %"
            }
            _ => "Click for 100 %",
        });
    }

    /// Marks where the camera focused (a square) and the eye, or else the face (a circle).
    fn mark_closeup(&self, painter: &egui::Painter, img: Rect, warn: bool) {
        let k = self.known();
        let dark = Color32::from_black_alpha(130);
        // Around what was judged: an eye too small to measure was not.
        let judged = self.assessed(self.cur).and_then(|a| a.eye.is_sharp());
        if let Some([x, y, r]) = k.eye.filter(|_| judged.is_some()).or(k.head) {
            let at = img.min + Vec2::new(x, y) * img.size();
            let radius = (r * img.width() * 1.3).max(UNIT / 2.0);
            // Not green: without a warning here, it could not be told.
            let colour = if warn {
                tokens::SUGGEST
            } else {
                Color32::from_gray(225)
            };
            painter.circle_stroke(at, radius, Stroke::new(3.0, dark));
            painter.circle_stroke(at, radius, Stroke::new(1.5, colour));
        }
        if let Some([x, y, w, h]) = k.focus {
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
    fn bird(focus: (f32, f32), sharp: bool) -> Known {
        Known {
            head: Some([0.30, 0.40, 0.02]),
            eye: None,
            animal: Some([0.27, 0.35, 0.60, 0.65]),
            focus: Some([focus.0, focus.1, 0.0, 0.0]),
            sharp,
        }
    }

    fn seen(look: Look, full: Vec2, shape: Vec2, x: f32, y: f32) -> bool {
        let (min, size) = cut_out(full, shape, look);
        let p = Vec2::new(x, y) * full - min;
        p.x > 0.0 && p.y > 0.0 && p.x < size.x && p.y < size.y
    }

    #[test]
    fn a_sharp_face_is_shown_tight_wherever_the_camera_focused() {
        for (focus, sharp) in [
            ((0.30, 0.41), true),
            ((0.55, 0.6), true),
            ((0.30, 0.41), false),
        ] {
            let l = bird(focus, sharp).look(Z8, PANEL);
            assert_eq!((l.what, l.wide), ("The face", false));
            assert!(l.high < 0.12 * Z8.y, "{l:?}");
        }
    }

    #[test]
    fn a_soft_face_with_the_focus_elsewhere_is_shown_with_the_focus_point() {
        for shape in [PANEL, Vec2::new(300.0, 300.0), Vec2::new(420.0, 90.0)] {
            for full in [Z8, Vec2::new(5504.0, 8256.0)] {
                let l = bird((0.55, 0.6), false).look(full, shape);
                assert_eq!((l.what, l.wide), ("Focus off the head", true));
                for (x, y) in [(0.281, 0.40), (0.319, 0.40), (0.55, 0.6)] {
                    assert!(seen(l, full, shape, x, y), "{x} {y} in {shape:?}");
                }
                // On a branch at the far corner: all of it, with bars beside the photo.
                let l = bird((0.99, 0.02), false).look(full, shape);
                assert_eq!(l.what, "Focus beside the animal");
                assert!(seen(l, full, shape, 0.281, 0.40) && seen(l, full, shape, 0.99, 0.02));
            }
        }
    }

    #[test]
    fn a_focus_area_that_reaches_the_head_is_on_it() {
        let mut k = bird((0.40, 0.40), false);
        assert!(k.look(Z8, PANEL).wide);
        k.focus = Some([0.40, 0.40, 0.2, 0.1]);
        assert!(!k.look(Z8, PANEL).wide);
        // As wide, but above it.
        k.focus = Some([0.40, 0.20, 0.2, 0.1]);
        assert!(k.look(Z8, PANEL).wide);
    }

    #[test]
    fn whatever_was_measured_there_is_something_to_show() {
        // Places at and over the edges, no size at all, all shapes of panel: always numbers.
        let vals = [0.0, 0.003, 0.5, 1.0];
        for full in [Z8, Vec2::new(5504.0, 8256.0), Vec2::new(1.0, 1.0)] {
            for shape in [PANEL, Vec2::new(1.0, 16.0), Vec2::new(3000.0, 16.0)] {
                for (n, x) in vals.iter().enumerate() {
                    for y in vals {
                        for sharp in [true, false] {
                            let k = Known {
                                head: (n != 1).then_some([*x, y, *x]),
                                eye: None,
                                animal: (n != 2).then_some([*x, y, *x, y]),
                                focus: Some([y, *x, y, 0.0]),
                                sharp,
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
        let mut k = bird((0.4, 0.5), true);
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
