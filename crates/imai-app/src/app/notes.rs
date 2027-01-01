// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Notes page (Ctrl+T, and after a save): where photos were lost, at most three lessons
//! with the user's own photos, the charts behind them, and progress from session to session.

use egui::{
    Align2, Button, Color32, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
    pos2, vec2,
};
use imai_cull::xmp::Label;

use super::sorting::Sorting;
use super::{ImaiApp, UNIT, floating, section, state_dot};
use crate::notes::report::{Chart, ENOUGH, KEEPERS, Kind, Lesson, Report, Summary};
use crate::notes::{EXAMPLE_PX, MOST};
use crate::session::thousands;
use crate::theme::{self, Palette, tokens};
use crate::viewer::Viewer;

/// The page's width.
const WIDE: f32 = 104.0 * UNIT;
/// Sessions in the progress chart.
const SESSIONS: usize = 12;

enum Act {
    Go(usize),
    Stop,
    Resume,
    Scorecard,
    Progress,
    Sort,
}

impl ImaiApp {
    /// Opens the Notes page and starts measuring what was not measured yet.
    pub fn open_notes(&mut self) {
        let Some(v) = &mut self.viewer else { return };
        let root = v.lib.root.clone();
        v.notes.read(&root, &self.store);
        self.history.read(&self.store);
        self.notes_open = true;
        // A look in the middle of the cull is not the one at the end.
        self.notes_shown |= v.decided().1 >= v.len();
        self.notes_stopped = false;
    }

    /// Keeps this folder's summary for the Progress page, if Field Notes has looked at every
    /// decided photo it wants to: also when the page was never opened.
    pub(super) fn keep_session(&mut self) {
        let Some(v) = self.viewer.as_mut().filter(|v| v.ready) else {
            return;
        };
        if !v.notes.is_ready() || v.decided().1 < ENOUGH || !v.notes_jobs().0.is_empty() {
            return;
        }
        let root = v.lib.root.clone();
        let summary = v.notes_report().summary.clone();
        self.history.keep(&root, summary, &self.store);
    }

    /// Whether the Notes page is open.
    pub fn is_notes_open(&self) -> bool {
        self.notes_open
    }

    /// Takes in measurements, starts what is wanted, and keeps the results.
    pub(super) fn poll_notes(&mut self, ctx: &egui::Context) {
        self.history.read(&self.store);
        self.history.poll();
        let Some(v) = &mut self.viewer else { return };
        v.notes.poll(ctx);
        // Before anything is measured that is known already.
        self.use_what_is_known();
        let Some(v) = &mut self.viewer else { return };
        if !self.notes_open {
            return;
        }
        let bytes = std::sync::Arc::clone(&v.card_bytes);
        let mode = v.mode;
        // Moments, settings and places come from every photo's details.
        if !v.ready || !v.notes.is_ready() {
            return;
        }
        if !self.notes_stopped && !v.card_gone {
            let (jobs, _) = v.notes_jobs();
            if v.notes.is_running() {
                v.notes.hold(false);
                if v.notes.wants_telling() {
                    v.notes.tell(jobs.to_vec());
                }
            }
            if !jobs.is_empty() {
                let repaint = super::repaint_fn(ctx);
                v.notes.start(
                    jobs.to_vec(),
                    self.shown.lessons(),
                    &self.models,
                    bytes,
                    mode,
                    false,
                    repaint,
                );
                return;
            }
        }
        let root = v.lib.root.clone();
        v.notes.save(&root, &self.store);
        let report = v.notes_report();
        self.history
            .keep(&root, report.summary.clone(), &self.store);
        let want = v.notes_pictures(&report);
        v.notes.show(want, bytes, mode, super::repaint_fn(ctx));
    }

