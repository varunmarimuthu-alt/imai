// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Quality scores for every photo, worked out in the background while the user culls, and
//! Autopick: only offered once turned on in Settings, and it never does anything unasked.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Button, DragValue, RichText, Ui, Vec2};
use imai_vision::autopick::{Choice, Rules};
use imai_vision::quality::{self, CHOICES, WEIGHTS};
use imai_vision::taste::{ENOUGH as ENOUGH_TO_LEARN, OF_EACH, Taste};

use super::{AUTOPICK, ImaiApp, UNIT, floating, section, shortcut_text, state_dot};
use crate::notes::assess::{Job, More};
use crate::notes::report::ENOUGH;
use crate::session::thousands;
use crate::settings::Settings;
use crate::theme::{self, Palette, tokens};

/// What Autopick would do (pick, reject, leave; none while scoring), and what it was worked
/// out from.
pub(super) type Plan = (([u64; 5], u64, Rules, bool), Option<(usize, usize, usize)>);

/// Photos decided one after the other are looked at together, at most this often.
const TOGETHER: Duration = Duration::from_secs(30);
/// How long a photo must have been on screen before the background work goes on.
const SETTLED: Duration = Duration::from_millis(500);
/// Field Notes that take longer than this after the last decision do not open by themselves.
const READY_WITHIN: Duration = Duration::from_secs(20);
/// How often scores are saved while they come in.
const SAVE_EVERY: Duration = Duration::from_secs(30);

impl ImaiApp {
    /// Measures what is not scored yet, nearest to the photo shown first; the photo on screen
    /// always goes before.
    pub(super) fn poll_scores(&mut self, ctx: &egui::Context) {
        self.weigh();
        self.models.0.use_graphics_card(self.settings.graphics_card);
        let Some(v) = &mut self.viewer else { return };
        // The Field Notes' own photos go first while its page is open.
        if self.notes_open {
            return;
        }
        if !(self.settings.score || self.autopick_open) {
            v.notes.stop();
            return;
        }
        if !v.ready {
            return;
        }
        v.set_weights(self.weights);
        let root = v.lib.root.clone();
        v.notes.read(&root, &self.store);
        if v.notes.no_finder.is_some()
            || !v.notes.is_ready()
            || v.card_gone
            // The moments are known from the times; how sharp the photos are is not waited for.
            || v.analysis.place(0).is_none()
        {
            return;
        }
        // Culling comes first: nothing is measured while a photo is decoded or the user has just
        // moved on. But the faces of the next photos are part of culling: they wait only for the
        // photo on screen.
        let quiet = v.looked_at_for();
        let hold = if v.faces_wanted_soon() {
            !v.current_screen_ready()
        } else {
            v.busy() > 0 || quiet < SETTLED
        };
        // What Field Notes need besides the scores comes last, so they are ready in the end.
        let wanted = |v: &mut crate::viewer::Viewer| {
            let mut jobs = v.score_jobs();
            let (more, _) = v.notes_jobs();
            // The faces of new picks are among the scores already.
            let missing = |j: &&Job| matches!(j.more, Some((_, More::Room)));
            jobs.extend(more.iter().filter(missing).cloned());
            jobs
        };
        if v.notes.is_running() {
            v.notes.hold(hold);
            if v.notes.wants_telling() {
                let jobs = wanted(v);
                v.notes.tell(jobs);
            }
            // The next look at the order is due whether or not anything happens on screen.
            ctx.request_repaint_after(if hold {
                SETTLED
            } else {
                Duration::from_secs(1)
            });
        } else if self.scored != Some(v.scored_key()) {
            // Every photo is scored: only what Field Notes want of each photo just decided is
            // missing. Loading the models for one at a time takes longer than looking at it.
            let since = self.measured_last.map_or(TOGETHER, |t| t.elapsed());
            let culling = v.decided().1 < v.len();
            if since < TOGETHER && culling && v.scores_complete() {
                ctx.request_repaint_after(TOGETHER.saturating_sub(since));
                self.finished(ctx);
                return;
            }
            if hold {
                ctx.request_repaint_after(SETTLED);
                return;
            }
            self.measured_last = Some(Instant::now());
            self.scored = Some(v.scored_key());
            let jobs = wanted(v);
            let (bytes, mode) = (Arc::clone(&v.card_bytes), v.mode);
            let repaint = super::repaint_fn(ctx);
            v.notes.start(
                jobs,
                self.shown.lessons(),
                &self.models,
                bytes,
                mode,
                true,
                repaint,
            );
        }
        self.finished(ctx);
        let Some(v) = &mut self.viewer else { return };
        if v.notes.is_dirty() && (self.scores_saved.elapsed() > SAVE_EVERY || !v.notes.is_running())
        {
            self.scores_saved = Instant::now();
            v.notes.save(&root, &self.store);
        }
    }

