// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What Imai asks at its start, one window after the other: the keys, a key for an AI, the basic
//! settings, and what to look at bursts with. The last two come until they are answered.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use egui::epaint::{CornerRadius, Stroke, StrokeKind};
use egui::{Align, Align2, Color32, FontId, Layout, Painter, Pos2, Rect, RichText, Sense};
use egui::{TextureHandle, TextureOptions, Ui, Vec2};

use super::widgets::go_button;
use super::{ImaiApp, THEMES, UNIT, floating, groups, mouse, updates};
use crate::picker::Purpose;
use crate::session::SaveMode;
use crate::settings::{BurstView, CullBy, Files};
use crate::theme::{self, Palette, tokens};

/// The raccoon the views are shown with (public domain), sharp and out of focus.
const SHARP: &[u8] = include_bytes!("../../../../assets/samples/raccoon.jpg");
const SOFT: &[u8] = include_bytes!("../../../../assets/samples/raccoon-soft.jpg");

/// The ways to look at a burst, with what they mean. The keys are in the words.
pub(super) const VIEWS: [(BurstView, &str, &str); 4] = [
    (
        BurstView::Neighbours,
        "Before, now, next",
        "Beside the photo the face in hand, with the one before above it and the next one below. \
         You cull as always.",
    ),
    (
        BurstView::Ribbon,
        "Row of faces",
        "The faces of the burst in a row instead of the filmstrip, and under them how sharp \
         each one is.",
    ),
    (
        BurstView::Winner,
        "The better one stays",
        "Two at a time. ← the left one stays, → the right one is better, ↑ keep both. The last \
         one left is kept, the rest rejected.",
    ),
    (
        BurstView::Shortlist,
        "All, then a shortlist",
        "All faces at once. Click the good ones and compare them large; Enter keeps them and \
         rejects the rest.",
    ),
];
const ONLY_STRIP: &str = "Only the filmstrip";
/// The switch for the suggested keeper, here and in Settings.
pub(super) const SUGGEST: &str = "Suggest a keeper in each burst: a clear eye in a sharp face";
pub(super) const SUGGEST_ABOUT: &str = "It stays beside the Info until the burst is over. Enter \
     keeps it and rejects the rest; you decide. Without a clear eye nothing is suggested. It \
     learns from what you keep.";

/// The name of a view.
pub(super) fn name(view: BurstView) -> &'static str {
    let v = VIEWS.iter().find(|v| v.0 == view);
    v.map_or(ONLY_STRIP, |v| v.1)
}

/// What can be culled and kept, and what that means.
pub(super) const FILES: [(Files, &str, &str); 3] = [
    (
        Files::Raw,
        "Cull RAW, keep RAW",
        "Pre-capture frames, which exist only as JPEG, are kept too. JPEGs Imai copied beside \
         keepers of this folder before are taken out of the keepers folder.",
    ),
    (
        Files::RawAndJpeg,
        "Cull RAW, keep RAW and JPEG",
        "The camera's JPEG beside each keeper is copied with it.",
    ),
    (
        Files::Jpeg,
        "Cull JPEG, keep JPEG",
        "RAW files in the folder are left out.",
    ),
];

/// The windows of the start that are wanted, and the pictures of the second.
#[derive(Default)]
pub(super) struct Start {
    pub(super) basics: bool,
    pub(super) bursts: bool,
    /// What is clicked there, until it is taken.
    chosen: BurstView,
    suggest: bool,
    photos: Option<[TextureHandle; 2]>,
    coming: Option<Receiver<[egui::ColorImage; 2]>>,
}

impl ImaiApp {
    /// Opens the choice of burst views, with the one in use marked.
    pub(super) fn open_burst_choice(&mut self) {
        self.start.chosen = match self.settings.burst_view {
            None => VIEWS[0].0,
            Some(v) => v,
        };
        self.start.suggest = self.settings.suggest_keepers.unwrap_or(true);
        self.start.bursts = true;
    }

    /// Draws the window whose turn it is.
    pub(super) fn draw_start(&mut self, ctx: &egui::Context) {
        if self.show_cheatsheet {
            self.cheatsheet(ctx);
        } else if self.draw_ask_key(ctx) {
            // The next one waits.
        } else if self.start.basics {
            self.draw_basics(ctx);
        } else if self.start.bursts {
            self.draw_burst_choice(ctx);
        } else {
            self.draw_update(ctx);
        }
    }