    pub(super) fn draw_notes(&mut self, ctx: &egui::Context) {
        if !self.notes_open || self.show_settings {
            return;
        }
        let sorting = self.sorting();
        let Some(v) = &mut self.viewer else {
            self.notes_open = false;
            return;
        };
        let new = v.new_picks();
        let report = if v.ready && v.notes.is_ready() {
            v.notes_report()
        } else {
            std::sync::Arc::default()
        };
        let decided = v.decided().1;
        let left = {
            let (jobs, all) = v.notes_jobs();
            (jobs.len(), all)
        };
        let v = &*v;
        let sessions = self.history.last(SESSIONS);
        let icon = self.icons.histogram.clone();
        let mut act = None;
        let stopped = self.notes_stopped;
        let saved = self.finish.saved.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Field Notes", &icon, anchor, |ui| {
            let screen = ui.ctx().content_rect();
            let wide = (screen.width() - 8.0 * UNIT).min(WIDE);
            ui.set_width(wide);
            if let Some(s) = saved {
                ui.label(s);
                ui.add_space(UNIT / 2.0);
            }
            if !new.is_empty() {
                new_picks(ui, v, &new, &mut act);
            } else if decided >= v.len()
                && let Some(s) = sorting
            {
                next_step(ui, s, &mut act);
            }
            status(ui, v, &report, (decided, left), stopped, &mut act);
            if report.looked == 0 {
                return;
            }
            let high = (screen.height() - 30.0 * UNIT).max(30.0 * UNIT);
            egui::ScrollArea::vertical()
                .min_scrolled_height(high)
                .max_height(high)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // Room for the scroll bar; fixed, so the window never grows by itself.
                    ui.set_width(wide - 2.0 * UNIT);
                    page(ui, v, &report, &sessions, &mut act);
                });
        });
        match act {
            Some(Act::Go(i)) => {
                if let Some(v) = &mut self.viewer {
                    v.go(i);
                }
                self.finish.away = true;
                self.notes_open = false;
            }
            Some(Act::Stop) => {
                if let Some(v) = &mut self.viewer {
                    v.notes.stop();
                }
                self.notes_stopped = true;
            }
            Some(Act::Resume) => self.notes_stopped = false,
            Some(Act::Scorecard) => {
                self.notes_open = false;
                self.open_scorecard();
            }
            Some(Act::Progress) => {
                self.notes_open = false;
                self.open_progress();
            }
            Some(Act::Sort) => self.go_on_sorting(ctx),
            None => {}
        }
        if !open {
            self.notes_open = false;
        }
    }
}

/// The line on top: how many photos, or how far it is.
/// The way on from here: culling is done, the keepers can be sorted.
fn next_step(ui: &mut Ui, s: Sorting, act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    let (button, about) = match s {
        Sorting::NotBegun => (
            "Continue to sorting",
            "Imai names the animals and puts the keepers into species folders.".to_owned(),
        ),
        Sorting::Naming(done, all) => (
            "Continue to sorting",
            format!("Naming {} of {}", thousands(done), thousands(all)),
        ),
        Sorting::ToName(n) => (
            "Resume sorting",
            format!(
                "{} moment{} left to name",
                thousands(n),
                if n == 1 { "" } else { "s" }
            ),
        ),
        Sorting::ToReview(n) => (
            "Resume sorting",
            format!("{} species to look over", thousands(n)),
        ),
        Sorting::Done => ("Show the species", "Sorted and looked over.".to_owned()),
    };
    ui.horizontal(|ui| {
        if ui.add(super::widgets::go_button(&p, button)).clicked() {
            *act = Some(Act::Sort);
        }
        ui.label(RichText::new(about).color(p.text2));
    });
    ui.add_space(UNIT / 2.0);
}

/// So many new picks are listed; more are only counted.
const LISTED: usize = 8;

/// The photos picked since the shoot was sorted: what Imai saw in each, and the way on.
fn new_picks(ui: &mut Ui, v: &Viewer, new: &[usize], act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    ui.horizontal(|ui| {
        if ui
            .add(super::widgets::go_button(&p, "Sort the new picks"))
            .clicked()
        {
            *act = Some(Act::Sort);
        }
        let words = match new.len() {
            1 => "1 new pick since you sorted".to_owned(),
            n => format!("{} new picks since you sorted", thousands(n)),
        };
        ui.label(theme::title(words));
    });
    for &i in new.iter().take(LISTED) {
        let Some(photo) = v.lib.photos.get(i) else {
            continue;
        };
        ui.horizontal(|ui| {
            if ui.link(&photo.name).clicked() {
                *act = Some(Act::Go(i));
            }
            let score = v.quality(i).map(|(s, _)| format!("score {s}  ·  "));
            let words = format!("{}{}", score.unwrap_or_default(), v.face_in_words(i));
            ui.label(RichText::new(words).small().color(p.text2));
        });
    }
    if new.len() > LISTED {
        let words = format!("and {} more", thousands(new.len() - LISTED));
        ui.label(RichText::new(words).small().color(p.text2));
    }
    ui.add_space(UNIT);
}

