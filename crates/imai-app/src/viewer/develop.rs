// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! R: the current frame rendered from its raw data, to see what the sensor recorded rather
//! than the camera's JPEG. Rendered on a worker; R again goes back to the preview.

use std::sync::mpsc;

use egui::{TextureHandle, TextureOptions};

use super::Viewer;

/// The longest side of the RAW render: the screen preview's size.
const RENDER_PX: u32 = 2560;

/// A photo's RAW render: done, or why it could not be.
pub(super) type Rendered = Result<TextureHandle, String>;

impl Viewer {
    /// R: shows the current frame rendered from its raw data (starting the render if needed),
    /// or goes back to the preview.
    pub fn toggle_raw_render(&mut self, ctx: &egui::Context) {
        let Some(p) = self.current().cloned() else {
            return;
        };
        let id = p.id;
        if self.raw_render == Some(id) {
            self.raw_render = None;
            self.note = Some("Back to the camera's preview".to_owned());
            return;
        }
        self.raw_render = Some(id);
        match self.rendered.get(&id) {
            Some(Ok(_)) => {
                self.note = Some("Rendered from the raw data (R: back to the preview)".to_owned());
                return;
            }
            Some(Err(e)) => {
                self.note = Some(format!("Could not render from the raw data: {e}"));
                return;
            }
            None => {}
        }
        if p.kind == crate::library::Kind::Jpeg {
            self.rendered
                .insert(id, Err("a JPEG has no raw data".to_owned()));
            self.note =
                Some("Could not render from the raw data: a JPEG has no raw data".to_owned());
            return;
        }
        if self.render_rx.is_some() {
            // One render at a time: this one follows the one under way.
            self.render_next = Some(id);
            self.note = Some("Rendering from the raw data after the frame before…".to_owned());
            return;
        }
        self.start_render(ctx, &p);
    }

    fn start_render(&mut self, ctx: &egui::Context, p: &crate::library::Photo) {
        let id = p.id;
        let (path, mode, bytes) = (p.path.clone(), self.mode, self.card_bytes.clone());
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let started = std::thread::Builder::new()
            .name("imai-raw-render".into())
            .spawn(move || {
                let r = bytes
                    .open(&path, mode)
                    .and_then(|f| f.develop_raw(Some((RENDER_PX, RENDER_PX))))
                    .map(|img| {
                        let size = [img.width as usize, img.height as usize];
                        egui::ColorImage::from_rgb(size, &img.pixels)
                    })
                    .map_err(|e| e.to_string());
                let _ = tx.send((id, r));
                ctx2.request_repaint();
            });
        if started.is_ok() {
            self.render_rx = Some(rx);
            self.note = Some("Rendering from the raw data…".to_owned());
        }
    }

    /// Takes in a finished render (each frame), and starts the one waiting, if R is still on
    /// for it.
    pub(super) fn render_tick(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.render_rx else { return };
        match rx.try_recv() {
            Ok((id, r)) => {
                self.render_rx = None;
                // A handful kept: each is screen-sized.
                if self.rendered.len() >= 8 {
                    self.rendered.clear();
                }
                let r =
                    r.map(|img| ctx.load_texture(format!("raw-{id}"), img, TextureOptions::LINEAR));
                if self.raw_render == Some(id) {
                    self.note = Some(match &r {
                        Ok(_) => "Rendered from the raw data (R: back to the preview)".to_owned(),
                        Err(e) => format!("Could not render from the raw data: {e}"),
                    });
                }
                self.rendered.insert(id, r);
                if let Some(next) = self.render_next.take()
                    && self.raw_render == Some(next)
                    && !self.rendered.contains_key(&next)
                    && let Some(p) = self.lib.photos.iter().find(|p| p.id == next).cloned()
                {
                    self.start_render(ctx, &p);
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => self.render_rx = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    /// The RAW render to draw for photo `id` instead of its preview, if R is on for it.
    pub(super) fn raw_texture(&self, id: usize) -> Option<TextureHandle> {
        if self.raw_render != Some(id) {
            return None;
        }
        self.rendered.get(&id)?.as_ref().ok().cloned()
    }
}
