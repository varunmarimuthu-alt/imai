// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Names window (Ctrl+N): one button names the picks, then the user goes through them with
//! the keyboard or the mouse. The photo itself stays in the main window.

use std::collections::BTreeSet;

use egui::{Align, Align2, Button, Key, Layout, Modifiers, RichText, Ui, Vec2};

use super::{ImaiApp, UNIT, floating, keycap, state_dot};
use crate::naming::{Entry, Name, Outcome};
use crate::session::thousands;
use crate::theme::{self, tokens};
use crate::viewer::Viewer;
use crate::viewer::names::Row;

/// What the window remembers between frames.
#[derive(Debug, Clone, Default)]
pub(super) struct NamesWindow {
    /// The text in "Another name".
    typed: String,
    /// The photo it was typed for: moving on empties it.
    typed_for: usize,
    /// The row last scrolled to.
    shown_row: Option<usize>,
    /// The species named in the text typed or pasted, and that text.
    mentioned: (String, Vec<Name>),
    /// The question that goes with the picture on the clipboard.
    words: Option<String>,
}

/// Imai's guesses, for the question to an AI.
fn hints(e: Option<&Entry>) -> Vec<String> {
    e.into_iter()
        .flat_map(|e| &e.guesses)
        .filter(|g| !g.name.scientific.is_empty())
        .map(|g| format!("{} ({})", g.name.common, g.name.scientific))
        .collect()
}

/// AI apps that take a picture and a question, each with a free plan at the time of writing.
const APPS: [(&str, &str); 3] = [
    ("Claude", "https://claude.ai/new"),
    ("Gemini", "https://gemini.google.com/app"),
    ("ChatGPT", "https://chatgpt.com/"),
];

/// What a click or key asks for.
enum Act {
    Start {
        again: bool,
    },
    Stop,
    Confirm(Name),
    TakeBack,
    ConfirmSure,
    Go(usize),
    Sort,
    Unsort,
    ChooseOutput,
    /// Ask about the moment shown; or copy the question.
    Ask {
        copy: bool,
    },
    StopAsking,
    CopyWords,
    Settings,
}

impl ImaiApp {
    /// Opens the Names window, on a pick.
    pub fn open_names(&mut self, ctx: &egui::Context) {
        let Some(v) = &mut self.viewer else { return };
        v.names.load_list(&self.models, super::repaint_fn(ctx));
        if v.name_row_here().is_none() {
            v.step_name_row(true);
        }
        self.names_window = Some(NamesWindow::default());
    }

    /// Where the AIs' keys are kept, for tests.
    pub fn keys(&self) -> std::sync::Arc<dyn crate::ai::Keys> {
        std::sync::Arc::clone(&self.keys.0)
    }

    /// Whether the Names window is open.
    pub fn names_open(&self) -> bool {
        self.names_window.is_some()
    }

    /// Names the picks not named yet, or with `again` every one the user has not confirmed.
    pub fn name_picks(&mut self, ctx: &egui::Context, again: bool) {
        let Some(v) = &mut self.viewer else { return };
        let tasks = v.name_tasks(again);
        let knowing = crate::naming::Knowing {
            place: self.settings.naming_place.clone(),
            second: self
                .settings
                .ai
                .on
                .then(|| self.settings.second(&self.keys)),
            learned: self
                .settings
                .learn
                .then(|| std::sync::Arc::clone(self.learning.learned())),
        };
        v.names
            .start(&self.models, tasks, knowing, super::repaint_fn(ctx));
    }

    /// The window's keys, before the viewer's: 1–3 choose a guess, Enter accepts the first,
    /// Up and Down go from moment to moment.
    pub(super) fn names_keys(&mut self, ctx: &egui::Context) {
        if self.names_window.is_none() {
            return;
        }
        let Some(v) = &mut self.viewer else { return };
        let k = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if k(Key::ArrowDown) {
            v.step_name_row(true);
        }
        if k(Key::ArrowUp) {
            v.step_name_row(false);
        }
        // On a photo with nothing to choose from, the numbers are stars as always.
        let Some(e) = entry_here(v) else { return };
        let mut choice = None;
        for (key, n) in [
            (Key::Enter, 0),
            (Key::Num1, 0),
            (Key::Num2, 1),
            (Key::Num3, 2),
        ] {
            if (e.guesses.len() > n || (key == Key::Enter && e.confirmed.is_some())) && k(key) {
                choice = Some((n, key == Key::Enter));
            }
        }
        if let Some((n, enter)) = choice {
            // Enter keeps a name already chosen.
            let kept = enter.then(|| e.confirmed.clone()).flatten();
            if let Some(name) = kept.or_else(|| e.guesses.get(n).map(|g| g.name.clone())) {
                v.confirm_name(name);
            }
        }
    }

