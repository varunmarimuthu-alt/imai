// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Search window: finds photos of the user's library by what they show, and opens them.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Align2, CornerRadius, Rect, RichText, Sense, TextEdit, Ui, Vec2, vec2};
use imai_id::search::Doing;

use super::{ImaiApp, UNIT, floating, repaint_fn, section};
use crate::finder::{Hit, Question, Reading, Search, doing_text};
use crate::picker::Purpose;
use crate::session::thousands;
use crate::theme::{self, Palette, tokens};

/// The window's width.
const WIDE: f32 = 110.0 * UNIT;
/// A found photo's tile.
const TILE: Vec2 = vec2(20.0 * UNIT, 15.0 * UNIT);
/// The words are looked for once the user has not typed for this long.
const PAUSE: Duration = Duration::from_millis(300);

/// The Search window.
#[derive(Default)]
pub(super) struct SearchWindow {
    pub(super) open: bool,
    pub(super) library: Search,
    typed: String,
    doing: u8,
    changed: Option<Instant>,
    /// Opened just now: the text field takes the keyboard.
    fresh: bool,
}

/// What was clicked.
enum Act {
    Go(PathBuf),
    Add,
    Remove(PathBuf),
}

impl ImaiApp {
    /// Opens the Search window, and looks for new photos in the library.
    pub fn open_search(&mut self, ctx: &egui::Context) {
        self.search.open = true;
        self.search.fresh = true;
        self.start_library(ctx);
        self.search.changed = Some(Instant::now());
    }

    /// The library, for tests.
    pub fn library(&self) -> &Search {
        &self.search.library
    }

    /// Whether the Search window is open.
    pub fn is_search_open(&self) -> bool {
        self.search.open
    }

    fn start_library(&mut self, ctx: &egui::Context) {
        let folders: Vec<PathBuf> = self.settings.library.iter().map(PathBuf::from).collect();
        self.search
            .library
            .set_folders(&folders, &self.models, &self.store, repaint_fn(ctx));
    }

    /// Adds a folder to the library.
    pub fn add_to_library(&mut self, ctx: &egui::Context, dir: &Path) {
        let all = &mut self.settings.library;
        // Inside a folder that is there already: nothing new. Around some: instead of them.
        if !all.iter().any(|f| dir.starts_with(f)) {
            all.retain(|f| !Path::new(f).starts_with(dir));
            all.push(dir.to_string_lossy().into_owned());
        }
        self.start_library(ctx);
        self.search.changed = Some(Instant::now());
    }

