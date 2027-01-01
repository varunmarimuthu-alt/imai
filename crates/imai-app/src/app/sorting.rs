// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sorting the keepers into species folders, step by step: where they were taken, the names Imai
//! is sure of, those the user or an AI names, then each species looked over. It follows a cull
//! ([`super::finish`]) or stands by itself, for a folder that is only to be sorted. Where it
//! stands is worked out from the names each time, so it can be left at any step, closed with
//! Imai or stopped by anything, and goes on from there.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use egui::{Key, Modifiers, RichText, Ui};
use imai_id::locality::Locality;

use super::finish::Step;
use super::widgets::{dialog, go_button};
use super::{ImaiApp, UNIT, state_dot};
use crate::session::thousands;
use crate::theme::{self, tokens};
use crate::viewer::Viewer;

/// How far sorting the keepers is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sorting {
    /// Nothing was named yet.
    NotBegun,
    /// So many moments of so many are named.
    Naming(usize, usize),
    /// So many moments wait for the user to say what is in them.
    ToName(usize),
    /// Every keeper has a name; so many species are not looked over yet.
    ToReview(usize),
    /// Everything is named and looked over.
    Done,
}

/// The place typed is looked up once the user pauses.
const PAUSE: Duration = Duration::from_millis(250);

/// So many other places are offered below the one understood.
const OTHERS: usize = 4;

type Lists = Arc<OnceLock<Option<Locality>>>;

/// What a place typed turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// This place, in words, and others it may be.
    Place(String, Vec<String>),
    /// None that Imai knows, but perhaps one of these.
    Unknown(Vec<String>),
    /// There are no lists to look in.
    NoLists,
}

/// What was looked up, and what it is.
type Found = (String, Answer);

/// Which place the typed text means.
#[derive(Default)]
pub(super) struct PlaceLook {
    lists: Lists,
    typed: String,
    since: Option<Instant>,
    rx: Option<Receiver<Found>>,
    found: Option<Found>,
}

impl PlaceLook {
    /// Looks the text up on a worker, once the user has stopped typing.
    fn follow(&mut self, ctx: &egui::Context, text: &str, models: &crate::naming::ModelsFrom) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(f) => {
                    self.found = Some(f);
                    self.rx = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.rx = None,
            }
        }
        if self.typed != text {
            text.clone_into(&mut self.typed);
            self.since = Some(Instant::now());
        }
        let text = text.trim().to_owned();
        let known = self.found.as_ref().is_some_and(|f| f.0 == text);
        if text.is_empty() || known || self.rx.is_some() {
            return;
        }
        let waited = self.since.map_or(PAUSE, |t| t.elapsed());
        if waited < PAUSE {
            ctx.request_repaint_after(PAUSE.saturating_sub(waited));
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (lists, models) = (Arc::clone(&self.lists), Arc::clone(&models.0));
        let repaint = super::repaint_fn(ctx);
        let spawned = std::thread::Builder::new()
            .name("imai-place".into())
            .spawn(move || {
                let known = lists.get_or_init(|| models.places().ok());
                let known = known.as_ref().filter(|l| l.has_gazetteer());
                let found = known.map_or(Answer::NoLists, |l| {
                    let one = l.place(None, Some(&text));
                    let others = l.others(&text, one.as_ref(), OTHERS);
                    let others = others.iter().map(|p| l.in_words(p)).collect();
                    match one {
                        Some(p) => Answer::Place(l.in_words(&p), others),
                        None => Answer::Unknown(others),
                    }
                });
                let _ = tx.send((text, found));
                repaint();
            });
        if spawned.is_ok() {
            self.rx = Some(rx);
        }
    }

    /// The answer for `text`: `None` while it is looked up.
    fn answer(&self, text: &str) -> Option<&Answer> {
        let found = self.found.as_ref().filter(|f| f.0 == text.trim());
        found.map(|f| &f.1)
    }
}

/// A folder chosen only to be sorted.
#[derive(Default)]
pub(super) struct ToSort {
    /// Whose keepers it holds is being looked up.
    looking: Option<(PathBuf, Receiver<Option<crate::storage::Shoot>>)>,
    /// The folder being opened is to be sorted once it is read.
    pub(super) opening: bool,
}

