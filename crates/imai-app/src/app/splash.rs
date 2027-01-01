// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The splash: Imai's name and maker over the window while it starts. It goes by itself, or at the
//! first key or click.

use std::time::{Duration, Instant};

use egui::{Align2, Image, RichText, Sense, Vec2};

use super::{ImaiApp, UNIT};
use crate::theme::{self, tokens};

/// Long enough to be read.
const SHOWN: Duration = Duration::from_millis(2500);

/// When the splash came up; none before the first frame.
#[derive(Debug, Default)]
pub(super) struct Splash {
    since: Option<Instant>,
}

impl ImaiApp {
    /// The splash, over everything, until its time is up and what was being opened is there.
    pub(super) fn draw_splash(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.splash else { return };
        let for_now = s.since.get_or_insert_with(Instant::now).elapsed();
        // What came in, also if a shortcut took it since.
        let pressed = ctx.input(|i| {
            i.pointer.any_pressed()
                || i.raw
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        });
        if pressed || (for_now >= SHOWN && self.opening.is_none()) {
            self.splash = None;
            ctx.request_repaint();
            return;
        }
        ctx.request_repaint_after(SHOWN.saturating_sub(for_now).max(Duration::from_millis(50)));
        let p = theme::current(ctx);
        let all = ctx.content_rect();
        egui::Area::new(egui::Id::unique("splash"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::LEFT_TOP, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.allocate_rect(all, Sense::click());
                ui.painter().rect_filled(all, 0.0, p.bg);
                let inner =
                    egui::Rect::from_center_size(all.center(), Vec2::new(all.width(), 34.0 * UNIT));
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    ui.vertical_centered(|ui| {
                        let logo = if ui.visuals().dark_mode {
                            egui::include_image!("../../../../assets/brand/logo/mark-dark-ui.svg")
                        } else {
                            egui::include_image!("../../../../assets/brand/logo/mark-light-ui.svg")
                        };
                        ui.add(Image::new(logo).fit_to_exact_size(Vec2::splat(14.0 * UNIT)));
                        ui.add_space(UNIT);
                        ui.label(
                            RichText::new("Imai").font(theme::semibold(2.5 * tokens::SIZE_TITLE)),
                        );
                        ui.add_space(UNIT);
                        ui.label("Built for personal use by Varun Marimuthu");
                        ui.label(
                            RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(p.text2),
                        );
                    });
                });
            });
    }
}