    pub(super) fn draw_search(&mut self, ctx: &egui::Context) {
        self.go_to_found();
        let busy = self
            .viewer
            .as_ref()
            .is_some_and(|v| !v.ready || v.is_decoding() || v.notes.is_running())
            || self.is_saving()
            || self.viewer.as_ref().is_some_and(|v| v.names.is_running());
        self.search.library.hold(busy, self.search.open);
        self.search.library.poll(ctx, &self.store);
        if !self.search.open || self.show_settings {
            return;
        }
        let w = &mut self.search;
        if let Some(at) = w.changed {
            if at.elapsed() >= PAUSE {
                w.changed = None;
                w.library.ask(Question {
                    text: w.typed.trim().to_owned(),
                    doing: w.doing,
                });
            } else {
                ctx.request_repaint_after(PAUSE);
            }
        }
        let folders = self.settings.library.clone();
        let icon = self.icons.zoom.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let mut act = None;
        self.search.open = floating(ctx, "Search my photos", &icon, anchor, |ui| {
            let p = theme::current(ui.ctx());
            let screen = ui.ctx().content_rect();
            let wide = (screen.width() - 8.0 * UNIT).min(WIDE);
            ui.set_width(wide);
            if folders.is_empty() {
                welcome(ui, &p, &mut act);
                return;
            }
            let w = &mut self.search;
            question(ui, &p, w);
            let high = (screen.height() - 44.0 * UNIT).max(20.0 * UNIT);
            egui::ScrollArea::vertical()
                .id_salt("search-found")
                .max_height(high)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(wide - 2.0 * UNIT);
                    answer(ui, &p, &w.library, &mut act);
                });
            shelves(ui, &p, &folders, &w.library, &mut act);
        });
        match act {
            Some(Act::Go(path)) => {
                self.search.open = false;
                self.open_photo(path);
            }
            Some(Act::Add) => self.choose(Purpose::Library),
            Some(Act::Remove(dir)) => {
                self.settings.library.retain(|f| Path::new(f) != dir);
                self.start_library(ctx);
                self.search.changed = Some(Instant::now());
            }
            None => {}
        }
    }

    /// Goes to a photo: in the open folder if it is there, else opens the photo's own folder.
    pub fn open_photo(&mut self, path: PathBuf) {
        let here = |v: &crate::viewer::Viewer| v.lib.photos.iter().any(|p| p.path == path);
        if !self.viewer.as_ref().is_some_and(here) {
            let Some(dir) = path.parent().map(Path::to_path_buf) else {
                return;
            };
            self.open_path(dir);
            if !self.is_opening() {
                // Refused: keepers are being saved. The status says so.
                return;
            }
        }
        self.go_to = Some(path);
    }

    /// Once the folder is open and its photos are in their order.
    fn go_to_found(&mut self) {
        if self.is_opening() {
            return;
        }
        let Some(path) = &self.go_to else { return };
        let Some(v) = &mut self.viewer else {
            self.go_to = None;
            return;
        };
        if !v.ready {
            return;
        }
        if let Some(i) = v.lib.photos.iter().position(|p| p.path == *path) {
            // Filters may hide it.
            v.set_facets(crate::viewer::passes::Facets::default());
            v.set_filter(crate::session::Filter::All);
            v.go(i);
        } else {
            "That photo is no longer there.".clone_into(&mut self.status);
        }
        self.go_to = None;
    }
}

fn welcome(ui: &mut Ui, p: &Palette, act: &mut Option<Act>) {
    ui.label(
        "Find any photo by what it shows: \"kingfisher in flight\", \"two elephants\", \"bird \
         with a fish at sunset\".",
    );
    ui.add_space(UNIT);
    ui.label(
        RichText::new(
            "Add the folder where you keep your photos. Imai looks through it once, on this \
             computer, while you are not culling. Your photos are only read, and nothing is sent \
             anywhere.",
        )
        .color(p.text2),
    );
    ui.add_space(UNIT);
    if ui.button("Add folder…").clicked() {
        *act = Some(Act::Add);
    }
}

fn question(ui: &mut Ui, p: &Palette, w: &mut SearchWindow) {
    let field = TextEdit::singleline(&mut w.typed)
        .hint_text("kingfisher in flight")
        .desired_width(f32::INFINITY);
    let r = ui.add(field);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search for"));
    if std::mem::take(&mut w.fresh) {
        r.request_focus();
    }
    if r.changed() {
        w.changed = Some(Instant::now());
    }
    let tells = w.library.tells.unwrap_or(0);
    if tells == 0 {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("Only").small().color(p.text2));
        for d in Doing::ALL.into_iter().filter(|d| tells & d.bit() != 0) {
            if ui
                .selectable_label(w.doing & d.bit() != 0, d.name())
                .clicked()
            {
                w.doing ^= d.bit();
                w.changed = Some(Instant::now());
            }
        }
    });
}

fn answer(ui: &mut Ui, p: &Palette, library: &Search, act: &mut Option<Act>) {
    ui.add_space(UNIT / 2.0);
    if let Some(why) = &library.problem {
        ui.label(why);
        return;
    }
    if library.is_looking() {
        ui.label(RichText::new("Looking…").color(p.text2));
    }
    let Some((_, hits)) = &library.found else {
        return;
    };
    if hits.is_empty() {
        ui.label("Nothing found.");
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(UNIT);
        for h in hits {
            if tile(ui, p, h, library).clicked() {
                *act = Some(Act::Go(h.path.clone()));
            }
        }
    });
}