impl ImaiApp {
    /// How far sorting is; `None` without keepers.
    pub fn sorting(&mut self) -> Option<Sorting> {
        let v = self.viewer.as_mut().filter(|v| v.ready)?;
        if let Some((done, total, _)) = v.names.progress() {
            return Some(Sorting::Naming(done, total));
        }
        let rows = v.name_rows();
        if rows.is_empty() {
            return None;
        }
        let known = rows.iter().any(|r| v.names.of_moment(&r.ids).is_some());
        let left = v.unnamed_rows().len();
        Some(match left {
            _ if !known => Sorting::NotBegun,
            0 => match v.kinds().iter().filter(|k| !k.is_done()).count() {
                0 => Sorting::Done,
                n => Sorting::ToReview(n),
            },
            n => Sorting::ToName(n),
        })
    }

    /// Begins to sort, or shows where it was left and what comes next.
    pub fn go_on_sorting(&mut self, ctx: &egui::Context) {
        let Some(s) = self.sorting() else { return };
        self.finish.asked = true;
        self.clear_the_way();
        let new = self.viewer.as_mut().map_or(0, |v| v.new_picks().len());
        if new > 0 && !matches!(s, Sorting::Naming(..)) {
            self.sort_new_picks(new);
            return;
        }
        // Closed in the middle of naming, or picked since: Imai has not looked at all of them, so
        // it goes on with those before it asks the user.
        let to_look = self.viewer.as_mut().is_some_and(Viewer::has_unlooked);
        if matches!(s, Sorting::ToName(_)) && to_look {
            self.begin_sorting(ctx);
            return;
        }
        self.finish.step = Some(match s {
            Sorting::NotBegun => Step::Ask,
            Sorting::Naming(..) => {
                self.open_names(ctx);
                Step::Naming
            }
            _ => Step::Sorted,
        });
    }

    /// The shoot was sorted, and more was picked since: those are saved, named, and put with the others of their species or into a folder of their own. The
    /// place is known, so nothing is asked.
    fn sort_new_picks(&mut self, new: usize) {
        tracing::info!(
            op = "sort_new",
            photos = new,
            "picked since the shoot was sorted"
        );
        self.finish.then_name = true;
        self.finish.save_first = false;
        self.begin_finish();
    }

    /// File → Sort the keepers: goes on, or begins with keepers that may not be saved yet.
    pub fn sort_keepers(&mut self, ctx: &egui::Context) {
        if self.sorting().is_none() {
            if let Some(v) = &mut self.viewer {
                v.note = Some("Keep some photos first (P), then sort them".to_owned());
            }
            return;
        }
        if self.finish.step.is_none() {
            // Asked for before the end of the cull.
            self.finish.save_first = true;
        }
        self.go_on_sorting(ctx);
    }

    /// Nothing else is in front of the sorting.
    fn clear_the_way(&mut self) {
        self.finish.away = false;
        self.finish.again = false;
        self.notes_open = false;
        self.show_settings = false;
        self.names_window = None;
        self.scorecard = None;
        self.progress_open = false;
        self.autopick_open = false;
    }

    /// Sorts a folder that may never have been culled: a shoot, any folder of photos, or the
    /// folder Imai put a shoot's keepers in.
    pub fn sort_folder(&mut self, dir: PathBuf) {
        self.to_sort.looking = Some((dir.clone(), self.store.shoot_of(dir, self.is_card)));
    }