    /// Asks the AI chosen in Settings about one moment, or copies the question for another.
    fn ask_about(&mut self, ctx: &egui::Context, row: &Row, copy: bool) {
        let Some(v) = &mut self.viewer else { return };
        let photo = row.frames.first().and_then(|&i| v.lib.photos.get(i));
        let Some(path) = photo.map(|p| p.path.clone()) else {
            return;
        };
        let about = crate::naming::About {
            path,
            place: self.settings.naming_place.clone(),
            hints: hints(v.names.of_moment(&row.ids)),
            ai: (!copy).then(|| self.settings.second(&self.keys)),
        };
        v.names
            .ask(&self.models, &row.ids, about, super::repaint_fn(ctx));
    }

    pub(super) fn draw_names_window(&mut self, ctx: &egui::Context) {
        // Settings cover everything; the window is there again when they are closed.
        if self.show_settings {
            return;
        }
        let Some(mut w) = self.names_window.take() else {
            return;
        };
        let Some(v) = &mut self.viewer else { return };
        if w.typed_for != v.cur {
            w.typed.clear();
            w.typed_for = v.cur;
            w.words = None;
        }
        if let Some(c) = v.names.poll_asking() {
            let size = [c.picture.width, c.picture.height];
            ctx.copy_image(egui::ColorImage::from_rgb(size, &c.picture.pixels));
            w.words = Some(c.words);
        }
        let rows = v.name_rows();
        let here = v.name_row_here();
        let to_sort = v.to_sort();
        let asks = self.settings.ai.on.then(|| self.settings.ai.name());
        let ai = self.settings.ai.clone();
        let mut act = None;
        let mut place = self.settings.naming_place.clone();
        let icon = self.icons.names.clone();
        let anchor = (Align2::RIGHT_TOP, Vec2::new(-2.0 * UNIT, 10.0 * UNIT));
        let open = floating(ctx, "Names", &icon, anchor, |ui| {
            ui.set_width(48.0 * UNIT);
            if rows.is_empty() {
                ui.label("Pick some photos first (P), then come back to name them.");
                return;
            }
            run_section(ui, v, &rows, &mut place, asks, &mut act);
            if let Some(at) = here {
                ui.separator();
                choice_section(ui, v, &rows[at], &mut w, &mut act);
                ask_section(ui, v, &rows[at], &w, &ai, &mut act);
            }
            sort_section(ui, v, &to_sort, &mut act);
            ui.separator();
            list_section(ui, v, &rows, here, &mut w, &mut act);
        });
        self.settings.naming_place = place;
        match act {
            Some(Act::Start { again }) => self.name_picks(ctx, again),
            Some(Act::Stop) => {
                v.names.stop();
                // Nothing is sorted by itself after that.
                self.finish.step = None;
            }
            Some(Act::Confirm(n)) => {
                w.typed.clear();
                v.confirm_name(n);
            }
            Some(Act::TakeBack) => {
                if let Some(at) = here {
                    v.names.confirm(&rows[at].ids, None);
                }
            }
            Some(Act::ConfirmSure) => {
                let n = v.confirm_sure_names();
                v.note = Some(format!(
                    "Confirmed {n} name{}",
                    if n == 1 { "" } else { "s" }
                ));
            }
            Some(Act::Go(row)) => v.go_to_name_row(row),
            Some(Act::Sort) => {
                v.sort_named();
            }
            Some(Act::Unsort) => {
                v.unsort();
            }
            Some(Act::Ask { copy }) => {
                w.words = None;
                if let Some(at) = here {
                    self.ask_about(ctx, &rows[at], copy);
                }
            }
            Some(Act::StopAsking) => v.names.asking = None,
            Some(Act::CopyWords) => {
                if let Some(words) = &w.words {
                    ctx.copy_text(words.clone());
                    v.note = Some("Question copied".to_owned());
                }
            }
            Some(Act::Settings) => self.show_settings = true,
            Some(Act::ChooseOutput) => self.choose(crate::picker::Purpose::Save),
            None => {}
        }
        if open {
            self.names_window = Some(w);
        }
    }
}