fn tile(ui: &mut Ui, p: &Palette, h: &Hit, library: &Search) -> egui::Response {
    let text = 2.5 * UNIT;
    let (rect, r) = ui.allocate_exact_size(TILE + vec2(0.0, text), Sense::click());
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    let name = h.rel.rsplit('/').next().unwrap_or(&h.rel);
    let doing = doing_text(h.doing);
    let words = if doing.is_empty() {
        h.rel.clone()
    } else {
        format!("{}\n{doing}", h.rel)
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let photo = Rect::from_min_size(rect.min, TILE);
    let ring = if r.hovered() || r.has_focus() {
        p.accent
    } else {
        p.border
    };
    ui.painter()
        .rect_filled(photo, CornerRadius::same(tokens::RADIUS / 2), p.bg);
    match library.pictures.get(&h.path) {
        Some(Some(t)) => {
            let size = t.resolution_vec2();
            let size = size * (TILE.x / size.x).min(TILE.y / size.y);
            egui::Image::new((t.id(), size))
                .corner_radius(CornerRadius::same(tokens::RADIUS / 2))
                .paint_at(ui, Rect::from_center_size(photo.center(), size));
        }
        Some(None) => {
            ui.painter().text(
                photo.center(),
                Align2::CENTER_CENTER,
                "not there now",
                egui::TextStyle::Small.resolve(ui.style()),
                p.text2,
            );
        }
        None => {}
    }
    ui.painter().rect_stroke(
        photo,
        CornerRadius::same(tokens::RADIUS / 2),
        egui::Stroke::new(tokens::HAIRLINE, ring),
        egui::StrokeKind::Inside,
    );
    // The folder tells more than the camera's file name: often it is the species.
    let folder = h.rel.rsplit('/').nth(1);
    let label = folder.map_or_else(|| name.to_owned(), |f| format!("{f} · {name}"));
    let font = egui::TextStyle::Small.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple_singleline(label, font, p.text2);
    job.wrap = egui::text::TextWrapping::truncate_at_width(TILE.x);
    let galley = ui.painter().layout_job(job);
    let at = photo.left_bottom() + vec2(0.0, UNIT / 2.0);
    ui.painter().galley(at, galley, p.text2);
    r.on_hover_text(words)
}

fn shelves(ui: &mut Ui, p: &Palette, folders: &[String], library: &Search, act: &mut Option<Act>) {
    section(ui, p, "Folders searched");
    let reading = library.reading();
    for f in folders {
        let dir = Path::new(f);
        ui.horizontal(|ui| {
            ui.label(RichText::new(f).small());
            let r = reading.iter().find(|r| r.root == dir);
            let words = r.map_or_else(String::new, |r| progress(r, library.is_held()));
            ui.label(RichText::new(words).small().color(p.text2));
            let button = ui
                .button(RichText::new("Remove").small())
                .on_hover_text("Forget this folder. The photos stay where they are.");
            if button.clicked() {
                *act = Some(Act::Remove(dir.to_path_buf()));
            }
        });
    }
    if ui.button("Add folder…").clicked() {
        *act = Some(Act::Add);
    }
}

fn progress(r: &Reading, held: bool) -> String {
    let done = thousands(r.done);
    match (&r.problem, r.all) {
        (Some(why), _) => format!("{why} · {done} photos known"),
        (None, None) if held => format!("{done} photos · waits while you cull"),
        (None, None) => format!("{done} photos · looking for new ones…"),
        (None, Some(all)) if r.done >= all => format!("{done} photos"),
        (None, Some(all)) => {
            let wait = if held { " · waits while you cull" } else { "" };
            format!("{done} of {} photos looked at{wait}", thousands(all))
        }
    }
}