    /// Moves a folder chosen for sorting along until it is open.
    pub(super) fn poll_to_sort(&mut self, ctx: &egui::Context) {
        if let Some((dir, rx)) = &self.to_sort.looking {
            let shoot = match rx.try_recv() {
                Ok(s) => s,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            let (dir, card) = shoot.unwrap_or_else(|| (dir.clone(), false));
            self.to_sort.looking = None;
            let open = self.viewer.as_ref().is_some_and(|v| v.lib.root == dir);
            if !open {
                if card {
                    // Culled from it before, so the warning was read then.
                    self.open_from_card(dir);
                } else {
                    self.open_path(dir);
                }
                // Refused while a save runs.
                if !self.is_opening() {
                    return;
                }
            }
            self.to_sort.opening = true;
        }
        if !self.to_sort.opening || self.is_opening() {
            return;
        }
        let Some(v) = &mut self.viewer else {
            self.to_sort.opening = false;
            return;
        };
        if !v.ready || v.cull.is_attaching() {
            return;
        }
        self.to_sort.opening = false;
        if v.is_empty() {
            return;
        }
        let (kept, decided) = v.decided();
        // Not a cull: nothing comes up by itself at its end.
        self.finish.ran = true;
        if decided == 0 {
            self.clear_the_way();
            self.finish.whole_folder = true;
            self.finish.asked = true;
            self.finish.step = Some(Step::Ask);
        } else if kept == 0 {
            v.note = Some("No keeper to sort: every photo decided so far is rejected".to_owned());
        } else {
            self.finish.save_first = true;
            self.go_on_sorting(ctx);
        }
    }

    /// The place is told: the keepers are saved if they were not, then named.
    fn begin_sorting(&mut self, ctx: &egui::Context) {
        if self.finish.whole_folder {
            if let Some(v) = &mut self.viewer {
                let n = v.keep_everything();
                tracing::info!(op = "sort_folder", photos = n, "every photo is a keeper");
            }
            self.finish.whole_folder = false;
            self.finish.save_first = true;
        }
        if std::mem::take(&mut self.finish.save_first) {
            self.finish.then_name = true;
            self.begin_finish();
            return;
        }
        self.name_keepers(ctx);
    }

    /// Names what has no name yet, in sight.
    pub(super) fn name_keepers(&mut self, ctx: &egui::Context) {
        self.finish.then_name = false;
        let again = std::mem::take(&mut self.finish.again);
        self.open_names(ctx);
        self.name_picks(ctx, again);
        self.finish.step = Some(Step::Naming);
    }

    /// To the first moment without a name.
    fn name_the_rest(&mut self, ctx: &egui::Context) {
        self.open_names(ctx);
        if let Some(v) = &mut self.viewer
            && let Some(&row) = v.unnamed_rows().first()
        {
            v.go_to_name_row(row);
        }
        self.finish.step = Some(Step::Checking);
    }

    /// Puts copies whose name changed into their folders, then shows how things stand. A look
    /// at what the user named, to learn from it, begins too.
    pub(super) fn file_and_tell(&mut self, ctx: &egui::Context) {
        let learn = self.settings.learn;
        let Some(v) = &mut self.viewer else { return };
        if learn {
            let tasks = v.unlearned();
            v.names
                .learn_looks(&self.models, tasks, super::repaint_fn(ctx));
        }
        self.finish.step = Some(if v.sort_named() {
            Step::Sorting
        } else {
            Step::Sorted
        });
    }

    /// The page in the middle of the window for the step sorting is at, if it has one.
    pub(super) fn draw_sorting(&mut self, ctx: &egui::Context) {
        if self.is_page_open() {
            return;
        }
        match self.finish.step {
            Some(Step::Ask) => return self.draw_where(ctx),
            Some(Step::Sorted) => self.draw_hub(ctx),
            _ => {}
        }
        // The lists of places are large: only kept while one is asked for.
        if !self.place_look.typed.is_empty() {
            self.place_look = PlaceLook::default();
        }
    }

    /// Where were they taken? Then sorting begins.
    fn draw_where(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let icon = self.icons.names.clone();
        let saved = self.finish.saved.clone();
        let mut place = self.settings.naming_place.clone();
        self.place_look.follow(ctx, &place, &self.models);
        let all = self.finish.whole_folder;
        let n = self
            .viewer
            .as_ref()
            .map_or(0, crate::viewer::Viewer::shown_photos);
        let (mut sort, mut stop) = (false, false);
        let title = if all {
            "Sort this folder"
        } else {
            "Sort the keepers?"
        };
        let look = &self.place_look;
        let open = dialog(ctx, title, &icon, |ui| {
            if all {
                ui.label(format!(
                    "{} photo{}. They are copied to your keepers folder and sorted there; the \
                     folder itself stays as it is.",
                    thousands(n),
                    if n == 1 { "" } else { "s" }
                ));
                ui.add_space(UNIT);
            } else if let Some(s) = saved {
                ui.label(s);
                ui.add_space(UNIT);
            }
            ui.label(
                RichText::new(
                    "Imai names the birds and animals and puts the saved copies into species \
                     folders. You name those it is not sure of, then look each species over. Your \
                     originals stay as they are.",
                )
                .color(p.text2),
            );
            ui.add_space(2.0 * UNIT);
            let label = ui.label(RichText::new("Where were they taken?").strong());
            ui.add(
                egui::TextEdit::singleline(&mut place)
                    .hint_text("A park, town, state or country")
                    .char_limit(80)
                    .desired_width(56.0 * UNIT),
            )
            .labelled_by(label.id);
            if let Some(other) = place_found(ui, look, &place) {
                place = other;
            }
            ui.add_space(2.0 * UNIT);
            ui.horizontal(|ui| {
                sort = ui.add(go_button(&p, "Start sorting")).clicked();
                stop = ui
                    .button(if all { "Cancel" } else { "Stop here" })
                    .clicked();
            });
            let typing = ui.ctx().egui_wants_keyboard_input();
            sort |= !typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        });
        place
            .trim_start()
            .clone_into(&mut self.settings.naming_place);
        if sort {
            self.finish.asked = true;
            self.begin_sorting(ctx);
        } else if stop || !open {
            self.stop_here();
        }
    }

    /// How things stand and the next step: the rest of the names, then the species.
    #[allow(clippy::too_many_lines)] // one page, top to bottom
    fn draw_hub(&mut self, ctx: &egui::Context) {
        let Some(s) = self.sorting() else {
            self.finish.step = None;
            return;
        };
        let Some(v) = &mut self.viewer else { return };
        let p = theme::current(ctx);
        let icon = self.icons.names.clone();
        let keepers: usize = v.name_rows().iter().map(|r| r.frames.len()).sum();
        let kinds = v.kinds();
        let folders = v.three_folders();
        let new = v.new_in_words();
        let named: usize = kinds.iter().map(|k| k.frames.len()).sum();
        let problem = v.names.problem.clone();
        let out = v.cull.output().is_some();
        let filed = out && v.to_sort().is_empty();
        let mut act = None;
        let title = if s == Sorting::Done {
            "Sorted"
        } else {
            "Sorting"
        };
        let open = dialog(ctx, title, &icon, |ui| {
            let step = |ui: &mut Ui, done: bool, text: String| {
                ui.horizontal(|ui| {
                    state_dot(ui, Some(if done { tokens::PICK } else { tokens::SUGGEST }));
                    ui.label(text);
                });
            };
            step(
                ui,
                named == keepers,
                format!(
                    "{} of {} keepers are named{}.",
                    thousands(named),
                    thousands(keepers),
                    if filed { " and in their folder" } else { "" }
                ),
            );
            for f in &folders {
                ui.horizontal(|ui| {
                    ui.add_space(3.0 * UNIT);
                    ui.label(RichText::new(format!("{}: {}", f.name, f.text())).color(p.text2));
                });
            }
            if let Some(words) = &new {
                ui.horizontal(|ui| {
                    ui.add_space(3.0 * UNIT);
                    ui.label(RichText::new(words).color(p.accent));
                });
            }
            let left = kinds.iter().filter(|k| !k.is_done()).count();
            step(
                ui,
                left == 0 && !kinds.is_empty(),
                format!(
                    "{} of {} species looked over.",
                    thousands(kinds.len() - left),
                    thousands(kinds.len())
                ),
            );
            if let Some(why) = &problem {
                ui.add_space(UNIT / 2.0);
                ui.label(RichText::new(why).small().color(p.text2));
            }
            ui.add_space(2.0 * UNIT);
            let big = |text: String| go_button(&p, &text).min_size(egui::vec2(0.0, 5.0 * UNIT));
            if !out {
                small(
                    ui,
                    "The keepers folder is not there now. The names are kept; the copies are \
                     sorted when it is back.",
                );
                ui.add_space(UNIT);
            }
            match s {
                Sorting::NotBegun | Sorting::Naming(..) => {
                    if ui.add(big("Try again".into())).clicked() {
                        act = Some(Next::Place);
                    }
                }
                Sorting::ToName(n) => {
                    let text = match n {
                        1 => "Name the last one".to_owned(),
                        n => format!("Name the {} left", thousands(n)),
                    };
                    if ui.add(big(text)).clicked() {
                        act = Some(Next::Name);
                    }
                    small(ui, "Yourself, or with the AI chosen in Settings.");
                    ui.add_space(UNIT);
                    if left > 0 {
                        if ui.button("Look over the species first").clicked() {
                            act = Some(Next::Review);
                        }
                    } else if !kinds.is_empty()
                        && ui.button("Look over the species again").clicked()
                    {
                        act = Some(Next::Review);
                    }
                }
                Sorting::ToReview(_) => {
                    if ui.add(big("Look over each species".into())).clicked() {
                        act = Some(Next::Review);
                    }
                    small(
                        ui,
                        "All photos of a species beside each other. Click a wrong one to give it \
                         its right name; Imai learns from it.",
                    );
                    ui.add_space(UNIT);
                    if ui.button("Accept all as they are").clicked() {
                        act = Some(Next::Accept);
                    }
                }
                Sorting::Done => {
                    if out && ui.add(big("Show the folder".into())).clicked() {
                        act = Some(Next::Folder);
                    }
                    ui.add_space(UNIT);
                    if ui.button("Look over the species again").clicked() {
                        act = Some(Next::Review);
                    }
                }
            }
            ui.add_space(2.0 * UNIT);
            ui.horizontal(|ui| {
                let done = s == Sorting::Done;
                let words = if done { "Finish" } else { "Go on later" };
                if ui.button(words).clicked() {
                    act = Some(Next::Later);
                }
                if matches!(s, Sorting::ToName(_))
                    && ui
                        .button("Change the place and name them again")
                        .on_hover_text("Names you gave stay.")
                        .clicked()
                {
                    act = Some(Next::Place);
                }
            });
        });
        match act {
            Some(Next::Name) => self.name_the_rest(ctx),
            Some(Next::Review) => self.open_review(),
            Some(Next::Accept) => {
                if let Some(v) = &mut self.viewer {
                    for k in kinds.iter() {
                        v.accept_kind(k);
                    }
                }
                self.file_and_tell(ctx);
            }
            Some(Next::Folder) => self.show_output(),
            Some(Next::Place) => {
                self.finish.again = true;
                self.finish.step = Some(Step::Ask);
            }
            Some(Next::Later) => self.finish.step = None,
            None if !open => self.finish.step = None,
            None => {}
        }
        if self.finish.step.is_none()
            && s != Sorting::Done
            && let Some(v) = &mut self.viewer
        {
            v.note = Some("Go on with File → Sort the keepers, or below".to_owned());
        }
    }
}

enum Next {
    Name,
    Review,
    Accept,
    Folder,
    Place,
    Later,
}

fn small(ui: &mut Ui, text: &str) {
    let p = theme::current(ui.ctx());
    ui.label(RichText::new(text).small().color(p.text2));
}

/// Under the place typed: which one is meant, or how to say it better, and others it may be.
/// Returns another one if it was clicked.
fn place_found(ui: &mut Ui, look: &PlaceLook, typed: &str) -> Option<String> {
    if typed.trim().is_empty() {
        small(
            ui,
            "Photos with GPS need none. Without a place Imai cannot tell which species live there, \
             and is wrong more often.",
        );
        return None;
    }
    let (colour, words, others) = match look.answer(typed) {
        Some(Answer::Place(place, others)) => (tokens::PICK, place.as_str(), others),
        Some(Answer::Unknown(others)) => (
            tokens::SUGGEST,
            "Not found. Add the state or country: “my lake, Gujarat, India”.",
            others,
        ),
        Some(Answer::NoLists) | None => {
            small(ui, " ");
            return None;
        }
    };
    ui.horizontal_wrapped(|ui| {
        state_dot(ui, Some(colour));
        ui.label(RichText::new(words).small());
    });
    if others.is_empty() {
        return None;
    }
    let mut chosen = None;
    ui.horizontal_wrapped(|ui| {
        small(ui, "Or did you mean");
        for o in others {
            if ui.small_button(o).clicked() {
                chosen = Some(o.clone());
            }
        }
    });
    chosen
}
