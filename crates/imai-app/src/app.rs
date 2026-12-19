// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai window: menu bar (File, Options, Preferences, About), toolbar, empty state,
//! status bar, and the floating Shortcuts, Preferences and About panels.
//!
//! Opening folders and culling arrive in later parts. Nothing here touches the disk, decodes
//! images or uses the network, so the UI thread never blocks.

use std::borrow::Cow;
use std::sync::Arc;

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::load::Bytes;
use egui::{
    Align, Align2, Button, Color32, Frame, Image, ImageSource, Key, KeyboardShortcut, Layout,
    Modifiers, RichText, Sense, ThemePreference, Ui, Vec2,
};

use crate::licences;
use crate::theme::{self, UNIT, tokens};

/// Options decided before the window opens.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppOptions {
    /// The OS asks for reduced motion.
    pub reduced_motion: bool,
}

/// Whether animations play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPref {
    /// Follow the operating system's setting.
    System,
    /// Always reduce motion.
    Reduce,
    /// Always animate.
    Full,
}

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const IMPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
const QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
const PREFERENCES: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
const HELP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);
const FULLSCREEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F11);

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
// Each flag is an independent view toggle shown in the Options menu.
#[allow(clippy::struct_excessive_bools)]
pub struct ImaiApp {
    icons: Icons,
    theme_pref: ThemePreference,
    motion_pref: MotionPref,
    os_reduced_motion: bool,
    show_shortcuts: bool,
    show_toolbar: bool,
    show_status_bar: bool,
    show_preferences: bool,
    show_about: bool,
    show_licences: bool,
    fullscreen: bool,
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
            motion_pref: MotionPref::System,
            os_reduced_motion: options.reduced_motion,
            show_shortcuts: true,
            show_toolbar: true,
            show_status_bar: true,
            show_preferences: false,
            show_about: false,
            show_licences: false,
            fullscreen: false,
            status: "No folder open".to_owned(),
        }
    }

    /// Whether motion is currently reduced, from the preference and the OS setting.
    pub fn reduced_motion(&self) -> bool {
        match self.motion_pref {
            MotionPref::System => self.os_reduced_motion,
            MotionPref::Reduce => true,
            MotionPref::Full => false,
        }
    }

    /// Takes the full-screen state from the window, so the Options tick and F11 stay right
    /// when the window system leaves full screen by itself (a window-manager key, Escape on
    /// some desktops, or the window being restored).
    fn sync_fullscreen(&mut self, ctx: &egui::Context) {
        if let Some(full) = ctx.input(|i| i.viewport().fullscreen) {
            self.fullscreen = full;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let [open, import, quit, prefs, help, full] = ctx.input_mut(|i| {
            [OPEN, IMPORT, QUIT, PREFERENCES, HELP, FULLSCREEN].map(|s| i.consume_shortcut(&s))
        });
        if open {
            self.open_folder();
        }
        if import {
            self.import_card();
        }
        if quit {
            Self::quit(ctx);
        }
        if prefs {
            self.show_preferences = true;
        }
        if help {
            self.show_shortcuts = !self.show_shortcuts;
        }
        if full {
            self.toggle_fullscreen(ctx);
        }
        // Escape closes the front window (Licences, About, then Preferences). An open menu
        // takes Escape first, so it closes the menu only.
        let dialog_open = self.show_licences || self.show_about || self.show_preferences;
        if dialog_open
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            if self.show_licences {
                self.show_licences = false;
            } else if self.show_about {
                self.show_about = false;
            } else {
                self.show_preferences = false;
            }
        }
    }

    fn quit(ctx: &egui::Context) {
        tracing::info!("quit requested");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn set_theme(&mut self, ctx: &egui::Context, pref: ThemePreference) {
        self.theme_pref = pref;
        ctx.set_theme(pref);
    }

    fn set_motion(&mut self, ctx: &egui::Context, pref: MotionPref) {
        self.motion_pref = pref;
        theme::install(ctx, self.reduced_motion());
    }

    /// The menu bar: File, Options, Preferences, About.
    fn menu_bar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(1), 0));
        egui::Panel::top("menu-bar")
            .frame(frame)
            .exact_size(4.0 * UNIT)
            .show_separator_line(false)
            .show(ui, |ui| {
                // egui's menu bar is only one row tall; centre it in the 32-pt bar.
                ui.add_space(
                    ((ui.available_height() - ui.spacing().interact_size.y) / 2.0).max(0.0),
                );
                egui::MenuBar::new().ui(ui, |ui| {
                    let mark = if ui.visuals().dark_mode {
                        egui::include_image!("../../../assets/brand/logo/mark-dark-ui.svg")
                    } else {
                        egui::include_image!("../../../assets/brand/logo/mark-light-ui.svg")
                    };
                    ui.add(Image::new(mark).fit_to_exact_size(Vec2::splat(2.5 * UNIT)));
                    ui.add_space(UNIT / 2.0);
                    let ctx = ui.ctx().clone();
                    ui.menu_button("File", |ui| self.file_menu(ui, &ctx));
                    ui.menu_button("Options", |ui| self.options_menu(ui, &ctx));
                    ui.menu_button("Preferences", |ui| self.preferences_menu(ui, &ctx));
                    ui.menu_button("About", |ui| self.about_menu(ui));
                });
            });
    }

    fn file_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if ui
            .add(menu_item(ctx, "Open folder…", Some(&OPEN)))
            .clicked()
        {
            self.open_folder();
        }
        if ui
            .add(menu_item(ctx, "Import card…", Some(&IMPORT)))
            .clicked()
        {
            self.import_card();
        }
        ui.separator();
        if ui.add(menu_item(ctx, "Quit", Some(&QUIT))).clicked() {
            Self::quit(ctx);
        }
    }

    fn options_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.checkbox(&mut self.show_shortcuts, "Shortcuts panel  (F1)");
        ui.checkbox(&mut self.show_toolbar, "Toolbar");
        ui.checkbox(&mut self.show_status_bar, "Status bar");
        ui.separator();
        let mut full = self.fullscreen;
        if ui.checkbox(&mut full, "Full screen  (F11)").changed() {
            self.toggle_fullscreen(ctx);
        }
    }

    fn preferences_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.label(
            RichText::new("Theme")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (pref, label) in THEMES {
            if ui.radio(self.theme_pref == pref, label).clicked() {
                self.set_theme(ctx, pref);
            }
        }
        ui.separator();
        ui.label(
            RichText::new("Motion")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (pref, label) in MOTIONS {
            if ui.radio(self.motion_pref == pref, label).clicked() {
                self.set_motion(ctx, pref);
            }
        }
        ui.separator();
        if ui
            .add(menu_item(ctx, "All preferences…", Some(&PREFERENCES)))
            .clicked()
        {
            self.show_preferences = true;
        }
    }

    fn about_menu(&mut self, ui: &mut Ui) {
        if ui.button("About Imai").clicked() {
            self.show_about = true;
        }
        let ctx = ui.ctx().clone();
        if ui
            .add(menu_item(&ctx, "Keyboard shortcuts", Some(&HELP)))
            .clicked()
        {
            self.show_shortcuts = true;
        }
        if ui.button("Licences and credits").clicked() {
            self.show_licences = true;
        }
    }

    fn open_folder(&mut self) {
        tracing::info!("open folder requested");
        "Opening folders is coming in the next update.".clone_into(&mut self.status);
    }

    fn import_card(&mut self) {
        tracing::info!("card import requested");
        "Card import is coming in the next update.".clone_into(&mut self.status);
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), grid(1) / 2));
        egui::Panel::top("toolbar")
            .frame(frame)
            .exact_size(5.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    // Names carry the platform's shortcut text (Cmd on macOS), like the menus.
                    let import_tip = format!("Import card ({})", shortcut_text(ui.ctx(), &IMPORT));
                    let prefs_tip =
                        format!("Preferences ({})", shortcut_text(ui.ctx(), &PREFERENCES));
                    let import = Self::icon_button(ui, &self.icons.import, &import_tip, true);
                    if import.clicked() {
                        self.import_card();
                    }
                    for (src, tip) in [
                        (self.icons.compare.clone(), "Compare (C)"),
                        (self.icons.survey.clone(), "Survey (V)"),
                        (self.icons.identify.clone(), "Identify species"),
                    ] {
                        Self::icon_button(ui, &src, tip, false);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Self::icon_button(ui, &self.icons.settings, &prefs_tip, true).clicked() {
                            self.show_preferences = true;
                        }
                        if Self::icon_button(ui, &self.icons.info, "Shortcuts (F1)", true).clicked()
                        {
                            self.show_shortcuts = !self.show_shortcuts;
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
                                RichText::new(shortcut_text(ui.ctx(), &OPEN))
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
                                    RichText::new(shortcut_text(ui.ctx(), &IMPORT))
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
        let anchor = (Align2::RIGHT_TOP, Vec2::new(-3.0 * UNIT, 12.0 * UNIT));
        let info = self.icons.info.clone();
        self.show_shortcuts = floating(ctx, "Shortcuts", &info, anchor, |ui| {
            egui::Grid::new("shortcuts")
                .num_columns(3)
                .spacing(Vec2::new(2.0 * UNIT, UNIT))
                .show(ui, |ui| {
                    let rows: [(String, &str, Option<Color32>); 8] = [
                        ("P".to_owned(), "Pick", Some(tokens::PICK)),
                        ("X".to_owned(), "Reject", Some(tokens::REJECT)),
                        ("U".to_owned(), "Clear decision", None),
                        (shortcut_text(ctx, &OPEN), "Open folder", None),
                        (shortcut_text(ctx, &IMPORT), "Import card", None),
                        (shortcut_text(ctx, &PREFERENCES), "Preferences", None),
                        ("F11".to_owned(), "Full screen", None),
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
    }

    fn preferences_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let icon = self.icons.settings.clone();
        let (mut theme_pref, mut motion_pref) = (self.theme_pref, self.motion_pref);
        self.show_preferences = floating(ctx, "Preferences", &icon, anchor, |ui| {
            section(ui, &p, "Appearance");
            egui::Grid::new("prefs-appearance")
                .num_columns(2)
                .spacing(Vec2::new(3.0 * UNIT, UNIT))
                .show(ui, |ui| {
                    ui.label("Theme");
                    ui.horizontal(|ui| {
                        for (pref, label) in THEMES {
                            ui.selectable_value(&mut theme_pref, pref, label);
                        }
                    });
                    ui.end_row();
                    ui.label("Motion");
                    ui.horizontal(|ui| {
                        for (pref, label) in MOTIONS {
                            ui.selectable_value(&mut motion_pref, pref, label);
                        }
                    });
                    ui.end_row();
                });
            ui.add_space(UNIT);
            ui.label(
                RichText::new(
                    "Changes apply at once. Keeping them between sessions arrives with \
                     Imai's settings file in a later part.",
                )
                .small()
                .color(p.text2),
            );
        });
        if theme_pref != self.theme_pref {
            self.set_theme(ctx, theme_pref);
        }
        if motion_pref != self.motion_pref {
            self.set_motion(ctx, motion_pref);
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let mut open_licences = false;
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let icon = self.icons.info.clone();
        self.show_about = floating(ctx, "About Imai", &icon, anchor, |ui| {
            ui.vertical_centered(|ui| {
                let logo = if ui.visuals().dark_mode {
                    egui::include_image!("../../../assets/brand/logo/mark-dark-ui.svg")
                } else {
                    egui::include_image!("../../../assets/brand/logo/mark-light-ui.svg")
                };
                ui.add(Image::new(logo).fit_to_exact_size(Vec2::splat(6.0 * UNIT)));
                ui.label(theme::title("Imai"));
                ui.label(
                    RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).color(p.text2),
                );
                ui.label(RichText::new("Cull RAW in the blink of an eye").color(p.text2));
            });
            section(ui, &p, "Licence");
            ui.label(
                "Imai is free software under the GNU General Public License, version 3 or \
                 later. It comes with no warranty.",
            );
            section(ui, &p, "Credits");
            credits_grid(ui, &p);
            ui.add_space(UNIT);
            if ui.button("Licences and credits…").clicked() {
                open_licences = true;
            }
        });
        if open_licences {
            self.show_licences = true;
        }
    }

    /// Imai's licence, the credits, and the full licence text of every Rust library in the
    /// build (THIRD-PARTY-NOTICES.txt, generated by cargo-about and compiled in).
    fn licences_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        // Offset from About so both stay visible when open together.
        let anchor = (Align2::CENTER_CENTER, Vec2::splat(3.0 * UNIT));
        let icon = self.icons.info.clone();
        self.show_licences = floating(ctx, "Licences and credits", &icon, anchor, |ui| {
            section(ui, &p, "Imai");
            ui.label(
                "Imai is free software: you can share and change it under the GNU General \
                 Public License, version 3 or later. It comes with no warranty.",
            );
            section(ui, &p, "Credits");
            credits_grid(ui, &p);
            section(ui, &p, "Open-source libraries");
            ui.label(
                RichText::new(format!(
                    "Imai is built with {} open-source Rust libraries. Their licences, \
                     with the libraries each covers:",
                    licences::library_count()
                ))
                .color(p.text2),
            );
            ui.add_space(UNIT / 2.0);
            let lines = licences::lines();
            let row = ui.text_style_height(&egui::TextStyle::Small);
            // Licence texts are laid out for 80 columns: give them room.
            ui.set_min_width(64.0 * UNIT);
            Frame::new()
                .fill(p.bg)
                .stroke(Stroke::new(tokens::HAIRLINE, p.border))
                .corner_radius(CornerRadius::same(tokens::RADIUS / 2))
                .inner_margin(Margin::same(grid(1)))
                .show(ui, |ui| {
                    egui::ScrollArea::both()
                        .id_salt("notices")
                        .min_scrolled_height(36.0 * UNIT)
                        .max_height(36.0 * UNIT)
                        .auto_shrink([false, false])
                        // Only the visible rows are laid out: the file is a few thousand lines.
                        .show_rows(ui, row, lines.len(), |ui, range| {
                            for line in &lines[range] {
                                ui.add(
                                    egui::Label::new(RichText::new(*line).small())
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                        });
                });
        });
    }
}

const THEMES: [(ThemePreference, &str); 3] = [
    (ThemePreference::System, "Follow system"),
    (ThemePreference::Dark, "Dark"),
    (ThemePreference::Light, "Light"),
];

const MOTIONS: [(MotionPref, &str); 3] = [
    (MotionPref::System, "Follow system"),
    (MotionPref::Reduce, "Reduce"),
    (MotionPref::Full, "Full"),
];

const CREDITS: &[(&str, &str)] = &[
    ("Inter typeface", "SIL Open Font License 1.1"),
    ("egui and eframe", "MIT or Apache-2.0"),
    ("Rust standard library", "MIT or Apache-2.0"),
];

fn credits_grid(ui: &mut Ui, p: &theme::Palette) {
    egui::Grid::new(ui.scope_id().with("credits"))
        .num_columns(2)
        .spacing(Vec2::new(3.0 * UNIT, UNIT / 2.0))
        .show(ui, |ui| {
            for (what, licence) in CREDITS {
                ui.label(*what);
                ui.label(RichText::new(*licence).color(p.text2));
                ui.end_row();
            }
        });
}

/// A shortcut as text, spelled out ("Ctrl+O", "Cmd+O" on macOS) so it never depends on symbol
/// glyphs the bundled font may lack.
pub fn shortcut_text(ctx: &egui::Context, s: &KeyboardShortcut) -> String {
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    s.format(&egui::ModifierNames::NAMES, mac)
        .replace("Comma", ",")
}

/// A menu entry with its keyboard shortcut shown on the right.
fn menu_item<'a>(
    ctx: &egui::Context,
    label: &'a str,
    shortcut: Option<&KeyboardShortcut>,
) -> Button<'a> {
    let b = Button::new(label);
    match shortcut {
        Some(s) => b.shortcut_text(shortcut_text(ctx, s)),
        None => b,
    }
}

/// A small section heading inside a floating window.
fn section(ui: &mut Ui, p: &theme::Palette, title: &str) {
    ui.add_space(UNIT);
    ui.label(
        RichText::new(title)
            .font(theme::semibold(tokens::SIZE_SMALL))
            .color(p.text2),
    );
    ui.add_space(UNIT / 2.0);
}

/// A floating window with a flat header (icon, title, close button) instead of egui's filled
/// title bar. Returns whether it should stay open.
fn floating(
    ctx: &egui::Context,
    title: &str,
    icon: &ImageSource<'static>,
    anchor: (Align2, Vec2),
    body: impl FnOnce(&mut Ui),
) -> bool {
    let p = theme::current(ctx);
    let mut open = true;
    egui::Window::new(title)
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
                ui.label(RichText::new(title).font(theme::semibold(tokens::SIZE_BODY)));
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
        self.sync_fullscreen(&ctx);
        self.handle_shortcuts(&ctx);
        self.menu_bar(ui);
        if self.show_toolbar {
            self.toolbar(ui);
        }
        if self.show_status_bar {
            self.status_bar(ui);
        }
        self.empty_state(ui);
        if self.show_shortcuts {
            self.shortcuts_panel(&ctx);
        }
        if self.show_preferences {
            self.preferences_window(&ctx);
        }
        if self.show_about {
            self.about_window(&ctx);
        }
        if self.show_licences {
            self.licences_window(&ctx);
        }
    }
}