    /// Puts all of them away without an answer: those not answered come with the next start.
    pub(super) fn hide_start(&mut self) {
        self.show_cheatsheet = false;
        self.close_ask_key();
        self.start.basics = false;
        self.start.bursts = false;
        self.updates.open = false;
    }

    /// Esc: closes the one on screen. Whether there was one.
    pub(super) fn close_start(&mut self) -> bool {
        if self.show_cheatsheet {
            self.show_cheatsheet = false;
        } else if self.close_ask_key() {
        } else if self.start.basics {
            self.close_basics();
        } else if self.start.bursts {
            self.start.bursts = false;
        } else if self.updates.open {
            self.updates.open = false;
        } else {
            return false;
        }
        true
    }

    /// What was set there is in use already; it is not asked again.
    fn close_basics(&mut self) {
        self.start.basics = false;
        self.settings.basics_seen = true;
        if self.settings.cull_by.is_none() {
            self.set_cull_by(CullBy::Groups);
        }
    }

    fn draw_basics(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let icon = self.icons.settings.clone();
        let (mut next, mut home) = (false, false);
        let mut s = self.settings.clone();
        let mut by = s.cull_by.unwrap_or(CullBy::Groups);
        let mut files = s.files();
        let open = floating(
            ctx,
            "Basic settings",
            &icon,
            (Align2::CENTER_CENTER, Vec2::ZERO),
            |ui| {
                ui.set_width(104.0 * UNIT);
                let head = |ui: &mut Ui, text: &str| {
                    ui.add_space(UNIT);
                    ui.label(RichText::new(text).font(theme::semibold(tokens::SIZE_BODY)));
                };
                let small = |ui: &mut Ui, text: &str| {
                    ui.label(RichText::new(text).small().color(p.text2));
                };
                ui.columns(2, |cols| {
                    let [left, right] = cols else { return };
                    head(left, "Your files");
                    for (f, name, about) in FILES {
                        left.radio_value(&mut files, f, name);
                        small(left, about);
                    }
                    head(left, "Going through the photos");
                    for (way, name, about) in groups::WAYS {
                        left.radio_value(&mut by, way, name).on_hover_text(about);
                    }
                    left.checkbox(&mut s.auto_advance, "Go on after a decision")
                        .on_hover_text("To the next photo");
                    left.checkbox(&mut s.mouse_cull, "Cull with the mouse")
                        .on_hover_text(format!("{}. {}", mouse::WORDS, mouse::ABOUT));
                    head(right, "Your keepers");
                    right.label("Copy them");
                    right.horizontal(|ui| {
                        ui.selectable_value(&mut s.save_mode, SaveMode::Live, "As I cull");
                        ui.selectable_value(&mut s.save_mode, SaveMode::Batch, "When I save");
                    });
                    right.label("Into this folder");
                    right.horizontal(|ui| {
                        home = ui.button("Choose…").clicked();
                        let now = s
                            .keepers_home
                            .as_deref()
                            .unwrap_or("asked at your first pick");
                        ui.add(egui::Label::new(RichText::new(now).small()).truncate());
                    });
                    right
                        .checkbox(&mut s.finish_by_itself, "Save and offer to sort at the end")
                        .on_hover_text("When every photo is decided; sorted by species");
                    head(right, "Look");
                    right.horizontal(|ui| {
                        for (pref, label) in THEMES {
                            ui.selectable_value(&mut s.theme, pref, label);
                        }
                    });
                    head(right, "Updates");
                    right.checkbox(&mut s.look_for_updates, updates::WORDS);
                    small(right, updates::ABOUT);
                });
                ui.add_space(UNIT);
                ui.separator();
                ui.horizontal(|ui| {
                    small(ui, "Everything else, and these again: Settings (Ctrl+,)");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        next = ui.add(go_button(&p, "Next")).clicked();
                    });
                });
            },
        );
        s.set_files(files);
        if s != self.settings {
            self.apply_settings(ctx, s, self.motion_pref);
        }
        if by != self.settings.cull_by.unwrap_or(CullBy::Groups) {
            self.set_cull_by(by);
        }
        if home {
            self.choose(Purpose::Home);
        }
        if next || !open {
            self.close_basics();
        }
    }

    fn draw_burst_choice(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let icon = self.icons.pick.clone();
        self.start.look_at_photos(ctx);
        let room = ctx.content_rect().size() - Vec2::new(6.0, 24.0) * UNIT;
        // Four pictures, two by two, as large as the window allows.
        let words = 7.0 * UNIT;
        let wide = ((room.x - UNIT) / 2.0)
            .min(((room.y / 2.0) - words) / PICTURE)
            .clamp(20.0 * UNIT, 62.0 * UNIT);
        let mut taken = None;
        let start = &mut self.start;
        let open = floating(
            ctx,
            "How do you want to look at bursts?",
            &icon,
            (Align2::CENTER_CENTER, Vec2::ZERO),
            |ui| {
                ui.set_width(2.0 * wide + UNIT);
                ui.label(
                    "When you come to a burst, Imai changes to the view you choose here. Single \
                     photos stay as they are, with the filmstrip.",
                );
                ui.add_space(UNIT / 2.0);
                for two in VIEWS.chunks(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = UNIT;
                        for &(view, name, about) in two {
                            let size = Vec2::new(wide, wide * PICTURE + words);
                            let r = card(ui, &p, size, start, (view, name, about));
                            if r.clicked() {
                                start.chosen = view;
                            }
                            if r.double_clicked() {
                                taken = Some(view);
                            }
                        }
                    });
                }
                ui.add_space(UNIT / 2.0);
                ui.checkbox(&mut start.suggest, SUGGEST)
                    .on_hover_text(SUGGEST_ABOUT);
                ui.horizontal(|ui| {
                    if ui.button(ONLY_STRIP).clicked() {
                        taken = Some(BurstView::Filmstrip);
                    }
                    let quiet = RichText::new("Change it at any time: W, or Settings").small();
                    ui.label(quiet.color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let text = format!("Use “{}”", self::name(start.chosen));
                        if ui.add(go_button(&p, &text)).clicked() {
                            taken = Some(start.chosen);
                        }
                    });
                });
            },
        );
        if let Some(v) = taken {
            self.settings.suggest_keepers = Some(self.start.suggest);
            self.set_burst_view(v);
        }
        if taken.is_some() || !open {
            self.start.bursts = false;
            self.start.photos = None;
        }
    }

    /// Changes what bursts are looked at with.
    pub fn set_burst_view(&mut self, to: BurstView) {
        self.settings.burst_view = Some(to);
        if to == BurstView::Ribbon {
            // It is where the filmstrip is.
            self.settings.show_filmstrip = true;
        }
        if let Some(v) = &mut self.viewer {
            v.note = Some(format!("Bursts: {}", name(to)));
        }
    }

    /// W: the next of the views.
    pub(super) fn next_burst_view(&mut self) {
        let now = self.settings.burst_view.unwrap_or_default();
        let all = [
            BurstView::Filmstrip,
            BurstView::Neighbours,
            BurstView::Ribbon,
            BurstView::Winner,
            BurstView::Shortlist,
        ];
        let at = all.iter().position(|v| *v == now).unwrap_or(0);
        self.set_burst_view(all[(at + 1) % all.len()]);
    }

    /// The views as a list, in Settings and the Options menu. Whether the pictures are wanted.
    pub(super) fn burst_view_list(ui: &mut Ui, now: &mut Option<BurstView>) -> bool {
        let mut v = now.unwrap_or_default();
        let before = v;
        ui.radio_value(&mut v, BurstView::Filmstrip, ONLY_STRIP);
        for (view, name, about) in VIEWS {
            ui.radio_value(&mut v, view, name).on_hover_text(about);
        }
        if v != before {
            *now = Some(v);
        }
        ui.button("Show them with pictures…").clicked()
    }
}

