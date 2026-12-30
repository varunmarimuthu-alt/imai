// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The zoom, and where the focus point is.

use egui::Vec2;

use super::Viewer;

/// Fit, or a zoom factor (1 = 100 %: one preview pixel per screen pixel) about a centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    /// `None` is fit.
    pub scale: Option<f32>,
    /// Centre of the view in image pixels (full-preview coordinates).
    pub center: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: None,
            center: Vec2::ZERO,
        }
    }
}

impl Viewer {
    /// The full preview's upright size in pixels, if known.
    pub(super) fn full_size(&self) -> Option<Vec2> {
        let p = self.current()?;
        let i = p.meta.as_ref()?.inspection.as_ref()?;
        let prev = i.preview.as_ref()?;
        let (w, h) = prev.upright_size(i.metadata.orientation);
        #[allow(clippy::cast_precision_loss)] // image sizes are far below 2^24
        Some(Vec2::new(w as f32, h as f32))
    }

    /// The focus point of the current photo in full-preview pixels.
    pub(super) fn focus_center(&self) -> Option<Vec2> {
        let size = self.full_size()?;
        let f = self.focus()?;
        #[allow(clippy::cast_possible_truncation)] // fractions of an image size
        Some(Vec2::new(f.x as f32 * size.x, f.y as f32 * size.y))
    }

    /// The current photo's focus area (upright fractions), if recorded and shown.
    pub fn focus(&self) -> Option<imai_raw::FocusArea> {
        self.current()?
            .meta
            .as_ref()?
            .inspection
            .as_ref()?
            .metadata
            .focus
            .clone()
    }

    /// Fit ↔ 100 % at the focus point (or the centre).
    pub fn toggle_zoom(&mut self) {
        if self.zoom.scale.is_some() {
            self.zoom.scale = None;
        } else {
            let c = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
            self.zoom = Zoom {
                scale: Some(1.0),
                center: c,
            };
        }
    }

    /// Steps through fit → 100 % → 200 % (or back), about the focus point when coming from fit.
    pub fn zoom_step(&mut self, up: bool) {
        let next = match (self.zoom.scale, up) {
            (None, true) => Some(1.0),
            (Some(s), true) if s < 1.5 => Some(2.0),
            (Some(_), true) => Some(2.0),
            (Some(s), false) if s > 1.5 => Some(1.0),
            (Some(_) | None, false) => None,
        };
        if self.zoom.scale.is_none() && next.is_some() {
            self.zoom.center = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
        }
        self.zoom.scale = next;
    }

    /// Ctrl+1/2/3: 100 %, 200 % or 50 % at the focus point.
    pub fn zoom_to(&mut self, scale: f32) {
        if self.zoom.scale.is_none() {
            self.zoom.center = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
        }
        self.zoom.scale = Some(scale);
    }

    /// D: the face fills the photo area, and does so in the next photos too; again, back to fit.
    pub fn toggle_face_zoom(&mut self) {
        self.face_zoom = !self.face_zoom;
        self.face_zoomed = None;
        self.zoom.scale = None;
        if self.face_zoom && self.view != super::views::View::Single {
            self.view = super::views::View::Single;
        }
    }

    /// Puts the zoom on the face of photo `id`, of size `full`, in a view of `screen` pixels.
    /// Once for each photo, and again when its face is found; what the user does then stays.
    pub(super) fn zoom_to_face(&mut self, id: usize, full: Vec2, screen: Vec2) {
        // A small face is shown at up to 200 %.
        let look = self.face_look(full, screen / 2.0);
        let to = (id, look.at, look.high);
        if self.face_zoomed == Some(to) {
            return;
        }
        self.face_zoomed = Some(to);
        let fit = (screen.x / full.x).min(screen.y / full.y);
        let scale = screen.y / look.high.max(1.0);
        self.zoom = Zoom {
            scale: (scale > fit * 1.02).then_some(scale),
            center: look.at,
        };
    }

    /// Back to fit.
    pub fn fit(&mut self) {
        self.zoom.scale = None;
    }
}
