// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Quality scores for every photo, worked out in the background while the user culls, and
//! Autopick: only offered once turned on in Settings, and it never does anything unasked.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Button, DragValue, RichText, Ui, Vec2};
use imai_vision::autopick::{Choice, Rules};

use super::{AUTOPICK, ImaiApp, UNIT, floating, section, shortcut_text, state_dot};
use crate::session::thousands;
use crate::settings::Settings;
use crate::theme::{self, Palette, tokens};

/// What Autopick would do (pick, reject, leave; none while scoring), and what it was worked
/// out from.
pub(super) type Plan = (([u64; 4], u64, Rules), Option<(usize, usize, usize)>);

/// How often scores are saved while they come in.
const SAVE_EVERY: Duration = Duration::from_secs(30);

impl ImaiApp {
    /// Measures what is not scored yet, nearest to the photo shown first; the photo on screen
    /// always goes before.
    pub(super) fn poll_scores(&mut self, ctx: &egui::Context) {
        let Some(v) = &mut self.viewer else { return };
        // The coach's own photos go first while its page is open.
        if self.coach_open {
            return;
        }
        if !(self.settings.score || self.autopick_open) {
            v.coach.stop();
            return;
        }
        if !v.ready {
            return;
        }
        let root = v.lib.root.clone();
        v.coach.read(&root, &self.store);
        if v.coach.no_finder.is_some()
            || !v.coach.is_ready()
            || v.card_gone
            || !v.analysis.complete()
        {
            return;
        }
        if v.coach.is_running() {
            let busy = v.busy() > 0;
            v.coach.hold(busy);
            if v.coach.wants_telling() {
                let jobs = v.score_jobs();
                v.coach.tell(jobs);
            }
            // The next look at the order is due whether or not anything happens on screen.
            ctx.request_repaint_after(Duration::from_secs(1));
        } else if self.scored != Some(v.scored_key()) {
            self.scored = Some(v.scored_key());
            let jobs = v.score_jobs();
            let (bytes, mode) = (Arc::clone(&v.card_bytes), v.mode);
            let repaint = super::repaint_fn(ctx);
            v.coach
                .start(jobs, &self.models, bytes, mode, true, repaint);
        }
        if v.coach.is_dirty() && (self.scores_saved.elapsed() > SAVE_EVERY || !v.coach.is_running())
        {
            self.scores_saved = Instant::now();
            v.coach.save(&root, &self.store);
        }
    }

    /// The Autopick window: what it would do, before it does it.
    pub(super) fn draw_autopick(&mut self, ctx: &egui::Context) {
        if !self.autopick_open {
            return;
        }
        let Some(v) = &self.viewer else {
            self.autopick_open = false;
            return;
        };
        let p = theme::current(ctx);
        let icon = self.icons.pick.clone();
        let mut rules = self.settings.autopick_rules.sane();
        let mut go = false;
        // Worked out again only when something changed, not in every frame.
        let key = (v.scored_key(), v.cull.generation, rules);
        if self.autopick_plan.is_none_or(|(k, _)| k != key) {
            let counts = v.scores_complete().then(|| {
                let plan = v.autopick_plan(rules);
                let n = |c: Choice| plan.iter().filter(|x| **x == c).count();
                (n(Choice::Pick), n(Choice::Reject), n(Choice::Leave))
            });
            self.autopick_plan = Some((key, counts));
        }
        let plan = self.autopick_plan.and_then(|p| p.1);
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Autopick", &icon, anchor, |ui| {
            ui.set_width(52.0 * UNIT);
            if let Some(why) = &v.coach.no_finder {
                ui.label(format!("Autopick needs to find the animal first. {why}"));
                return;
            }
            choices(ui, &mut rules);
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
                    "are left for you: no good frame, not judged, or in a moment you began",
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
        let Some(v) = &mut self.viewer else { return };
        if !self.settings.autopick || !v.scores_complete() {
            return;
        }
        let (picked, rejected) = v.autopick(rules);
        tracing::info!(op = "autopick", picked, rejected, "done");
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
