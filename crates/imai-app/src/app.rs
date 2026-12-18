// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai window: top bar, empty state, status bar and the shortcuts panel.
//!
//! Part 1 shows the look only; opening folders and culling arrive in later parts. Nothing here
//! touches the disk, decodes images or uses the network, so the UI thread never blocks.

use std::borrow::Cow;
use std::sync::Arc;

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::load::Bytes;
use egui::{
    Align, Align2, Button, Color32, Frame, Image, ImageSource, Key, KeyboardShortcut, Layout,
    Modifiers, RichText, Sense, ThemePreference, Ui, Vec2,
};

use crate::theme::{self, UNIT, tokens};

/// Options decided before the window opens.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppOptions {
    /// Turn animations off (OS reduced-motion setting).
    pub reduced_motion: bool,
}

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const IMPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
const HELP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);

/// The text of the empty state's title, also used by tests.
pub const EMPTY_TITLE: &str = "Open a folder or card";

/// A toolbar icon: the brand SVG with `currentColor` made white, so egui can tint it.
fn icon(uri: &'static str, svg: &'static str) -> ImageSource<'static> {
    let white: Arc<[u8]> = svg.replace("currentColor", "#FFFFFF").into_bytes().into();
    ImageSource::Bytes {
        uri: Cow::Borrowed(uri),
        bytes: Bytes::Shared(white),
    }
}

macro_rules! brand_icon {
    ($name:literal) => {
        icon(
            concat!("bytes://icons/", $name, ".svg"),
            include_str!(concat!("../../../assets/brand/icons/", $name, ".svg")),
        )
    };
}

struct Icons {
    folder: ImageSource<'static>,
    import: ImageSource<'static>,
    compare: ImageSource<'static>,
    survey: ImageSource<'static>,
    identify: ImageSource<'static>,
    settings: ImageSource<'static>,
    info: ImageSource<'static>,
}

impl Icons {
    fn load() -> Self {
        Self {
            folder: brand_icon!("folder"),
            import: brand_icon!("import"),
            compare: brand_icon!("compare"),
            survey: brand_icon!("survey"),
            identify: brand_icon!("identify"),
            settings: brand_icon!("settings"),
            info: brand_icon!("info"),
        }
    }
}

/// The app state.
pub struct ImaiApp {
    icons: Icons,
    theme_pref: ThemePreference,
    show_shortcuts: bool,
    status: String,
}