    /// Works out what the parts of the score weigh, when that may have changed.
    pub(super) fn weigh(&mut self) {
        let from = (self.settings.score_learns, self.history.generation());
        if self.weights_from == Some(from) {
            return;
        }
        self.weights_from = Some(from);
        self.weights = if self.settings.score_learns {
            self.history.read(&self.store);
            quality::learn(&self.history.choices()).unwrap_or(WEIGHTS)
        } else {
            WEIGHTS
        };
    }

    /// Once the user has decided every photo, Field Notes open by themselves, once, if they are
    /// ready by then. Later they only say so in the status bar: the user may be going through
    /// the photos again.
    fn finished(&mut self, ctx: &egui::Context) {
        let Some(v) = &mut self.viewer else { return };
        let (_, decided) = v.decided();
        let all = v.len();
        // Otherwise they come after the keepers are saved (`finish`).
        if self.settings.finish_by_itself
            || !self.settings.notes_when_done
            || self.notes_shown
            || decided < all
            || decided < ENOUGH
            || v.autopicked() > 0
        {
            self.done_at = None;
            return;
        }
        let since = *self.done_at.get_or_insert_with(Instant::now);
        if since.elapsed() < SETTLED * 3 {
            ctx.request_repaint_after(SETTLED);
        } else if since.elapsed() > READY_WITHIN {
            // Too late to come up by themselves.
        } else if v.notes_jobs().0.is_empty() && v.scores_complete() && !self.is_page_open() {
            self.open_notes();
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// How far Field Notes are, for the status bar. Nothing before there is something to say.
    pub(super) fn notes_text(&mut self) -> Option<(String, bool)> {
        let v = self.viewer.as_mut().filter(|v| v.ready)?;
        if v.decided().1 < ENOUGH || !v.notes.is_ready() {
            return None;
        }
        let (jobs, all) = v.notes_jobs();
        if jobs.is_empty() {
            return Some(("Field Notes are ready".to_owned(), true));
        }
        (self.settings.score && v.notes.no_finder.is_none()).then(|| {
            let done = thousands(all - jobs.len());
            (format!("Field Notes: {done} of {}", thousands(all)), false)
        })
    }

    /// The Autopick window: what it would do, before it does it.
    pub(super) fn draw_autopick(&mut self, ctx: &egui::Context) {
        if !self.autopick_open || self.show_settings {
            return;
        }
        let taste = self.taste();
        let learned = self.tastes.taste().copied();
        let known = self.tastes.known();
        let mut mine = self.settings.autopick_mine;
        let Some(v) = &self.viewer else {
            self.autopick_open = false;
            return;
        };
        let p = theme::current(ctx);
        let icon = self.icons.pick.clone();
        let mut rules = self.settings.autopick_rules.sane();
        let mut go = false;
        // Worked out again only when something changed, not in every frame.
        let key = (v.scored_key(), self.tastes.generation, rules, mine);
        if self.autopick_plan.is_none_or(|(k, _)| k != key) {
            let counts = v.scores_complete().then(|| {
                let plan = v.autopick_plan(rules, taste.as_ref());
                let n = |c: Choice| plan.iter().filter(|x| **x == c).count();
                (n(Choice::Pick), n(Choice::Reject), n(Choice::Leave))
            });
            self.autopick_plan = Some((key, counts));
        }
        let plan = self.autopick_plan.and_then(|p| p.1);
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Autopick", &icon, anchor, |ui| {
            ui.set_width(52.0 * UNIT);
            if let Some(why) = &v.notes.no_finder {
                ui.label(format!("Autopick needs to find the animal first. {why}"));
                return;
            }
            if learned.is_some_and(|t| t.is_ready()) {
                ui.checkbox(&mut mine, "Pick as I do");
            }
            ui.label(
                RichText::new(what_it_knows(learned.as_ref(), known))
                    .small()
                    .color(p.text2),
            );
            if taste.is_none() {
                choices(ui, &mut rules);
            }
            ui.add_space(UNIT);
            let Some((picks, rejects, left)) = plan else {
                let (done, all) = v.scored();
                #[allow(clippy::cast_precision_loss)] // a bar
                let part = done as f32 / all.max(1) as f32;
                let text = format!("Scored {} of {}", thousands(done), thousands(all));
                ui.add(egui::ProgressBar::new(part).text(text));
                if v.card_gone {
                    ui.label("The card is not there: scoring goes on when it is back.");
                }
                return;
            };
            let decided = v.decided().1;
            for (n, ink, words) in [
                (picks, tokens::PICK, "will be picked"),
                (rejects, tokens::REJECT, "will be rejected"),
                (
                    left.saturating_sub(decided),
                    tokens::SUGGEST,
                    "are left for you: not sure, not judged, or in a moment you began",
                ),
                (
                    decided,
                    p.text2,
                    "are already decided, and stay as they are",
                ),
            ] {
                ui.horizontal(|ui| {
                    state_dot(ui, Some(ink));
                    ui.label(format!("{} {words}", thousands(n)));
                });
            }
            ui.add_space(UNIT / 2.0);
            ui.label(
                RichText::new(
                    "Imai sees sharpness, light, framing and size, not pose, behaviour or a rare \
                     bird. Look through the result: these photos are marked Auto, and Ctrl+Z \
                     takes all of it back. Nothing on the card changes.",
                )
                .small()
                .color(p.text2),
            );
            ui.add_space(UNIT);
            let b = Button::new(RichText::new("Pick and reject").color(theme::on_accent(&p)))
                .fill(p.accent);
            go = ui.add_enabled(picks + rejects > 0, b).clicked();
        });
        self.settings.autopick_rules = rules;
        self.settings.autopick_mine = mine;
        if go {
            self.autopick();
        }
        if !open {
            self.autopick_open = false;
        }
    }

