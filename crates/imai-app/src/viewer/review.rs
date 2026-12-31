// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looking over what was sorted, one species at a time: all its photos beside each other. A
//! photo of another species is given its own name, by itself, whatever its moment; the rest are
//! accepted together. Names only: the copies follow with [`Viewer::sort_named`].

use std::collections::HashSet;
use std::sync::Arc;

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use imai_cull::book::{Decision, Edit};

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Ui, UiBuilder, Vec2};

use super::{Viewer, faces, views};
use crate::naming::{Name, Task};
use crate::session::{self, thousands};
use crate::theme::{self, UNIT, tokens};

/// Under a photo: its name.
const CAPTION: f32 = 2.5 * UNIT;
/// Pictures kept on the graphics card beyond those in view, while scrolling.
const KEPT: usize = 240;

/// One species among the keepers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    /// What it is.
    pub name: Name,
    /// Its photos (indexes), in the order of time.
    pub frames: Vec<usize>,
    /// How many of them the user has looked over.
    pub reviewed: usize,
    /// How many came after the shoot was sorted; they are the first of `frames`.
    pub new: usize,
}

impl Kind {
    /// Whether that name is this species: one folder is one species, however the name came.
    pub fn is(&self, name: &Name) -> bool {
        self.name == *name || self.name.folder().is_some_and(|f| Some(f) == name.folder())
    }

    /// The species itself came with the new photos.
    pub fn is_all_new(&self) -> bool {
        self.new > 0 && self.new == self.frames.len()
    }

    /// Every photo was looked over.
    pub fn is_done(&self) -> bool {
        self.reviewed >= self.frames.len()
    }
}

/// One of the three folders of a sorted shoot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Folder {
    /// "Birds", "Mammals" or "Others".
    pub name: &'static str,
    /// Named species in it.
    pub species: usize,
    /// All its photos.
    pub photos: usize,
    /// Those of them still without a name.
    pub to_name: usize,
}

impl Folder {
    /// What is in it: "120 photos, 14 species, 3 to name".
    pub fn text(&self) -> String {
        if self.photos == 0 {
            return "none".into();
        }
        let mut t = vec![match self.photos {
            1 => "1 photo".to_owned(),
            n => format!("{} photos", thousands(n)),
        }];
        if self.species > 0 && self.name != crate::naming::OTHERS.1 {
            // "species" is the same for one and for many.
            t.push(format!("{} species", thousands(self.species)));
        }
        if self.to_name > 0 {
            t.push(format!("{} to name", thousands(self.to_name)));
        }
        t.join(", ")
    }
}

/// The species, and what they were worked out from.
pub(super) type CachedKinds = Option<([u64; 4], Arc<Vec<Kind>>)>;

/// What a click on a photo asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    /// Mark it, or not.
    Mark(usize),
    /// See it large.
    Enlarge(usize),
    /// See it large, by a double click, whose first click has just marked it.
    Twice(usize),
}

impl Viewer {
    /// The named keepers by species, birds first, by name.
    pub fn kinds(&mut self) -> Arc<Vec<Kind>> {
        let rows = self.name_rows();
        let key = [
            self.cull.generation,
            self.analysis.generation,
            self.sort_generation,
            self.names.generation,
        ];
        if let Some((k, kinds)) = &self.kinds
            && *k == key
        {
            return Arc::clone(kinds);
        }
        let mut kinds: Vec<Kind> = Vec::new();
        for r in rows.iter() {
            let Some(name) = self.names.of_moment(&r.ids).and_then(|e| e.name()) else {
                continue;
            };
            let at = kinds.iter().position(|k| k.is(name));
            let at = at.unwrap_or_else(|| {
                kinds.push(Kind {
                    name: name.clone(),
                    frames: Vec::new(),
                    reviewed: 0,
                    new: 0,
                });
                kinds.len() - 1
            });
            kinds[at].frames.extend(&r.frames);
            let seen = r.ids.iter().filter(|i| self.names.is_reviewed(i));
            kinds[at].reviewed += seen.count();
        }
        for k in &mut kinds {
            k.frames.sort_by_cached_key(|&i| (!self.is_new(i), i));
            k.new = k.frames.iter().filter(|&&i| self.is_new(i)).count();
        }
        kinds.sort_by_cached_key(|k| {
            let others = k.name.group != "birds";
            (others, k.name.group.clone(), k.name.text())
        });
        let kinds = Arc::new(kinds);
        self.kinds = Some((key, Arc::clone(&kinds)));
        kinds
    }