impl ImaiApp {
    /// Builds the app: installs the theme and the SVG loader on the egui context.
    pub fn new(ctx: &egui::Context, options: AppOptions) -> Self {
        theme::install(ctx, options.reduced_motion);
        egui_extras::install_image_loaders(ctx);
        Self {
            icons: Icons::load(),
            theme_pref: ThemePreference::System,
            show_shortcuts: true,
            status: "No folder open".to_owned(),
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (open, import, help) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&OPEN),
                i.consume_shortcut(&IMPORT),
                i.consume_shortcut(&HELP),
            )
        });
        if open {
            self.open_folder();
        }
        if import {
            self.import_card();
        }
        if help {
            self.show_shortcuts = !self.show_shortcuts;
        }
    }

    fn open_folder(&mut self) {
        tracing::info!("open folder requested");
        "Opening folders arrives in Part 2.".clone_into(&mut self.status);
    }

    fn import_card(&mut self) {
        tracing::info!("card import requested");
        "Card import arrives in a later part.".clone_into(&mut self.status);
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), grid(1)));
        egui::Panel::top("top-bar")
            .frame(frame)
            .exact_size(6.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let mark = if ui.visuals().dark_mode {
                        egui::include_image!("../../../assets/brand/logo/mark-dark-ui.svg")
                    } else {
                        egui::include_image!("../../../assets/brand/logo/mark-light-ui.svg")
                    };
                    ui.add(Image::new(mark).fit_to_exact_size(Vec2::splat(3.0 * UNIT)));
                    ui.label(theme::title("Imai"));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let help = Self::icon_button(ui, &self.icons.info, "Shortcuts (F1)", true);
                        if help.clicked() {
                            self.show_shortcuts = !self.show_shortcuts;
                        }
                        Self::icon_button(ui, &self.icons.settings, "Settings", false);
                        ui.separator();
                        self.theme_switch(ui);
                        ui.separator();
                        for (src, tip) in [
                            (self.icons.identify.clone(), "Identify species"),
                            (self.icons.survey.clone(), "Survey (V)"),
                            (self.icons.compare.clone(), "Compare (C)"),
                        ] {
                            Self::icon_button(ui, &src, tip, false);
                        }
                        let import =
                            Self::icon_button(ui, &self.icons.import, "Import card (Ctrl+I)", true);
                        if import.clicked() {
                            self.import_card();
                        }
                    });
                });
            });
    }

    /// A 32 × 32 icon button. Disabled buttons explain that a folder is needed.
    fn icon_button(
        ui: &mut Ui,
        src: &ImageSource<'static>,
        tip: &str,
        enabled: bool,
    ) -> egui::Response {
        let p = theme::current(ui.ctx());
        let tint = if enabled {
            p.text
        } else {
            p.text2.gamma_multiply(0.6)
        };
        let img = Image::new(src.clone())
            .fit_to_exact_size(Vec2::splat(2.5 * UNIT))
            .tint(tint);
        let button = Button::image(img)
            .frame(enabled)
            .min_size(Vec2::splat(4.0 * UNIT));
        let button = if enabled {
            button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
        } else {
            button
        };
        ui.add_enabled(enabled, button)
            .on_hover_text(tip)
            .on_disabled_hover_text(format!("{tip}: open a folder first"))
    }

    fn theme_switch(&mut self, ui: &mut Ui) {
        let before = self.theme_pref;
        for (pref, label) in [
            (ThemePreference::Light, "Light"),
            (ThemePreference::Dark, "Dark"),
            (ThemePreference::System, "System"),
        ] {
            ui.selectable_value(&mut self.theme_pref, pref, RichText::new(label).small());
        }
        if self.theme_pref != before {
            ui.ctx().set_theme(self.theme_pref);
        }
    }

    fn status_bar(&self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), 0));
        egui::Panel::bottom("status-bar")
            .frame(frame)
            .exact_size(4.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(&self.status).small().color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(concat!("Imai ", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(p.text2),
                        );
                    });
                });
            });
    }

    fn empty_state(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                let column = 52.0 * UNIT;
                let height = 34.0 * UNIT;
                let avail = ui.available_rect_before_wrap();
                let rect = egui::Rect::from_center_size(avail.center(), Vec2::new(column, height));
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.vertical_centered(|ui| {
                        // A fixed 64-pt tile holding the folder icon.
                        let (tile, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0 * UNIT), Sense::hover());
                        ui.painter().rect(
                            tile,
                            CornerRadius::same(2 * tokens::RADIUS),
                            p.surface,
                            Stroke::new(tokens::HAIRLINE, p.border),
                            egui::StrokeKind::Inside,
                        );
                        Image::new(self.icons.folder.clone())
                            .tint(p.accent)
                            .paint_at(
                                ui,
                                egui::Rect::from_center_size(
                                    tile.center(),
                                    Vec2::splat(4.0 * UNIT),
                                ),
                            );
                        ui.add_space(2.0 * UNIT);
                        ui.label(theme::title(EMPTY_TITLE));
                        ui.add_space(UNIT);
                        ui.label(
                            RichText::new(
                                "Imai only reads your photos. Picks and rejects are copied to a \
                             folder you choose; the originals are never changed.",
                            )
                            .color(p.text2),
                        );
                        ui.add_space(3.0 * UNIT);
                        ui.horizontal(|ui| {
                            // Centre the two buttons.
                            let w = 2.0 * 22.0 * UNIT + UNIT;
                            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                            let primary = Button::new(
                                RichText::new("Open folder…").color(theme::on_accent(&p)),
                            )
                            .shortcut_text(
                                RichText::new(ui.ctx().format_shortcut(&OPEN))
                                    .small()
                                    .color(theme::on_accent(&p)),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(22.0 * UNIT, 5.0 * UNIT));
                            if ui.add(primary).clicked() {
                                self.open_folder();
                            }
                            let secondary = Button::new("Import card…")
                                .shortcut_text(
                                    RichText::new(ui.ctx().format_shortcut(&IMPORT))
                                        .small()
                                        .color(p.text2),
                                )
                                .min_size(Vec2::new(22.0 * UNIT, 5.0 * UNIT));
                            if ui.add(secondary).clicked() {
                                self.import_card();
                            }
                        });
                    });
                });
            });
    }

    fn shortcuts_panel(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let mut open = self.show_shortcuts;
        let info = self.icons.info.clone();
        // A flat header of our own instead of egui's filled title bar.
        egui::Window::new("Shortcuts")
            .title_bar(false)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-3.0 * UNIT, 9.0 * UNIT))
            .resizable(false)
            .collapsible(false)
            .default_width(30.0 * UNIT)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        Image::new(info)
                            .fit_to_exact_size(Vec2::splat(2.0 * UNIT))
                            .tint(p.text2),
                    );
                    ui.label(RichText::new("Shortcuts").font(theme::semibold(tokens::SIZE_BODY)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_button(ui, &p).on_hover_text("Close (F1)").clicked() {
                            open = false;
                        }
                    });
                });
                ui.separator();
                egui::Grid::new("shortcuts")
                    .num_columns(3)
                    .spacing(Vec2::new(2.0 * UNIT, UNIT))
                    .show(ui, |ui| {
                        let rows: [(String, &str, Option<Color32>); 6] = [
                            ("P".to_owned(), "Pick", Some(tokens::PICK)),
                            ("X".to_owned(), "Reject", Some(tokens::REJECT)),
                            ("U".to_owned(), "Clear decision", None),
                            (ctx.format_shortcut(&OPEN), "Open folder", None),
                            (ctx.format_shortcut(&IMPORT), "Import card", None),
                            ("F1".to_owned(), "Show or hide this panel", None),
                        ];
                        for (key, action, colour) in rows {
                            keycap(ui, &key, &p);
                            ui.label(action);
                            state_dot(ui, colour);
                            ui.end_row();
                        }
                    });
                ui.add_space(UNIT);
                ui.label(
                    RichText::new("Assist suggestions show in amber; you always decide.")
                        .small()
                        .color(p.text2),
                );
            });
        self.show_shortcuts = open;
    }
}

/// A 24-pt close button with a painted ×, so it needs no font glyph.
fn close_button(ui: &mut Ui, p: &theme::Palette) -> egui::Response {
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
fn keycap(ui: &mut Ui, key: &str, p: &theme::Palette) {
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
fn state_dot(ui: &mut Ui, colour: Option<Color32>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(UNIT), Sense::hover());
    if let Some(c) = colour {
        ui.painter().circle_filled(rect.center(), UNIT / 2.0, c);
    }
}

/// `n` grid units as an `i8` margin.
fn grid(n: i8) -> i8 {
    // UNIT is 8; margins here are at most a few units.
    #[allow(clippy::cast_possible_truncation)]
    let unit = UNIT as i8;
    n.saturating_mul(unit)
}

impl eframe::App for ImaiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_shortcuts(&ctx);
        self.top_bar(ui);
        self.status_bar(ui);
        self.empty_state(ui);
        if self.show_shortcuts {
            self.shortcuts_panel(&ctx);
        }
    }
}