/// What is known about the moment of the photo shown.
fn entry_here(v: &mut Viewer) -> Option<Entry> {
    let at = v.name_row_here()?;
    let rows = v.name_rows();
    v.names.of_moment(&rows[at].ids).cloned()
}

/// The top: how many are named, the place, and the button or the progress.
#[allow(clippy::too_many_lines)] // one section, top to bottom
fn run_section(
    ui: &mut Ui,
    v: &Viewer,
    rows: &[Row],
    place: &mut String,
    asks: Option<&str>,
    act: &mut Option<Act>,
) {
    let p = theme::current(ui.ctx());
    let (mut new, mut check, mut sure, mut confirmed) = (0, 0, 0, 0);
    for r in rows {
        match v.names.of_moment(&r.ids) {
            None => new += 1,
            Some(e) if e.confirmed.is_some() => confirmed += 1,
            // The card was out: worth another try.
            Some(e) if e.outcome == Outcome::Unreadable => new += 1,
            Some(e) if e.outcome == Outcome::Sure => sure += 1,
            Some(_) => check += 1,
        }
    }
    let photos: usize = rows.iter().map(|r| r.frames.len()).sum();
    let mut words = vec![format!(
        "{} pick{} in {} moment{}",
        thousands(photos),
        plural(photos),
        thousands(rows.len()),
        plural(rows.len())
    )];
    for (n, what) in [
        (confirmed, "confirmed"),
        (sure, "sure"),
        (check, "to check"),
    ] {
        if n > 0 {
            words.push(format!("{} {what}", thousands(n)));
        }
    }
    ui.label(RichText::new(words.join("  ·  ")).small().color(p.text2));
    if let Some((done, total, started)) = v.names.progress() {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Stop").clicked() {
                    *act = Some(Act::Stop);
                }
                #[allow(clippy::cast_precision_loss)] // a bar
                let part = |(done, total): (usize, usize)| done as f32 / total.max(1) as f32;
                let second = v.names.second_progress();
                let part = part(second.unwrap_or((done, total)));
                let text = if let Some((done, total)) = second {
                    format!(
                        "Second opinion: {} of {}",
                        thousands(done),
                        thousands(total)
                    )
                } else if started {
                    format!("{} of {}", thousands(done), thousands(total))
                } else {
                    "Starting…".into()
                };
                ui.add(egui::ProgressBar::new(part).text(text));
            });
        });
        return;
    }
    line(ui, 4.0 * UNIT, |ui| {
        let label = ui.label("Place");
        ui.add(
            egui::TextEdit::singleline(place)
                .hint_text("Park, town, state or country; empty: the photos' GPS")
                .char_limit(80)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
    });
    ui.horizontal_wrapped(|ui| {
        if new > 0 {
            let text = if new == rows.len() {
                "Name my picks".to_owned()
            } else {
                format!("Name {new} new")
            };
            let b = Button::new(RichText::new(text).color(theme::on_accent(&p))).fill(p.accent);
            // Moments are known once every photo's details are read.
            let hint = "Still reading the photos…";
            if ui
                .add_enabled(v.ready, b)
                .on_disabled_hover_text(hint)
                .clicked()
            {
                *act = Some(Act::Start { again: false });
            }
        }
        if sure > 0
            && ui
                .button(format!("Confirm the {} sure", thousands(sure)))
                .clicked()
        {
            *act = Some(Act::ConfirmSure);
        }
        if check + sure > 0
            && ui
                .button("Name again")
                .on_hover_text("For a changed place. Confirmed names stay.")
                .clicked()
        {
            *act = Some(Act::Start { again: true });
        }
    });
    if let Some(who) = asks
        && (new > 0 || check > 0)
    {
        let text = format!("{who} is asked about those Imai is unsure of (Settings).");
        ui.label(RichText::new(text).small().color(p.text2));
    }
    if let Some(e) = &v.names.problem {
        ui.horizontal(|ui| {
            state_dot(ui, Some(tokens::SUGGEST));
            ui.add(egui::Label::new(RichText::new(e).small()).wrap());
        });
    }
}