fn status(
    ui: &mut Ui,
    v: &Viewer,
    r: &Report,
    (decided, (left, all)): (usize, (usize, usize)),
    stopped: bool,
    act: &mut Option<Act>,
) {
    let p = theme::current(ui.ctx());
    let measuring = v.notes.is_running() && left > 0 && !stopped;
    if measuring {
        ui.horizontal(|ui| {
            if ui.button("Stop").clicked() {
                *act = Some(Act::Stop);
            }
            #[allow(clippy::cast_precision_loss)] // a bar
            let part = (all - left) as f32 / all.max(1) as f32;
            let text = format!("Looking at photo {} of {}", all - left + 1, thousands(all));
            ui.add(egui::ProgressBar::new(part).text(text));
        });
    } else if decided == 0 {
        ui.label("Pick or reject some photos first. Field Notes learns from both.");
        return;
    } else if !v.ready || !v.notes.is_ready() {
        ui.label("Reading the photos…");
        return;
    }
    let mut words = vec![if r.looked < decided && decided > MOST {
        format!(
            "{} of your {} decided photos, drawn by lot",
            thousands(r.looked),
            thousands(decided)
        )
    } else if r.looked < decided {
        format!(
            "{} of your {} decided photos",
            thousands(r.looked),
            thousands(decided)
        )
    } else {
        format!("All {} decided photos", thousands(decided))
    }];
    if stopped {
        words.push("stopped".into());
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(words.join("  ·  ")).small().color(p.text2));
        if stopped && ui.link("Go on").clicked() {
            *act = Some(Act::Resume);
        }
        if ui.link("All the numbers").clicked() {
            *act = Some(Act::Scorecard);
        }
        if ui.link("Over the months").clicked() {
            *act = Some(Act::Progress);
        }
    });
    if let Some(why) = &v.notes.no_finder {
        ui.horizontal(|ui| {
            state_dot(ui, Some(tokens::SUGGEST));
            let text = format!("Looked at the focus point instead of the animal. {why}");
            ui.add(egui::Label::new(RichText::new(text).small()).wrap());
        });
    }
}

fn page(ui: &mut Ui, v: &Viewer, r: &Report, sessions: &[&Summary], act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    section(ui, &p, "Your score");
    rating(ui, &p, r, v.weights);
    let auto = v.autopicked();
    if auto > 0 {
        let text = format!(
            "{} of these photos were decided by Imai, not by you.",
            thousands(auto)
        );
        ui.label(RichText::new(text).small().color(p.text2));
    }

    section(ui, &p, "Where your photos went");
    kinds(ui, &p, r);

    section(ui, &p, "To work on");
    if r.lessons.is_empty() {
        let text = if r.summary.told < ENOUGH {
            format!("Lessons need at least {ENOUGH} photos.")
        } else {
            "Nothing stands out: no setting cost you clearly more than the others.".into()
        };
        ui.label(RichText::new(text).color(p.text2));
    }
    for (n, l) in r.lessons.iter().enumerate() {
        lesson(ui, &p, v, n + 1, l, act);
    }
    if let Some(good) = &r.good {
        section(ui, &p, "Going well");
        ui.label(good);
    }

    section(ui, &p, "Sharp photos by");
    let half = ui.available_width() / 2.0 - 3.0 * UNIT;
    for pair in r.charts.chunks(2) {
        ui.horizontal_top(|ui| {
            for c in pair {
                ui.allocate_ui(vec2(half, 0.0), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(half);
                        chart(ui, &p, c);
                    });
                });
                ui.add_space(2.0 * UNIT);
            }
        });
        ui.add_space(UNIT);
    }

    ui.horizontal_top(|ui| {
        if !r.focus_points.is_empty() {
            ui.allocate_ui(vec2(half, 0.0), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    section(ui, &p, "Where you focused");
                    focus_map(ui, &p, &r.focus_points);
                });
            });
            ui.add_space(2.0 * UNIT);
        }
        ui.vertical(|ui| {
            if let Some((half, most, _)) = r.iso {
                section(ui, &p, "ISO");
                ui.label(format!(
                    "Half of your photos are at ISO {} or more; the highest is {}.",
                    thousands(half as usize),
                    thousands(most as usize)
                ));
                ui.label(
                    RichText::new("Not part of the score: grain can be reduced later.")
                        .small()
                        .color(p.text2),
                );
            }
            if let Some((stops, n, raw)) = r.room {
                section(ui, &p, "Exposure");
                exposure(ui, &p, stops, n, raw);
            }
            if sessions.len() > 1 {
                section(ui, &p, "Session by session");
                progress(ui, &p, sessions);
            }
        });
    });
    ui.add_space(UNIT);
    ui.label(
        RichText::new(
            "Imai sees sharpness, light and settings. It cannot judge pose, behaviour or beauty: \
             there your own choice counts.",
        )
        .small()
        .color(p.text2),
    );
}