    /// Picks and rejects by the rules in Settings, once every photo is scored.
    pub fn autopick(&mut self) {
        let rules = self.settings.autopick_rules;
        let taste = self.taste();
        let Some(v) = &mut self.viewer else { return };
        if !self.settings.autopick || !v.scores_complete() {
            return;
        }
        let (picked, rejected) = v.autopick(rules, taste.as_ref());
        tracing::info!(
            op = "autopick",
            picked,
            rejected,
            learned = taste.is_some(),
            "done"
        );
        v.note = Some(format!(
            "Autopick: {} picked, {} rejected (Ctrl+Z undoes it)",
            thousands(picked),
            thousands(rejected)
        ));
        self.autopick_open = false;
    }

    /// Opens the Autopick window, if it is turned on.
    pub fn open_autopick(&mut self) {
        self.autopick_open = self.settings.autopick && self.viewer.is_some();
    }
}

/// How far learning from the user's decisions is, in words.
pub(super) fn what_it_knows(taste: Option<&Taste>, (kept, all): (usize, usize)) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 100
    let percent = |v: f32| (v * 100.0).round() as u32;
    match taste {
        Some(t) if t.is_ready() => format!(
            "Learned from {} of your picks and rejects. Tested on decisions it had not seen, it \
             would have made {} % of them itself, {} % of those the way you did. The rest it \
             leaves to you.",
            thousands(t.from),
            percent(t.covers),
            percent(t.right)
        ),
        Some(t) => format!(
            "Learning from you: {} picks and rejects so far, but it cannot tell yet what you \
             keep. Until then it goes by the score.",
            thousands(t.from)
        ),
        None => format!(
            "Learning from you: {} decisions so far. It needs {ENOUGH_TO_LEARN}, with at least \
             {OF_EACH} picks ({kept}) and {OF_EACH} rejects ({}).",
            thousands(all),
            all - kept
        ),
    }
}

fn choices(ui: &mut Ui, rules: &mut Rules) {
    ui.horizontal(|ui| {
        // As high as the boxes, so the first words stand level with the rest.
        ui.set_min_height(4.0 * UNIT);
        ui.label("Pick up to");
        ui.add(DragValue::new(&mut rules.keep).range(Rules::KEEP.0..=Rules::KEEP.1));
        ui.label("of each moment, with a score of at least");
        ui.add(DragValue::new(&mut rules.least).range(Rules::LEAST.0..=Rules::LEAST.1));
    });
}

/// Scoring and Autopick in Settings.
pub(super) fn settings(ui: &mut Ui, p: &Palette, s: &mut Settings) {
    section(ui, p, "Quality score and Autopick");
    ui.checkbox(
        &mut s.score,
        "Score photos in the background, and compare a burst's focus on the animal",
    );
    ui.label(
        RichText::new(
            "Out of 100: sharpness 60, light 20, framing 10, size 10. ISO is not counted.",
        )
        .small()
        .color(p.text2),
    );
    ui.checkbox(
        &mut s.score_learns,
        format!("Let the weights follow my own picks (after {CHOICES} bursts)"),
    );
    ui.checkbox(
        &mut s.graphics_card,
        "Find animals on the graphics card where it can (from the next folder on)",
    );
    ui.checkbox(
        &mut s.notes_when_done,
        "Show Field Notes when culling is done",
    );
    ui.checkbox(
        &mut s.autopick,
        "Offer Autopick: Imai picks and rejects for you when you ask it to",
    );
    if s.autopick {
        choices(ui, &mut s.autopick_rules);
        let key = shortcut_text(ui.ctx(), &AUTOPICK);
        ui.label(
            RichText::new(format!(
                "File → Autopick ({key}). It shows what it would do first, leaves your own \
                 decisions alone and can be undone."
            ))
            .small()
            .color(p.text2),
        );
    }
}
