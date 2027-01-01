// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The suggested keeper of a burst, if the user wants one. It is never more than a suggestion:
//! it stays in the right-hand panel, small, until the burst is over, and only the user's key or
//! click keeps it.
//!
//! Earlier suggestions were often soft. Now a frame has to pass first ([`is_sound`]): a face that
//! is there, surely, and clearly sharp, with an eye that is seen and sharp. Without such a frame
//! nothing is suggested. Which of them it is, the user's own picks decide, once that is learned
//! well enough ([`imai_vision::keeper`]); until then the clearest eye and face together.

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{Button, Color32, FontId, Pos2, Rect, RichText, Sense, TextureHandle, TextureOptions};
use egui::{Ui, UiBuilder, Vec2};
use imai_cull::book::Decision;
use imai_vision::clarity::Verdict;

use super::Viewer;
use crate::closeup::Ask;
use crate::notes::report::{Assessed, Eye};
use crate::theme::{self, UNIT, tokens};

/// A face reads this clear, or more, to be suggested. Of the owner's first 2,850 photos measured
/// at full size, 84 in 100 of those kept do; all that is called soft is far below.
const FACE: f32 = 0.36;
/// How high its place in the panel is.
pub const HIGH: f32 = 16.0 * UNIT;

/// What can be said of the burst in hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suggestion {
    /// Its frames are still being looked at: so many of so many.
    Looking(usize, usize),
    /// No frame has a sharp eye in a sharp face.
    Nothing,
    /// This one (index).
    Keep(usize),
}

/// The picture of the one suggested, and what it was worked out from.
#[derive(Default)]
pub(super) struct Keep {
    of: Option<(usize, [u64; 5])>,
    found: Option<Suggestion>,
    asked: Option<Ask>,
    picture: Option<(Ask, TextureHandle)>,
    /// Every photo suggested so far, by id, for the culling log.
    ever: std::collections::HashSet<usize>,
}

impl Keep {
    /// Its picture may have failed: asked for again.
    pub(super) fn look_again(&mut self) {
        self.asked = None;
    }

    pub(super) fn was_suggested(&self, id: usize) -> bool {
        self.ever.contains(&id)
    }

    /// The one suggested in the burst last looked at.
    pub(super) fn star(&self) -> Option<usize> {
        match self.found {
            Some(Suggestion::Keep(i)) => Some(i),
            _ => None,
        }
    }
}

/// How good a frame is to suggest: `None` if it is not one to suggest at all.
pub(super) fn is_sound(a: &Assessed) -> Option<f32> {
    let face = a.closer.filter(|c| *c >= FACE && a.face().is_some())?;
    let Eye::Seen(_, eye, _) = a.eye else {
        return None;
    };
    let sharp = a.verdict == Verdict::Sharp && a.eye.is_sharp() == Some(true);
    sharp.then_some(face * eye)
}

impl Viewer {
    /// Whether the frames of the burst in hand are to be suggested from.
    pub fn suggests_here(&mut self) -> bool {
        self.suggests && self.ready && !self.reviewing && self.burst_here().len() >= 2
    }

    /// What is suggested in the burst in hand; `None` where nothing is asked for.
    pub fn suggestion(&mut self) -> Option<Suggestion> {
        if !self.suggests_here() {
            return None;
        }
        let frames = self.burst_here();
        let of = Some((*frames.first()?, self.scored_key()));
        if self.keep.of != of {
            self.keep.of = of;
            self.keep.found = Some(self.look_for_keeper(&frames));
            let id = self.keep.star().and_then(|i| self.lib.photos.get(i));
            self.keep.ever.extend(id.map(|p| p.id));
        }
        self.keep.found
    }

    fn look_for_keeper(&self, frames: &[usize]) -> Suggestion {
        let unreadable = |i: usize| {
            let p = self.lib.photos.get(i);
            p.is_none_or(|p| self.notes.is_unreadable(&super::notes::id(p)))
        };
        let looked = |i: usize| self.assessed(i).is_some_and(|a| a.closer_tried);
        let done = frames.iter().filter(|&&i| looked(i) || unreadable(i));
        let done = done.count();
        // Not before the last frame was looked at: it may be the best.
        if done < frames.len() {
            return Suggestion::Looking(done, frames.len());
        }
        let refused = |i: usize| {
            let p = self.lib.photos.get(i);
            p.is_some_and(|p| self.cull.decision(p) == Some(Decision::Reject))
        };
        let mut sound: Vec<(usize, f32)> = frames
            .iter()
            .filter(|&&i| !refused(i))
            .filter_map(|&i| Some((i, is_sound(&self.assessed(i)?)?)))
            .collect();
        sound.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let Some(&(clearest, _)) = sound.first() else {
            return Suggestion::Nothing;
        };
        let all: Vec<usize> = sound.iter().map(|s| s.0).collect();
        Suggestion::Keep(self.liked_best(&all).unwrap_or(clearest))
    }