    /// The three folders of a sorted shoot and what is in each: "Birds", "Mammals", "Others".
    /// Before anything was looked at, nothing is.
    pub fn three_folders(&mut self) -> [Folder; 3] {
        let mut all = ["Birds", "Mammals", "Others"].map(|name| Folder {
            name,
            ..Folder::default()
        });
        for k in self.kinds().iter() {
            if let Some(f) = all.iter_mut().find(|f| f.name == k.name.kind()) {
                f.species += 1;
                f.photos += k.frames.len();
            }
        }
        for r in self.name_rows().iter() {
            let Some(e) = self.names.of_moment(&r.ids).filter(|e| e.name().is_none()) else {
                continue;
            };
            if let Some(f) = all.iter_mut().find(|f| f.name == e.kind()) {
                f.photos += r.frames.len();
                f.to_name += r.frames.len();
            }
        }
        all
    }

    /// What came with the last picks: "New: 2 House Crow, 1 Lion (a new species)".
    pub fn new_in_words(&mut self) -> Option<String> {
        let kinds = self.kinds();
        let mut parts: Vec<String> = kinds
            .iter()
            .filter(|k| k.new > 0)
            .map(|k| {
                let first = if k.is_all_new() {
                    " (a new species)"
                } else {
                    ""
                };
                format!("{} {}{first}", thousands(k.new), k.name.text())
            })
            .collect();
        let named: usize = kinds.iter().map(|k| k.new).sum();
        let rows = self.name_rows();
        let all = rows.iter().flat_map(|r| &r.ids);
        let new = all.filter(|id| self.names.is_new(id)).count();
        if new > named {
            parts.push(format!("{} to name", thousands(new - named)));
        }
        (!parts.is_empty()).then(|| format!("New: {}", parts.join(", ")))
    }