/// Sorting the copies: into which folders, and the button.
fn sort_section(ui: &mut Ui, v: &Viewer, to_sort: &[(usize, String)], act: &mut Option<Act>) {
    let sorted = !v.cull.folders.is_empty();
    if (to_sort.is_empty() && !sorted) || v.names.is_naming() {
        return;
    }
    let p = theme::current(ui.ctx());
    ui.separator();
    if let Some((done, total)) = v.cull.save_progress() {
        #[allow(clippy::cast_precision_loss)] // a bar
        let part = done as f32 / total.max(1) as f32;
        let text = format!("Sorting {} of {}", thousands(done), thousands(total));
        ui.add(egui::ProgressBar::new(part).text(text));
        return;
    }
    if v.cull.output().is_none() {
        ui.horizontal(|ui| {
            if ui.button("Choose output folder…").clicked() {
                *act = Some(Act::ChooseOutput);
            }
            ui.label(RichText::new("to sort by species").small().color(p.text2));
        });
        return;
    }
    ui.horizontal(|ui| {
        let n = to_sort.len();
        if n > 0 {
            let text = format!("Sort {} into folders", thousands(n));
            let b = ui.button(text).on_hover_text(folders_in_words(to_sort));
            if b.clicked() {
                *act = Some(Act::Sort);
            }
        } else {
            ui.label(RichText::new("Sorted into folders").color(p.text2));
        }
        if sorted
            && ui
                .add(Button::new("Undo sorting").frame(false))
                .on_hover_text("Puts the copies back where they were, inside Picks.")
                .clicked()
        {
            *act = Some(Act::Unsort);
        }
    });
}

/// "Picks/Birds/Indian Pitta (12)", one a line, for the button's tip.
fn folders_in_words(to_sort: &[(usize, String)]) -> String {
    let mut count: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (_, f) in to_sort {
        *count.entry(f).or_default() += 1;
    }
    let mut lines: Vec<String> = count
        .iter()
        .take(12)
        .map(|(f, n)| format!("Picks/{f} ({n})"))
        .collect();
    if count.len() > 12 {
        lines.push(format!("and {} more", count.len() - 12));
    }
    lines.join("\n")
}

/// The shown photo's moment: its guesses, and another name.
#[allow(clippy::many_single_char_names)] // as in the other windows
fn choice_section(ui: &mut Ui, v: &Viewer, row: &Row, w: &mut NamesWindow, act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    let Some(e) = v.names.of_moment(&row.ids) else {
        ui.label(RichText::new("Not named yet.").color(p.text2));
        another_name(ui, v, w, act);
        return;
    };
    let heading = match (&e.confirmed, e.outcome) {
        (Some(n), _) => n.text(),
        (None, Outcome::Sure) => e.guesses.first().map(|g| g.name.text()).unwrap_or_default(),
        (None, Outcome::Check) if e.guesses.is_empty() => "What is it?".into(),
        (None, Outcome::Check) => "Which one is it?".into(),
        (None, Outcome::Nothing) => "No animal found".into(),
        (None, Outcome::Unreadable) => "Not looked at".into(),
    };
    ui.horizontal(|ui| {
        ui.label(theme::title(heading));
        if e.confirmed.is_some() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link("Take back").clicked() {
                    *act = Some(Act::TakeBack);
                }
            });
        }
    });
    if e.confirmed.is_none() && !e.note.is_empty() {
        ui.label(RichText::new(sentence(&e.note)).small().color(p.text2));
    }
    for (i, g) in e.guesses.iter().enumerate() {
        // The first is always shown; the others only when there is anything to them.
        if i > 0 && g.percent == 0 && !g.yours {
            continue;
        }
        let chosen = e.confirmed.as_ref() == Some(&g.name);
        line(ui, 4.0 * UNIT, |ui| {
            ui.scope(|ui| {
                ui.set_width(3.0 * UNIT);
                keycap(ui, &(i + 1).to_string(), &p);
            });
            let percent = if g.yours {
                "like yours".to_owned()
            } else {
                format!("{} %", g.percent)
            };
            let percent = RichText::new(percent).small().color(p.text2);
            let b = Button::new(g.name.text())
                .right_text(percent)
                .selected(chosen)
                .truncate()
                .min_size(Vec2::new(ui.available_width(), 3.5 * UNIT));
            let r = ui
                .add(b)
                .on_hover_text(RichText::new(&g.name.scientific).italics());
            if r.clicked() {
                *act = Some(Act::Confirm(g.name.clone()));
            }
        });
    }
    another_name(ui, v, w, act);
}