    /// Enter: the one suggested is kept, with any the user picked in the burst; the others are
    /// rejected, as one step that can be taken back.
    pub fn keep_suggested(&mut self) {
        let i = match self.suggestion() {
            Some(Suggestion::Keep(i)) => i,
            Some(Suggestion::Looking(..)) => {
                self.note = Some("Still looking at this burst".to_owned());
                return;
            }
            Some(Suggestion::Nothing) => {
                self.note = Some("No keeper is suggested in this burst".to_owned());
                return;
            }
            None => return,
        };
        let frames = self.burst_here();
        if !frames.iter().any(|&i| self.is_open(i)) {
            self.note = Some("This burst is decided already".to_owned());
            return;
        }
        let picked = frames.iter().filter_map(|&j| self.lib.photos.get(j));
        let mut keep: std::collections::HashSet<usize> = picked
            .filter(|p| self.cull.decision(p) == Some(Decision::Pick))
            .map(|p| p.id)
            .collect();
        keep.extend(self.lib.photos.get(i).map(|p| p.id));
        self.decide_burst(&frames, &keep, "suggestion");
    }

    /// Whether the picture of the one suggested is there (tests).
    pub fn keeper_shown(&self) -> bool {
        let id = self
            .keep
            .star()
            .and_then(|i| self.lib.photos.get(i))
            .map(|p| p.id);
        id.is_some() && self.keep.picture.as_ref().map(|p| p.0.id) == id
    }

    /// Fetches the picture of photo `i`, once.
    fn keeper_picture(&mut self, ctx: &egui::Context, i: usize, side: f32) {
        for part in self.keep_part.take() {
            let t = ctx.load_texture(
                "suggested-keeper",
                egui::ImageData::Color(part.image),
                TextureOptions::LINEAR,
            );
            self.keep.picture = Some((part.ask, t));
        }
        let full = self.lib.photos.get(i).and_then(super::views::upright_size);
        let ask = full.and_then(|full| self.cut_part(i, full, Vec2::splat(side.round()), true));
        if ask.is_some() && self.keep.asked != ask {
            if let Some(a) = &ask {
                self.keep_part.ask(a.clone());
            }
            self.keep.asked = ask;
        }
    }