impl Start {
    /// The two photos, read on a worker.
    fn look_at_photos(&mut self, ctx: &egui::Context) {
        if self.photos.is_some() {
            return;
        }
        let Some(rx) = &self.coming else {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            let read = |jpeg: &[u8]| {
                let upright = imai_raw::model::Orientation::from_exif(1);
                let img = imai_raw::decode::decode_jpeg(jpeg, upright, None).ok()?;
                let size = [img.width, img.height].map(|n| n as usize);
                Some(egui::ColorImage::from_rgb(size, &img.pixels))
            };
            let spawned = std::thread::Builder::new()
                .name("imai-samples".into())
                .spawn(move || {
                    if let (Some(a), Some(b)) = (read(SHARP), read(SOFT)) {
                        let _ = tx.send([a, b]);
                    }
                    ctx.request_repaint();
                });
            if spawned.is_ok() {
                self.coming = Some(rx);
            }
            return;
        };
        if let Ok([a, b]) = rx.try_recv() {
            let load = |name: &str, img| {
                let img = egui::ImageData::Color(Arc::new(img));
                ctx.load_texture(name.to_owned(), img, TextureOptions::LINEAR)
            };
            self.photos = Some([load("sample-sharp", a), load("sample-soft", b)]);
            self.coming = None;
        }
    }
}