    /// What Imai took these photos for, the likeliest first.
    pub fn guesses_for(&self, frames: &HashSet<usize>) -> Vec<Name> {
        let mut all: Vec<(u32, Name)> = Vec::new();
        for &i in frames {
            let id = self.lib.photos.get(i).map(session::photo_id);
            for g in id
                .and_then(|id| self.names.get(&id))
                .map_or(&[][..], |e| &e.guesses)
            {
                let sure = u32::from(g.percent);
                match all.iter_mut().find(|a| a.1 == g.name) {
                    Some(a) => a.0 += sure,
                    None => all.push((sure, g.name.clone())),
                }
            }
        }
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.common.cmp(&b.1.common)));
        all.into_iter().map(|a| a.1).collect()
    }

    /// Photos that can be sorted.
    pub fn shown_photos(&self) -> usize {
        self.lib.photos.len()
    }

    /// Every photo is a keeper: a folder that is sorted without a cull. Not the user's choice of
    /// one photo over another, so nothing is learned from it.
    pub fn keep_everything(&mut self) -> usize {
        let edits: Vec<_> = self
            .lib
            .photos
            .iter()
            .filter(|p| self.cull.decision(p).is_none())
            .map(|p| (session::key(p), Edit::Decide(Some(Decision::Pick))))
            .collect();
        let ids = self.lib.photos.iter();
        let ids = ids.filter(|p| self.cull.decision(p).is_none());
        let ids: Vec<_> = ids.map(|p| (super::notes::id(p), true)).collect();
        self.notes.set_auto(ids);
        let n = edits.len();
        let all = self.all_photos();
        self.cull.apply(edits, &all);
        self.skip_tempo();
        n
    }

    /// Says what these photos show, whatever the rest of their moments is: with `None`, only
    /// that their name is wrong. The rest keep the name they have.
    pub fn rename_photos(&mut self, frames: &[usize], name: Option<&Name>) {
        let rows = self.name_rows();
        for r in rows.iter() {
            let (some, rest): (Vec<_>, Vec<_>) = r
                .frames
                .iter()
                .zip(&r.ids)
                .partition(|(f, _)| frames.contains(f));
            let ids = |of: Vec<(&usize, &String)>| -> Vec<String> {
                of.into_iter().map(|(_, id)| id.clone()).collect()
            };
            let (some, rest) = (ids(some), ids(rest));
            if some.is_empty() {
                continue;
            }
            let named = self.names.of_moment(&r.ids);
            let now = named.and_then(|e| e.name()).cloned();
            if !rest.is_empty()
                && let Some(now) = now
            {
                // Those looked over stay so.
                let seen: Vec<String> = rest
                    .iter()
                    .filter(|i| self.names.is_reviewed(i))
                    .cloned()
                    .collect();
                self.names.confirm(&rest, Some(now));
                self.names.review(&seen);
            }
            self.names.set_apart(&some, name.cloned());
            if name.is_some() {
                self.names.review(&some);
            }
        }
    }

    /// Every photo of a species is what it says: remembered, and learned from.
    pub fn accept_kind(&mut self, kind: &Kind) {
        let rows = self.name_rows();
        for r in rows.iter() {
            let of_kind = {
                let e = self.names.of_moment(&r.ids);
                e.and_then(|e| e.name()).is_some_and(|n| kind.is(n))
            };
            if of_kind {
                let confirmed = |e: &crate::naming::Entry| e.confirmed.is_some();
                if !self.names.of_moment(&r.ids).is_some_and(confirmed) {
                    self.names.confirm(&r.ids, Some(kind.name.clone()));
                }
                self.names.review(&r.ids);
            }
        }
    }

    /// Moments the user named that nothing was learned from yet: to look at once more.
    pub fn unlearned(&mut self) -> Vec<Task> {
        let rows = self.name_rows();
        rows.iter()
            .filter(|r| self.names.unlearned(&r.ids))
            .map(|r| Task {
                ids: r.ids.clone(),
                paths: r
                    .frames
                    .iter()
                    .filter_map(|&i| self.lib.photos.get(i))
                    .map(|p| p.path.clone())
                    .collect(),
            })
            .collect()
    }

    /// Whether a species is being looked over. Anything else in the photo area closes.
    pub fn set_reviewing(&mut self, on: bool) {
        if on && !self.reviewing {
            self.view = views::View::Single;
            self.face_zoom = false;
            self.fit();
        }
        if !on {
            self.in_view.clear();
        }
        self.reviewing = on;
        self.clicked = None;
    }

    /// Draws these photos beside each other in `rect`, each cut to the animal, or with `faces`
    /// to its face; the marked ones in amber. Those out of view are not made.
    pub fn draw_kind(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        frames: &[usize],
        marked: &HashSet<usize>,
        faces: bool,
        id: u64,
    ) -> Option<Tile> {
        let gap = UNIT;
        let (cols, side) = faces::squares(frames.len(), rect.size(), gap, CAPTION);
        let px = (side * ui.ctx().pixels_per_point()).round();
        let mut clicked = None;
        let mut seen: Vec<(usize, Rect)> = Vec::new();
        let mut inner = ui.new_child(UiBuilder::new().max_rect(rect));
        #[allow(clippy::cast_precision_loss)] // some hundreds of tiles
        egui::ScrollArea::vertical()
            .id_salt(("review", id))
            .auto_shrink(false)
            .show(&mut inner, |ui| {
                let (wide, rows) = (cols as f32, frames.len().div_ceil(cols) as f32);
                let step = Vec2::new(side + gap, side + CAPTION + gap);
                let need = Vec2::new(wide * step.x + gap, rows * step.y + gap);
                let (all, _) =
                    ui.allocate_exact_size(need.max(ui.available_size()), Sense::hover());
                let left = (all.width() - wide * step.x - gap).max(0.0) / 2.0;
                let shown = ui.clip_rect().expand(step.y);
                for (n, &i) in frames.iter().enumerate() {
                    let at = Vec2::new((n % cols) as f32 * step.x, (n / cols) as f32 * step.y);
                    let min = all.min + Vec2::new(left + gap, gap) + at;
                    let t = Rect::from_min_size(min, Vec2::new(side, side + CAPTION));
                    if t.intersects(shown) {
                        seen.push((i, t));
                    }
                }
                let asks = seen
                    .iter()
                    .filter_map(|&(i, _)| {
                        let full = views::upright_size(self.lib.photos.get(i)?)?;
                        self.cut_part(i, full, Vec2::splat(px), faces)
                    })
                    .collect();
                self.fetch_faces(ui.ctx(), asks, KEPT);
                for &(i, t) in &seen {
                    if let Some(c) = self.review_tile(ui, i, t, marked.contains(&i)) {
                        clicked = Some(c);
                    }
                }
            });
        self.in_view = seen.iter().map(|s| s.0).collect();
        self.view_tiles = seen;
        clicked
    }

    #[allow(clippy::many_single_char_names)] // as in the other drawings
    fn review_tile(&mut self, ui: &Ui, i: usize, t: Rect, marked: bool) -> Option<Tile> {
        let photo = self.lib.photos.get(i)?;
        let (id, name) = (photo.id, photo.name.clone());
        let p = theme::current(ui.ctx());
        let r = ui.interact(t, ui.scope_id().with(("kind", id)), Sense::click());
        r.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::CheckBox,
                true,
                marked,
                format!("Wrong name: {name}"),
            )
        });
        let tp = ui.painter_at(t.expand(3.0));
        let round = CornerRadius::same(tokens::RADIUS / 2);
        let pic = Rect::from_min_size(t.min, Vec2::splat(t.width()));
        tp.rect_filled(pic, round, p.surface);
        self.paint_face(&tp, id, pic, Color32::WHITE);
        let line = if marked {
            Some(Stroke::new(3.0, tokens::SUGGEST))
        } else {
            r.hovered().then_some(Stroke::new(1.0, p.text2))
        };
        if let Some(l) = line {
            tp.rect_stroke(pic, round, l, StrokeKind::Middle);
        }
        let font = FontId::proportional(tokens::SIZE_SMALL);
        let y = t.max.y - CAPTION / 2.0;
        let ink = if marked { tokens::SUGGEST } else { p.text2 };
        let short = name.rsplit_once('.').map_or(name.as_str(), |(n, _)| n);
        let at = Pos2::new(t.min.x + 2.0, y);
        tp.with_clip_rect(t)
            .text(at, Align2::LEFT_CENTER, short, font, ink);
        if self.is_new(i) {
            new_badge(&tp, pic.right_top() + Vec2::new(-UNIT / 2.0, UNIT / 2.0));
        }
        if r.double_clicked() {
            return Some(Tile::Twice(i));
        }
        if r.secondary_clicked() {
            return Some(Tile::Enlarge(i));
        }
        r.clicked().then_some(Tile::Mark(i))
    }
}

/// "New", with its top right corner at `at`.
fn new_badge(painter: &egui::Painter, at: Pos2) {
    let p = theme::current(painter.ctx());
    let font = FontId::proportional(tokens::SIZE_SMALL);
    let words = painter.layout_no_wrap("New".to_owned(), font, theme::on_accent(&p));
    let size = words.size() + Vec2::new(1.5 * UNIT, UNIT / 2.0);
    let r = Rect::from_min_size(at - Vec2::new(size.x, 0.0), size);
    painter.rect_filled(r, CornerRadius::same(tokens::RADIUS / 2), p.accent);
    let ink = theme::on_accent(&p);
    painter.galley(r.min + Vec2::new(0.75 * UNIT, UNIT / 4.0), words, ink);
}
