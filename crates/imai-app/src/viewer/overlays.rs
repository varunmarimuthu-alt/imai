// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Focus peaking (E) and the clipping view (H) over the photo, drawn on the GPU by
//! [`crate::gpu`] from the pixels of the level on screen.

use egui::{Painter, Rect};

use super::Viewer;
use crate::gpu::{self, Mode, Overlay};
use crate::pipeline::Level;

impl Viewer {
    /// Draws the overlays that are on over photo `id`, drawn at `img`. `zoomed`: the full
    /// preview is preferred, as the photo itself does.
    pub(super) fn overlays_on(&mut self, painter: &Painter, img: Rect, id: usize, zoomed: bool) {
        if !self.peaking && !self.clipping {
            return;
        }
        if !gpu::available(painter.ctx()) {
            if self.note.is_none() {
                self.note = Some("Peaking and clipping need the GPU renderer".to_owned());
            }
            return;
        }
        let levels: &[Level] = if zoomed {
            &[Level::Full, Level::Screen, Level::Thumb]
        } else {
            &[Level::Screen, Level::Thumb]
        };
        // The same level as the texture on screen, so edges line up with what is seen.
        let Some(decoded) = levels
            .iter()
            .find(|&&l| self.textures.get((id, l)).is_some())
            .and_then(|&l| self.pipeline.get((id, l)))
        else {
            return;
        };
        for (on, mode) in [
            (self.peaking, Mode::Peaking),
            (self.clipping, Mode::Clipping),
        ] {
            if on {
                gpu::paint(
                    painter,
                    img,
                    Overlay {
                        image: decoded.image.clone(),
                        mode,
                        colour: self.peaking_colour,
                        threshold: self.peaking_threshold,
                        uv: Rect::ZERO,
                        pass: 0,
                    },
                );
                self.overlays_drawn += 1;
            }
        }
    }
}