    /// The suggestion, small, in `area` of the right-hand panel. Returns the photo to go to.
    pub fn keeper_panel(&mut self, ui: &mut Ui, area: Rect) -> Option<usize> {
        let found = self.suggestion()?;
        let p = theme::current(ui.ctx());
        let side = (area.height() - UNIT).min(area.width() * 0.45).max(UNIT);
        let pic = Rect::from_min_size(area.min, Vec2::splat(side));
        let round = CornerRadius::same(tokens::RADIUS / 2);
        // Without a picture the words have all the room.
        let left = if matches!(found, Suggestion::Keep(_)) {
            ui.painter().rect_filled(pic, round, p.bg);
            pic.max.x + UNIT
        } else {
            area.min.x
        };
        let frames = self.burst_here();
        let mut go = None;
        let (title, says) = match found {
            Suggestion::Looking(n, all) => (
                "Suggested keeper".to_owned(),
                format!("Looking at the burst: {n} of {all}"),
            ),
            Suggestion::Nothing => (
                "No suggestion".to_owned(),
                "No frame has a clear eye in a sharp face".to_owned(),
            ),
            Suggestion::Keep(i) => {
                let px = side * ui.ctx().pixels_per_point();
                self.keeper_picture(ui.ctx(), i, px);
                let painter = ui.painter_at(pic);
                let id = self.lib.photos.get(i).map(|p| p.id);
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                match &self.keep.picture {
                    Some((a, t)) if Some(a.id) == id => {
                        let px = t.resolution_vec2();
                        let fit = px * (side / px.max_elem().max(1.0));
                        let at = Rect::from_center_size(pic.center(), fit);
                        painter.image(t.id(), at, uv, Color32::WHITE);
                    }
                    _ => self.paint_look(&painter, i, pic, Vec2::splat(px)),
                }
                let line = Stroke::new(2.0, tokens::SUGGEST);
                ui.painter()
                    .rect_stroke(pic, round, line, StrokeKind::Inside);
                let n = frames.iter().position(|&j| j == i).unwrap_or(0) + 1;
                let r = ui.interact(pic, ui.scope_id().with("keeper"), Sense::click());
                r.widget_info(|| {
                    let text = format!("Suggested keeper: photo {n} of {}", frames.len());
                    egui::WidgetInfo::labeled(egui::Role::Button, true, text)
                });
                if r.on_hover_text("Click to see it")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    go = Some(i);
                }
                (
                    format!("Suggested: photo {n} of {}", frames.len()),
                    "Eye and face are sharp".to_owned(),
                )
            }
        };
        let words = Rect::from_min_max(
            Pos2::new(left, area.min.y),
            Pos2::new(area.max.x, pic.max.y),
        );
        let mut keep = false;
        ui.scope_builder(UiBuilder::new().max_rect(words), |ui| {
            ui.spacing_mut().item_spacing.y = UNIT / 2.0;
            let title = RichText::new(title).font(theme::semibold(tokens::SIZE_BODY));
            ui.add(egui::Label::new(title).wrap());
            let small = FontId::proportional(tokens::SIZE_SMALL);
            ui.add(egui::Label::new(RichText::new(says).font(small).color(p.text2)).wrap());
            if matches!(found, Suggestion::Keep(_)) {
                let open = frames.iter().any(|&i| self.is_open(i));
                // Among all the faces Enter is for the marked ones.
                let words = if self.shows_faces() {
                    "Keep it"
                } else {
                    "Keep it  (Enter)"
                };
                let b = Button::new(RichText::new(words).color(Color32::BLACK));
                keep = ui
                    .add_enabled(open, b.fill(tokens::SUGGEST))
                    .on_hover_text("And reject the rest of the burst, but for those you picked")
                    .clicked();
            }
        });
        if keep {
            self.keep_suggested();
        }
        go
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(face: Option<f32>, eye: Eye, verdict: Verdict) -> Assessed {
        Assessed {
            verdict,
            closer: face,
            closer_tried: true,
            eye,
            head: Some([0.5, 0.5, 0.05]),
            head_sure: 9.0,
            clear: Some(0.6),
            focus: None,
            doing: None,
            light: imai_vision::quality::Light::default(),
            on_head: true,
            animal: Some([0.25, 0.25, 0.75, 0.75]),
            grain: None,
            room: None,
            room_tried: false,
        }
    }

    #[test]
    fn only_a_sharp_eye_in_a_sharp_face_is_ever_suggested() {
        let at = [0.5, 0.5, 0.01];
        let seen = |clear| Eye::Seen(at, clear, Some(0.6));
        let sharp = Verdict::Sharp;
        assert!(is_sound(&frame(Some(0.45), seen(0.55), sharp)).is_some());
        for (why, no) in [
            ("a soft face", frame(Some(0.30), seen(0.60), sharp)),
            ("no face", frame(None, seen(0.60), sharp)),
            ("a soft eye", frame(Some(0.60), seen(0.49), sharp)),
            ("turned away", frame(Some(0.60), Eye::NotSeen, sharp)),
            ("eye too small", frame(Some(0.60), Eye::Small(at), sharp)),
            ("not looked at", frame(Some(0.60), Eye::Unknown, sharp)),
            (
                "it moved",
                frame(Some(0.60), seen(0.6), Verdict::SubjectMoved),
            ),
            (
                "the head is a guess",
                Assessed {
                    head: None,
                    ..frame(Some(0.60), seen(0.6), sharp)
                },
            ),
        ] {
            assert_eq!(is_sound(&no), None, "{why}");
        }
        let (a, b) = (
            is_sound(&frame(Some(0.5), seen(0.6), sharp)),
            is_sound(&frame(Some(0.5), seen(0.5), sharp)),
        );
        assert!(a > b, "the clearer eye first");
    }
}