/// "Another name": search the species as you type; anything else can be used as typed.
fn another_name(ui: &mut Ui, v: &Viewer, w: &mut NamesWindow, act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    let field = ui.add(
        egui::TextEdit::singleline(&mut w.typed)
            .hint_text("Another name, or paste an AI's answer…")
            // An AI's answer is longer than a name.
            .char_limit(4000)
            .desired_width(f32::INFINITY),
    );
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Another name"));
    if w.typed.trim().is_empty() {
        return;
    }
    let found: Vec<&Name> = v
        .names
        .list
        .as_ref()
        .map(|l| l.search(&w.typed, 6))
        .unwrap_or_default();
    // Enter takes the first match; a name in no list needs its button, so a half-typed word is
    // never taken by accident.
    if field.lost_focus()
        && ui.input(|i| i.key_pressed(Key::Enter))
        && let Some(n) = found.first()
    {
        *act = Some(Act::Confirm((*n).clone()));
        return;
    }
    // Two species with one English name are told apart by the scientific one.
    let mut seen = BTreeSet::new();
    for n in &found {
        let text = if seen.insert(n.common.as_str()) {
            n.text()
        } else {
            format!("{} ({})", n.common, n.scientific)
        };
        let r = ui
            .add(Button::new(text).frame(false).truncate())
            .on_hover_text(RichText::new(&n.scientific).italics());
        if r.clicked() {
            *act = Some(Act::Confirm((*n).clone()));
        }
    }
    if found.is_empty() {
        pasted(ui, v, w, act);
    }
    if w.typed.trim().chars().count() > 80 {
        return;
    }
    let exact = found
        .iter()
        .any(|n| n.common.eq_ignore_ascii_case(w.typed.trim()));
    if !exact && let Some(own) = Name::typed(&w.typed) {
        let text = RichText::new(format!("Use “{}” as typed", own.common)).color(p.text2);
        if ui.add(Button::new(text).frame(false)).clicked() {
            *act = Some(Act::Confirm(own));
        }
    }
}

/// The species named in an AI's answer pasted into the field.
#[allow(clippy::many_single_char_names)] // as in the other windows
fn pasted(ui: &mut Ui, v: &Viewer, w: &mut NamesWindow, act: &mut Option<Act>) {
    let p = theme::current(ui.ctx());
    if w.mentioned.0 != w.typed {
        let list = v.names.list.as_ref();
        let names = list.map_or_else(Vec::new, |l| l.mentioned(&w.typed));
        w.mentioned = (w.typed.clone(), names.into_iter().cloned().collect());
    }
    for n in &w.mentioned.1 {
        let b = Button::new(n.text())
            .right_text(RichText::new("in the answer").small().color(p.text2))
            .truncate()
            .min_size(Vec2::new(ui.available_width(), 3.5 * UNIT));
        let r = ui
            .add(b)
            .on_hover_text(RichText::new(&n.scientific).italics());
        if r.clicked() {
            *act = Some(Act::Confirm(n.clone()));
        }
    }
    if w.mentioned.1.is_empty() && w.typed.trim().chars().count() > 80 {
        ui.label(
            RichText::new("No species of Imai's lists is named in it. Type the name instead.")
                .small()
                .color(p.text2),
        );
    }
}

/// Help with the moment shown: the AI from Settings, or any AI app by copy and paste.
fn ask_section(
    ui: &mut Ui,
    v: &Viewer,
    row: &Row,
    w: &NamesWindow,
    ai: &crate::ai::AiChoice,
    act: &mut Option<Act>,
) {
    let p = theme::current(ui.ctx());
    if v.names.is_naming() {
        return;
    }
    let small = |text: &str| RichText::new(text).small().color(p.text2);
    if let Some(a) = &v.names.asking {
        ui.horizontal(|ui| {
            ui.spinner();
            let text = match a.who {
                Some(who) if ai.stays_here() => {
                    format!("Asking {who}. On this computer that may take a minute…")
                }
                Some(who) => format!("Asking {who}…"),
                None => "Cutting out the picture…".to_owned(),
            };
            ui.label(small(&if a.is_about(&row.ids) {
                text
            } else {
                format!("{text} (another photo)")
            }));
            if ui.small_button("Cancel").clicked() {
                *act = Some(Act::StopAsking);
            }
        });
        return;
    }
    ui.horizontal(|ui| {
        let sent = if ai.stays_here() {
            format!("{} runs on this computer. Nothing leaves it.", ai.name())
        } else {
            format!(
                "Sends {} a small cut around the animal, the state and country, the month and \
                 Imai's guesses. Not the photo, its name, its GPS or the town. You pay for what \
                 you use.",
                ai.name()
            )
        };
        let b = ui
            .button(format!("Ask {}", ai.name()))
            .on_hover_text(format!("{sent} Choose another AI in Settings."));
        if b.clicked() {
            *act = Some(Act::Ask { copy: false });
        }
        let b = ui.button("Copy for an AI app").on_hover_text(
            "Copies a small cut around the animal, then a question, for you to paste into the \
             Claude, Gemini or ChatGPT app. No key needed. Imai sends nothing itself.",
        );
        if b.clicked() {
            *act = Some(Act::Ask { copy: true });
        }
    });
    if let Some((_, why)) = v.names.ask_problem.as_ref().filter(|q| q.0 == row.ids) {
        ui.horizontal_wrapped(|ui| {
            state_dot(ui, Some(tokens::SUGGEST));
            ui.label(RichText::new(why).small());
            if ui.link(RichText::new("Settings").small()).clicked() {
                *act = Some(Act::Settings);
            }
        });
    }
    if w.words.is_some() {
        ui.label(small("Picture copied. Paste it into your AI app:"));
        ui.horizontal(|ui| {
            for (name, address) in APPS {
                if ui.link(name).on_hover_text(address).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(address));
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(small("Then"));
            if ui.button("Copy the question").clicked() {
                *act = Some(Act::CopyWords);
            }
            ui.label(small("and paste that too."));
        });
        ui.label(small("Copy its answer into “Another name” above."));
    }
}