/// A picture's height, as part of its width.
const PICTURE: f32 = 0.56;

/// A view with its picture, its name and what it does.
fn card(
    ui: &mut Ui,
    p: &Palette,
    size: Vec2,
    start: &Start,
    (view, name, about): (BurstView, &str, &str),
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let on = start.chosen == view;
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    let painter = ui.painter_at(rect);
    let round = CornerRadius::same(tokens::RADIUS);
    painter.rect_filled(rect, round, p.bg);
    let pic = Rect::from_min_size(rect.min, Vec2::new(size.x, size.x * PICTURE)).shrink(UNIT / 2.0);
    let sketch = Sketch {
        painter: painter.with_clip_rect(pic),
        p,
        photos: start.photos.as_ref(),
    };
    sketch.draw(view, pic);
    let line = if on {
        Stroke::new(2.5, p.accent)
    } else if r.hovered() {
        Stroke::new(1.5, p.text2)
    } else {
        Stroke::new(tokens::HAIRLINE, p.border)
    };
    painter.rect_stroke(rect, round, line, StrokeKind::Inside);
    let x = rect.min.x + UNIT;
    let y = pic.max.y + UNIT / 2.0;
    let title = painter.text(
        Pos2::new(x, y),
        Align2::LEFT_TOP,
        name,
        theme::semibold(tokens::SIZE_BODY),
        if on { p.accent } else { p.text },
    );
    let font = FontId::proportional(tokens::SIZE_SMALL);
    let text = painter.layout(about.to_owned(), font, p.text2, size.x - 2.0 * UNIT);
    painter.galley(Pos2::new(x, title.max.y + 2.0), text, p.text2);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Draws a small window of Imai with a burst in it.
struct Sketch<'a> {
    painter: Painter,
    p: &'a Palette,
    photos: Option<&'a [TextureHandle; 2]>,
}

/// The animal's face in the sample: its middle, and half its height, as fractions of the width and
/// of the height.
const FACE: (f32, f32) = (0.64, 0.42);
const HALF: f32 = 0.36;

