// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pieces the windows share: floating windows, sections, banners, headers and small buttons.

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::{
    Align, Align2, Color32, Frame, Image, ImageSource, KeyboardShortcut, Layout, RichText, Sense,
    Ui, Vec2,
};

use crate::settings::PanelState;
use crate::theme::{self, UNIT, tokens};

/// A shortcut as text, spelled out ("Ctrl+O", "Cmd+O" on macOS) so it never depends on symbol
/// glyphs the bundled font may lack.
pub fn shortcut_text(ctx: &egui::Context, s: &KeyboardShortcut) -> String {
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    s.format(&egui::ModifierNames::NAMES, mac)
        .replace("Comma", ",")
}

/// A small section heading inside a floating window.
pub(super) fn section(ui: &mut Ui, p: &theme::Palette, title: &str) {
    ui.add_space(UNIT);
    ui.label(
        RichText::new(title)
            .font(theme::semibold(tokens::SIZE_SMALL))
            .color(p.text2),
    );
    ui.add_space(UNIT / 2.0);
}

/// A floating window's id, from its title.
pub fn window_id(title: &str) -> egui::Id {
    egui::Id::unique(("imai-window", title))
}

/// A floating window with a flat header (icon, title, close button) instead of egui's filled
/// title bar. Returns whether it should stay open.
pub(super) fn floating(
    ctx: &egui::Context,
    title: &str,
    icon: &ImageSource<'static>,
    anchor: (Align2, Vec2),
    body: impl FnOnce(&mut Ui),
) -> bool {
    let p = theme::current(ctx);
    let mut open = true;
    egui::Window::new(title)
        .id(window_id(title))
        .title_bar(false)
        .anchor(anchor.0, anchor.1)
        .resizable(false)
        .collapsible(false)
        .default_width(36.0 * UNIT)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    Image::new(icon.clone())
                        .fit_to_exact_size(Vec2::splat(2.0 * UNIT))
                        .tint(p.text2),
                );
                // Not selectable: dragging the title moves the window.
                ui.add(
                    egui::Label::new(RichText::new(title).font(theme::semibold(tokens::SIZE_BODY)))
                        .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if close_button(ui, &p).on_hover_text("Close").clicked() {
                        open = false;
                    }
                });
            });
            ui.separator();
            body(ui);
        });
    open
}

/// A 24-pt close button with a painted ×, so it needs no font glyph.
pub(super) fn close_button(ui: &mut Ui, p: &theme::Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(3.0 * UNIT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.border);
    }
    let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(UNIT));
    let stroke = Stroke::new(1.5, if response.hovered() { p.text } else { p.text2 });
    ui.painter()
        .line_segment([r.left_top(), r.right_bottom()], stroke);
    ui.painter()
        .line_segment([r.right_top(), r.left_bottom()], stroke);
    response
}

/// A key drawn as a small rounded cap.
pub(super) fn keycap(ui: &mut Ui, key: &str, p: &theme::Palette) {
    Frame::new()
        .fill(p.bg)
        .stroke(Stroke::new(tokens::HAIRLINE, p.border))
        .corner_radius(CornerRadius::same(tokens::RADIUS / 2))
        .inner_margin(Margin::symmetric(grid(1), 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(key)
                    .font(theme::semibold(tokens::SIZE_SMALL))
                    .color(p.text),
            );
        });
}

/// A 8-pt coloured dot for decision states, or an empty cell.
pub(super) fn state_dot(ui: &mut Ui, colour: Option<Color32>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(UNIT), Sense::hover());
    if let Some(c) = colour {
        ui.painter().circle_filled(rect.center(), UNIT / 2.0, c);
    }
}

/// `n` grid units as an `i8` margin.
pub(super) fn grid(n: i8) -> i8 {
    // UNIT is 8; margins here are at most a few units.
    #[allow(clippy::cast_possible_truncation)]
    let unit = UNIT as i8;
    n.saturating_mul(unit)
}

/// A one-line banner with an optional button; returns true when the button is clicked.
pub(super) fn banner(
    ui: &mut Ui,
    p: &theme::Palette,
    colour: Color32,
    text: &str,
    button: Option<&str>,
) -> bool {
    let mut clicked = false;
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(tokens::HAIRLINE, colour.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(tokens::RADIUS))
        .inner_margin(Margin::symmetric(grid(2), grid(1)))
        .outer_margin(Margin::symmetric(grid(1), grid(1) / 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                state_dot(ui, Some(colour));
                ui.label(text);
                if let Some(b) = button {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(b).clicked() {
                            clicked = true;
                        }
                    });
                }
            });
        });
    clicked
}

/// What a panel header's buttons asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelAction {
    None,
    Close,
    ToggleCollapse,
}

pub(super) fn apply(state: &mut PanelState, action: PanelAction) {
    match action {
        PanelAction::None => {}
        PanelAction::Close => state.open = false,
        PanelAction::ToggleCollapse => state.collapsed = !state.collapsed,
    }
}

/// A panel header: icon, title, and collapse and close buttons (painted, so no glyphs).
pub(super) fn panel_header(
    ui: &mut Ui,
    p: &theme::Palette,
    title: &str,
    icon: &ImageSource<'static>,
    state: PanelState,
) -> PanelAction {
    let mut action = PanelAction::None;
    ui.horizontal(|ui| {
        ui.add(
            Image::new(icon.clone())
                .fit_to_exact_size(Vec2::splat(2.0 * UNIT))
                .tint(p.text2),
        );
        ui.add(
            egui::Label::new(RichText::new(title).font(theme::semibold(tokens::SIZE_BODY)))
                .selectable(false),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if close_button(ui, p).on_hover_text("Close").clicked() {
                action = PanelAction::Close;
            }
            let fold_tip = if state.collapsed {
                "Expand"
            } else {
                "Collapse"
            };
            let g = if state.collapsed {
                Glyph::Expand
            } else {
                Glyph::Collapse
            };
            if glyph_button(ui, p, g, fold_tip).clicked() {
                action = PanelAction::ToggleCollapse;
            }
        });
    });
    if !state.collapsed {
        ui.separator();
    }
    action
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Glyph {
    Collapse,
    Expand,
}

/// A 24-pt button with a painted glyph, labelled for screen readers.
pub(super) fn glyph_button(
    ui: &mut Ui,
    p: &theme::Palette,
    g: Glyph,
    label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(3.0 * UNIT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.border);
    }
    let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(UNIT));
    let stroke = Stroke::new(1.5, if response.hovered() { p.text } else { p.text2 });
    let painter = ui.painter();
    match g {
        Glyph::Collapse => {
            painter.line_segment([r.left_center(), r.right_center()], stroke);
        }
        Glyph::Expand => {
            painter.line_segment([r.left_center(), r.right_center()], stroke);
            painter.line_segment([r.center_top(), r.center_bottom()], stroke);
        }
    }
    response
}