/// The session's score, what it is made of, and the share of keepers beside it.
#[allow(clippy::many_single_char_names)] // p, r, s, q, v
fn rating(ui: &mut Ui, p: &Palette, r: &Report, weights: [u32; 4]) {
    let s = &r.summary;
    let keepers = format!(
        "You kept {} of {} photos ({:.0} %). This does not count in the score: bursts are meant \
         to be thinned out.",
        thousands(s.kept),
        thousands(s.decided),
        share(s.kept, s.decided) * 100.0
    );
    let Some(q) = r.rating else {
        ui.label(format!(
            "The score needs at least {KEEPERS} keepers in which the animal can be seen."
        ));
        ui.label(RichText::new(keepers).small().color(p.text2));
        return;
    };
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(18.0 * UNIT);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(q.score.to_string())
                        .font(theme::semibold(40.0))
                        .color(p.accent),
                );
                ui.label(RichText::new("out of 100").color(p.text2));
            });
            ui.label(RichText::new(in_words(q.score)).font(theme::semibold(tokens::SIZE_SMALL)));
        });
        ui.vertical(|ui| {
            egui::Grid::new("notes-score")
                .num_columns(4)
                .spacing([1.5 * UNIT, UNIT / 2.0])
                .show(ui, |ui| {
                    let names = ["Sharpness", "Light", "Framing", "Size in the frame"];
                    for ((name, part), weight) in names.iter().zip(q.parts).zip(weights) {
                        let Some(v) = part else { continue };
                        ui.label(RichText::new(*name).small());
                        bar(ui, p, f32::from(v) / 100.0, p.accent);
                        ui.label(RichText::new(v.to_string()).small());
                        ui.label(
                            RichText::new(format!("counts {weight} %"))
                                .small()
                                .color(p.text2),
                        );
                        ui.end_row();
                    }
                });
        });
    });
    ui.label(
        RichText::new(format!(
            "The quality of {} keepers, every one of their {} moments counted once.",
            if q.keepers < s.kept {
                format!("{} of your {}", thousands(q.keepers), thousands(s.kept))
            } else {
                format!("your {}", thousands(q.keepers))
            },
            thousands(q.moments)
        ))
        .small()
        .color(p.text2),
    );
    ui.label(RichText::new(keepers).small().color(p.text2));
}

/// What a score means.
fn in_words(score: u8) -> &'static str {
    match score {
        90.. => "Excellent",
        80..90 => "Very good",
        70..80 => "Good",
        55..70 => "Fair",
        _ => "Room to grow",
    }
}