impl Sketch<'_> {
    /// Frame `n`'s face in `r`; each a little beside the one before, as in a burst.
    fn face(&self, r: Rect, n: u8, soft: bool, line: Option<Color32>) {
        let Some([sharp, blurred]) = self.photos else {
            self.painter
                .rect_filled(r, CornerRadius::same(2), self.p.surface);
            return;
        };
        let t = if soft { blurred } else { sharp };
        let s = t.resolution_vec2();
        let n = f32::from(n);
        let at = Pos2::new(
            FACE.0 + 0.03 * (n * 1.7).sin(),
            FACE.1 + 0.025 * (n * 2.3).cos(),
        );
        let half = Vec2::new(HALF * s.y / s.x * r.width() / r.height(), HALF);
        self.painter.image(
            t.id(),
            r,
            Rect::from_center_size(at, half * 2.0),
            Color32::WHITE,
        );
        if let Some(c) = line {
            let round = CornerRadius::same(2);
            self.painter
                .rect_stroke(r, round, Stroke::new(2.0, c), StrokeKind::Inside);
        }
    }

    fn photo(&self, r: Rect) {
        let Some([t, _]) = self.photos else {
            self.painter
                .rect_filled(r, CornerRadius::same(2), self.p.surface);
            return;
        };
        let s = t.resolution_vec2();
        // Cut to the shape of the place.
        let k = (r.width() / s.x).max(r.height() / s.y);
        let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), r.size() / (s * k));
        self.painter.image(t.id(), r, uv, Color32::WHITE);
    }

    fn strip(&self, r: Rect, here: usize) {
        self.painter
            .rect_filled(r, CornerRadius::ZERO, self.p.surface);
        let n = 9_u8;
        let wide = r.width() / f32::from(n);
        for i in 0..n {
            let x = r.min.x + f32::from(i) * wide;
            let cell = Rect::from_min_size(Pos2::new(x, r.min.y), Vec2::new(wide, r.height()));
            let here = usize::from(i) == here;
            self.photo(cell.shrink(if here { 1.0 } else { 2.5 }));
            if here {
                let line = Stroke::new(1.5, self.p.accent);
                self.painter.rect_stroke(
                    cell.shrink(1.0),
                    CornerRadius::same(1),
                    line,
                    StrokeKind::Inside,
                );
            }
        }
    }

    fn draw(&self, view: BurstView, r: Rect) {
        let (pick, blue) = (tokens::PICK, self.p.accent);
        let part = |x0: f32, y0: f32, x1: f32, y1: f32| {
            let at = |x: f32, y: f32| r.min + Vec2::new(x, y) * r.size();
            Rect::from_min_max(at(x0, y0), at(x1, y1))
        };
        // Square, as the faces are, in the middle of its place.
        let square = |r: Rect| Rect::from_center_size(r.center(), Vec2::splat(r.size().min_elem()));
        match view {
            BurstView::Filmstrip => {}
            BurstView::Neighbours => {
                self.photo(part(0.0, 0.0, 0.68, 0.82));
                self.strip(part(0.0, 0.84, 0.68, 1.0), 4);
                self.face(part(0.70, 0.0, 0.84, 0.245), 1, true, None);
                self.face(part(0.70, 0.265, 1.0, 0.735), 2, false, Some(blue));
                self.face(part(0.70, 0.755, 0.84, 1.0), 3, false, None);
                let words = [("Before", 0.12), ("Next", 0.87)];
                for (text, y) in words {
                    let font = FontId::proportional(tokens::SIZE_SMALL);
                    let at = part(0.855, y, 1.0, y).min;
                    self.painter
                        .text(at, Align2::LEFT_CENTER, text, font, self.p.text2);
                }
            }
            BurstView::Ribbon => {
                self.photo(part(0.2, 0.0, 0.8, 0.52));
                for n in 0..7_u8 {
                    let x = f32::from(n) / 7.0;
                    let here = n == 3;
                    let cell = part(x, if here { 0.55 } else { 0.58 }, x + 1.0 / 7.0, 0.86);
                    let line = match n {
                        1 => Some(tokens::REJECT),
                        2 => Some(pick),
                        3 => Some(blue),
                        _ => None,
                    };
                    let side = square(cell).shrink(if here { 0.0 } else { 2.0 });
                    self.face(side, n, n == 1 || n == 5, line);
                }
                let high = [
                    0.5, 0.2, 0.8, 0.9, 0.7, 0.2, 1.0, 0.6, 0.5, 0.3, 0.8, 0.9, 0.4, 0.6,
                ];
                let wide = 1.0 / 14.0;
                let mut x = 0.0;
                for h in high {
                    let bar = part(x + 0.005, 1.0 - 0.1 * h, x + wide - 0.005, 1.0);
                    self.painter
                        .rect_filled(bar, CornerRadius::ZERO, self.p.text2);
                    x += wide;
                }
            }
            BurstView::Winner => {
                self.face(part(0.0, 0.0, 0.49, 0.82), 2, false, Some(pick));
                self.face(part(0.51, 0.0, 1.0, 0.82), 5, true, Some(blue));
                for (place, text, fill) in [
                    (part(0.0, 0.86, 0.32, 1.0), "← This one stays", pick),
                    (part(0.34, 0.86, 0.66, 1.0), "↑ Keep both", self.p.border),
                    (part(0.68, 0.86, 1.0, 1.0), "This one is better →", blue),
                ] {
                    self.painter.rect_filled(place, CornerRadius::same(3), fill);
                    let ink = if fill == self.p.border {
                        self.p.text
                    } else {
                        Color32::BLACK
                    };
                    let font = FontId::proportional((place.width() / 11.0).clamp(7.0, 12.0));
                    self.painter
                        .text(place.center(), Align2::CENTER_CENTER, text, font, ink);
                }
            }
            BurstView::Shortlist => {
                for n in 0..15_u8 {
                    let (x, y) = (f32::from(n % 5) * 0.108, f32::from(n / 5) / 3.0);
                    let cell = part(x, y, x + 0.108, y + 1.0 / 3.0);
                    let on = matches!(n, 3 | 6 | 11);
                    let soft = matches!(n, 1 | 5 | 8 | 12);
                    self.face(square(cell).shrink(1.5), n, soft, on.then_some(pick));
                }
                for (k, n) in [3_u8, 6, 11].into_iter().enumerate() {
                    #[allow(clippy::cast_precision_loss)] // three
                    let (x, y) = (0.56 + 0.225 * (k % 2) as f32, 0.5 * (k / 2) as f32);
                    self.face(part(x, y, x + 0.215, y + 0.485), n, false, Some(pick));
                }
            }
        }
    }
}