/// Every moment: a dot (green confirmed, blue sure, amber to check), its name, its photos.
#[allow(clippy::many_single_char_names)] // as in the other windows
fn list_section(
    ui: &mut Ui,
    v: &Viewer,
    rows: &[Row],
    here: Option<usize>,
    w: &mut NamesWindow,
    act: &mut Option<Act>,
) {
    let p = theme::current(ui.ctx());
    let h = 3.5 * UNIT;
    let step = h + ui.spacing().item_spacing.y;
    let most = (ui.ctx().content_rect().height() - 68.0 * UNIT).max(12.0 * UNIT);
    let mut area = egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .min_scrolled_height(most)
        .max_height(most);
    // Moving with the keys keeps the row in view, with one above it.
    if here != w.shown_row
        && let Some(at) = here
    {
        #[allow(clippy::cast_precision_loss)] // a scroll position
        let y = at.saturating_sub(1) as f32 * step;
        area = area.vertical_scroll_offset(y);
        w.shown_row = here;
    }
    area.show_rows(ui, h, rows.len(), |ui, range| {
        for i in range {
            let r = &rows[i];
            let e = v.names.of_moment(&r.ids);
            let (dot, name) = match e {
                None => (None, "Not named yet".to_owned()),
                Some(e) => {
                    let dot = if e.confirmed.is_some() {
                        tokens::PICK
                    } else if e.outcome == Outcome::Sure {
                        p.accent
                    } else {
                        tokens::SUGGEST
                    };
                    let name = match (e.name(), e.guesses.first()) {
                        (Some(n), _) => n.text(),
                        (None, Some(g)) => format!("{}?", g.name.text()),
                        (None, None) if e.outcome == Outcome::Nothing => "No animal found".into(),
                        (None, None) => "What is it?".into(),
                    };
                    (Some(dot), name)
                }
            };
            let file = r
                .frames
                .first()
                .and_then(|&f| v.lib.photos.get(f))
                .map_or("", |ph| ph.name.as_str());
            let photos = if r.frames.len() > 1 {
                format!("{file} + {}", r.frames.len() - 1)
            } else {
                file.to_owned()
            };
            line(ui, h, |ui| {
                state_dot(ui, dot);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(photos).small().color(p.text2));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let current = here == Some(i);
                        let mut b = Button::new(name)
                            .selected(current)
                            .frame_when_inactive(current)
                            .truncate();
                        if current {
                            b = b.fill(p.accent.gamma_multiply(0.25));
                        }
                        if ui.add(b).clicked() {
                            *act = Some(Act::Go(i));
                        }
                    });
                });
            });
        }
    });
}

/// A row of a fixed height, everything centred on it.
fn line(ui: &mut Ui, h: f32, body: impl FnOnce(&mut Ui)) {
    let size = Vec2::new(ui.available_width(), h);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), body);
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// "found only by the focus point" → "Found only by the focus point."
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    let mut out: String = c
        .next()
        .map(|f| f.to_uppercase().collect())
        .unwrap_or_default();
    out.push_str(c.as_str());
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}