/// A bar filled to `part`, 0 to 1.
fn bar(ui: &mut Ui, p: &Palette, part: f32, ink: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0 * UNIT, 1.5 * UNIT), Sense::hover());
    let r2 = CornerRadius::same(2);
    ui.painter().rect_filled(rect, r2, p.border);
    let filled = Rect::from_min_size(
        rect.min,
        vec2(rect.width() * part.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter().rect_filled(filled, r2, ink);
}

fn colour(k: Kind, p: &Palette) -> Color32 {
    match k {
        Kind::Kept => tokens::PICK,
        Kind::Focus => tokens::SUGGEST,
        Kind::Movement => tokens::REJECT,
        Kind::Blown => theme::label_colour(Label::Purple),
        Kind::Other => p.text2,
        Kind::Unclear => p.border,
    }
}

#[allow(clippy::cast_precision_loss)] // photo counts
fn share(n: usize, of: usize) -> f32 {
    if of == 0 { 0.0 } else { n as f32 / of as f32 }
}

/// One bar in parts, with every part named and counted below it.
fn kinds(ui: &mut Ui, p: &Palette, r: &Report) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 3.0 * UNIT), Sense::hover());
    let shown: Vec<&(Kind, usize)> = r.kinds.iter().filter(|k| k.1 > 0).collect();
    let words = shown
        .iter()
        .map(|(k, n)| format!("{} {n}", k.name()))
        .collect::<Vec<_>>()
        .join(", ");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &words));
    let mut x = rect.min.x;
    for (k, n) in &shown {
        let w = rect.width() * share(*n, r.looked);
        // A hairline between the parts, so neighbours never run together.
        let part = Rect::from_min_size(pos2(x, rect.min.y), vec2((w - 2.0).max(1.0), 3.0 * UNIT));
        ui.painter()
            .rect_filled(part, CornerRadius::same(2), colour(*k, p));
        x += w;
    }
    ui.add_space(UNIT / 2.0);
    ui.horizontal_wrapped(|ui| {
        for (k, n) in shown {
            // Kept together: a dot is never parted from its words.
            let text = format!(
                "{} {} ({:.0} %)",
                k.name(),
                thousands(*n),
                share(*n, r.looked) * 100.0
            );
            ui.scope(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.horizontal(|ui| {
                    state_dot(ui, Some(colour(*k, p)));
                    ui.label(RichText::new(text).small());
                });
            });
        }
    });
}

fn lesson(ui: &mut Ui, p: &Palette, v: &Viewer, n: usize, l: &Lesson, act: &mut Option<Act>) {
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(CornerRadius::same(tokens::RADIUS))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::title(format!("{n}. {}", l.title)));
            ui.label(&l.evidence);
            ui.label(RichText::new(format!("Next time: {}", l.try_next)).color(p.accent));
            if l.examples.is_empty() {
                return;
            }
            ui.add_space(UNIT / 2.0);
            ui.horizontal(|ui| {
                #[allow(clippy::cast_precision_loss)] // a few hundred
                let side = EXAMPLE_PX as f32 * 0.6;
                for &i in &l.examples {
                    let name = v.lib.photos.get(i).map_or("", |ph| ph.name.as_str());
                    ui.vertical(|ui| {
                        if let Some(Some(t)) = v.notes.pictures.get(&i) {
                            let img = egui::Image::new((t.id(), Vec2::splat(side)))
                                .corner_radius(4)
                                .sense(Sense::click());
                            if ui.add(img).on_hover_text("Go to this photo").clicked() {
                                *act = Some(Act::Go(i));
                            }
                        }
                        let link = Button::new(RichText::new(name).small()).frame(false);
                        if ui.add(link).clicked() {
                            *act = Some(Act::Go(i));
                        }
                    });
                    ui.add_space(UNIT);
                }
            });
        });
    ui.add_space(UNIT);
}

/// Sharp photos as a share of each group, with the counts.
fn chart(ui: &mut Ui, p: &Palette, c: &Chart) {
    ui.label(RichText::new(c.by).font(theme::semibold(tokens::SIZE_SMALL)));
    ui.add_space(UNIT / 2.0);
    egui::Grid::new(("notes", c.by))
        .num_columns(3)
        .spacing([1.5 * UNIT, UNIT / 2.0])
        .show(ui, |ui| {
            for b in &c.bars {
                ui.label(RichText::new(&b.label).small());
                let s = share(b.sharp, b.total);
                // Few photos say little: drawn faint.
                let ink = if b.total < 10 {
                    p.accent.gamma_multiply(0.45)
                } else {
                    p.accent
                };
                bar(ui, p, s, ink);
                ui.label(
                    RichText::new(format!("{:.0} %  of {}", s * 100.0, thousands(b.total)))
                        .small()
                        .color(p.text2),
                );
                ui.end_row();
            }
        });
}

/// Every focus point drawn on one animal.
fn focus_map(ui: &mut Ui, p: &Palette, points: &[(f32, f32, bool)]) {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0 * UNIT, 20.0 * UNIT), Sense::hover());
    let on = points
        .iter()
        .filter(|(x, y, _)| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y))
        .count();
    let words = format!("{on} of {} focus points on the animal", points.len());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &words));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), p.raised);
    // The animal's box is the middle half of the map.
    let animal = Rect::from_center_size(rect.center(), rect.size() / 2.0);
    painter.rect_stroke(
        animal,
        CornerRadius::same(4),
        Stroke::new(1.5, p.text2),
        StrokeKind::Middle,
    );
    painter.text(
        animal.center_top() - vec2(0.0, 4.0),
        Align2::CENTER_BOTTOM,
        "the animal",
        egui::FontId::proportional(11.0),
        p.text2,
    );
    for sharp in [true, false] {
        for (x, y, s) in points.iter().filter(|q| q.2 == sharp) {
            // Far ones are drawn at the edge.
            let at = animal.min + vec2(x * animal.width(), y * animal.height());
            let at = rect.shrink(4.0).clamp(at);
            let ink = if *s { tokens::PICK } else { tokens::SUGGEST };
            painter.circle_filled(at, 3.0, ink.gamma_multiply(0.75));
        }
    }
    ui.horizontal(|ui| {
        state_dot(ui, Some(tokens::PICK));
        ui.label(RichText::new("sharp").small());
        state_dot(ui, Some(tokens::SUGGEST));
        ui.label(RichText::new("not sharp").small());
    });
    ui.label(RichText::new(words).small().color(p.text2));
}

/// How far from blown the photos are, on a scale of three stops.
fn exposure(ui: &mut Ui, p: &Palette, stops: f32, n: usize, raw: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(26.0 * UNIT, 2.0 * UNIT), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), p.border);
    let x = rect.max.x - rect.width() * (stops / 3.0).clamp(0.0, 1.0);
    let used = Rect::from_min_max(rect.min, pos2(x, rect.max.y));
    ui.painter()
        .rect_filled(used, CornerRadius::same(2), p.accent);
    let half = "Half of your photos could have been";
    ui.label(if stops < 0.15 {
        "The brightest parts reach white in most photos.".to_owned()
    } else {
        format!("{half} {stops:.1} stops brighter before anything turned white.")
    });
    let from = if raw > 0 {
        format!("From the RAW data of {raw} photos.")
    } else {
        format!(
            "From the camera's JPEG in {n} photos, so only roughly. Imai uses the RAW data where \
             it can read it."
        )
    };
    ui.label(RichText::new(from).small().color(p.text2));
}

/// Each session's sharp, out-of-focus and smeared photos.
fn progress(ui: &mut Ui, p: &Palette, sessions: &[&Summary]) {
    egui::Grid::new("notes-progress")
        .num_columns(3)
        .spacing([1.5 * UNIT, UNIT / 2.0])
        .show(ui, |ui| {
            for s in sessions {
                ui.label(RichText::new(&s.day).small());
                let (rect, _) =
                    ui.allocate_exact_size(vec2(16.0 * UNIT, 1.5 * UNIT), Sense::hover());
                let mut x = rect.min.x;
                for (n, ink) in [
                    (s.sharp, p.accent),
                    (s.focus, tokens::SUGGEST),
                    (s.movement, tokens::REJECT),
                ] {
                    let w = rect.width() * share(n, s.told);
                    let part = Rect::from_min_size(
                        pos2(x, rect.min.y),
                        vec2((w - 1.0).max(0.0), rect.height()),
                    );
                    ui.painter().rect_filled(part, CornerRadius::same(2), ink);
                    x += w;
                }
                ui.label(
                    RichText::new(match s.score {
                        Some(q) => format!(
                            "{:.0} % sharp  ·  score {q}",
                            share(s.sharp, s.told) * 100.0
                        ),
                        None => format!("{:.0} % sharp", share(s.sharp, s.told) * 100.0),
                    })
                    .small()
                    .color(p.text2),
                );
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        for (ink, name) in [
            (p.accent, "sharp"),
            (tokens::SUGGEST, "out of focus"),
            (tokens::REJECT, "movement"),
        ] {
            state_dot(ui, Some(ink));
            ui.label(RichText::new(name).small().color(p.text2));
        }
    });
}
