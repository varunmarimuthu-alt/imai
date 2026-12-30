// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The end of a cull, without the user having to ask for each step: the keepers are saved, Field
//! Notes say how it went, and then one question: sort the keepers into species folders, or stop
//! here. It starts by itself once every photo is decided, or with Save keepers (Ctrl+S).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::RichText;

use super::widgets::{dialog, go_button};
use super::{ImaiApp, UNIT};
use crate::picker::Purpose;
use crate::session::{Summary, captured, thousands};
use crate::theme;

/// The last decision must have stood this long: it may be taken back.
const STANDS: Duration = Duration::from_millis(1500);

/// Where the end of the cull is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Waiting for the output folder.
    Output,
    /// Keepers are being saved.
    Saving,
    /// Field Notes are shown.
    Notes,
    /// Sort into species folders, or stop here?
    Ask,
    /// The keepers are being named.
    Naming,
    /// The copies are being moved into their species folders.
    Sorting,
    /// Sorted; the user may be going through the names Imai was not sure of.
    Checking,
}

/// How far sorting the keepers is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sorting {
    /// Nothing was named yet.
    NotBegun,
    /// So many moments of so many are named.
    Naming(usize, usize),
    /// So many moments wait for the user to say what is in them.
    ToName(usize),
    /// Every pick has a name.
    Named,
}

/// What the app remembers about the end of the cull of the open folder.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // each is a fact of its own
pub(super) struct Finish {
    pub(super) step: Option<Step>,
    /// Something was undecided since the folder was opened: only then can culling end.
    was_open: bool,
    /// Every photo has been decided and this has run.
    pub(super) ran: bool,
    /// Sorting was offered.
    asked: bool,
    /// No output folder could be had at the end: it goes on once there is one.
    stuck: bool,
    since: Option<Instant>,
    /// "42 files copied and verified to …", once saved.
    pub(super) saved: Option<String>,
    /// The user went from Field Notes to a photo: the question waits until they are back.
    pub(super) away: bool,
}

impl ImaiApp {
    /// Where the end of the cull is, if it has begun.
    pub fn finish_step(&self) -> Option<Step> {
        self.finish.step
    }

    /// Saves the keepers, then the rest.
    pub(super) fn begin_finish(&mut self) {
        self.finish.step = Some(Step::Output);
        self.finish.saved = None;
        self.finish.away = false;
        let Some(v) = &mut self.viewer else { return };
        if v.cull.is_attaching() {
            return;
        }
        if v.cull.output().is_none() {
            self.output_wanted();
            return;
        }
        let (all, card) = (v.all_photos(), v.removable);
        tracing::info!(op = "save_keepers", "saving at the end of the cull");
        v.cull.save_all(&all, card);
        self.finish.step = Some(Step::Saving);
    }

    /// A folder for the keepers of this shoot: a new one in the keepers folder, or, before there
    /// is one, the question where that is.
    pub(super) fn output_wanted(&mut self) {
        let Some(home) = self.settings.keepers_home.clone().map(PathBuf::from) else {
            self.choose(Purpose::Home);
            return;
        };
        let repaint = self.repaint.clone();
        let Some(v) = &mut self.viewer else { return };
        let root = v.lib.root.clone();
        let day = v.lib.photos.iter().filter_map(captured).min();
        let shoot = root.file_name().map(|n| allowed(&n.to_string_lossy()));
        let name = [day.as_deref().and_then(|d| d.get(..10)), shoot.as_deref()]
            .into_iter()
            .flatten()
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let name = if name.is_empty() {
            "Shoot".into()
        } else {
            name
        };
        if let Err(e) = v.cull.attach_new(&root, &home, &name, repaint) {
            self.status = e;
        }
    }

    /// Remembers where each shoot's keepers go from now on, and opens this shoot's folder.
    pub fn set_keepers_home(&mut self, dir: &std::path::Path) {
        self.settings.keepers_home = Some(dir.to_string_lossy().into_owned());
        if self
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_none())
        {
            self.output_wanted();
        }
    }

    /// Starts the end of the cull when every photo is decided, and moves it along.
    pub(super) fn poll_finish(&mut self, ctx: &egui::Context) {
        self.watch_for_the_end(ctx);
        let page = self.is_page_open() || self.search.open;
        let asking = self.picker.is_some();
        let Some(step) = self.finish.step else { return };
        let Some(v) = &mut self.viewer else {
            self.finish.step = None;
            return;
        };
        match step {
            Step::Output => {
                if v.cull.is_attaching() || asking {
                    return;
                }
                if v.cull.output().is_none() {
                    // Not chosen, or not there: the banner says that the marks are kept.
                    self.finish.step = None;
                    self.finish.ran = false;
                    self.finish.stuck = true;
                    if self.wants_notes() {
                        self.open_notes();
                        self.notes_shown = true;
                    }
                    return;
                }
                self.finish.stuck = false;
                self.begin_finish();
            }
            Step::Saving if v.cull.output().is_none() => {
                // The writer ended: the banner says so.
                self.finish.step = None;
                self.finish.ran = false;
                self.finish.stuck = true;
            }
            Step::Saving => {
                // One that went wrong is shown; closing it goes on.
                let clean = |s: &Summary| {
                    !s.stopped && !s.sorted && s.failed.is_empty() && s.left.is_empty()
                };
                if self.summary.as_ref().is_some_and(clean)
                    && (self.wants_notes() || self.wants_sorting())
                {
                    self.after_saving();
                }
            }
            Step::Notes => {
                if self.finish.away {
                    self.finish.away = !self.notes_open;
                } else if !page {
                    self.finish.step = self.wants_sorting().then_some(Step::Ask);
                }
            }
            Step::Naming => {
                if !v.names.is_running() {
                    let going = v.sort_named();
                    self.finish.step = going.then_some(Step::Sorting);
                }
            }
            Step::Sorting => {
                if v.cull.save_progress().is_none() {
                    self.finish.step = Some(Step::Checking);
                }
            }
            Step::Checking => {
                // What was named by hand meanwhile follows when the user is done with it.
                if !page {
                    v.sort_named();
                    self.finish.step = None;
                }
            }
            Step::Ask => {}
        }
        // Workers wake the window; this is for what changes without one.
        if !matches!(step, Step::Ask | Step::Notes | Step::Checking) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn watch_for_the_end(&mut self, ctx: &egui::Context) {
        let quiet = !self.is_page_open() && !self.search.open && !self.is_saving();
        let Some(v) = self.viewer.as_mut().filter(|v| v.ready && !v.is_empty()) else {
            return;
        };
        let open = v.decided().1 < v.len();
        self.finish.was_open |= open;
        // Autopick's choices are the user's only once they say so: with Save keepers.
        if open
            || self.finish.ran
            || !self.finish.was_open
            || !self.settings.finish_by_itself
            || self.finish.step.is_some()
            || v.autopicked() > 0
            || v.card_gone
            || (self.finish.stuck && v.cull.output().is_none())
        {
            self.finish.since = None;
            return;
        }
        let since = *self.finish.since.get_or_insert_with(Instant::now);
        if since.elapsed() < STANDS || !quiet {
            ctx.request_repaint_after(STANDS / 3);
            return;
        }
        // Looked at in the middle of the cull is not looked at now.
        self.finish.ran = true;
        self.finish.asked = false;
        self.notes_shown &= self.finish.stuck;
        self.begin_finish();
    }

    fn wants_notes(&self) -> bool {
        self.settings.notes_when_done && !self.notes_shown
    }

    /// There are picks, and they were not offered to be sorted.
    fn wants_sorting(&mut self) -> bool {
        !self.finish.asked
            && self
                .viewer
                .as_mut()
                .is_some_and(|v| !v.name_rows().is_empty())
    }

    /// Saved: Field Notes next, then the question.
    pub(super) fn after_saving(&mut self) {
        let Some(s) = self.summary.take() else { return };
        if s.stopped {
            self.finish.step = None;
            return;
        }
        let kept = self
            .viewer
            .as_mut()
            .map_or(0, |v| v.name_rows().iter().map(|r| r.frames.len()).sum());
        self.finish.saved = Some(match (kept, s.failed.len()) {
            (0, 0) => "Done. No photo was picked, so none was saved.".to_owned(),
            (_, 0) => format!(
                "Done. {} {} saved and checked in {}",
                thousands(kept),
                if kept == 1 {
                    "keeper is"
                } else {
                    "keepers are"
                },
                s.output.display()
            ),
            (_, n) => format!("Saved, but {} could not be.", thousands(n)),
        });
        self.finish.step = Some(Step::Notes);
        if self.wants_notes() {
            self.open_notes();
            self.notes_shown = true;
        }
    }

    /// How far sorting is; `None` without picks.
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
        Some(match v.unnamed_rows().len() {
            _ if !known => Sorting::NotBegun,
            0 => Sorting::Named,
            n => Sorting::ToName(n),
        })
    }

    /// Begins to sort, or goes on where it was left: what was never named is named, then the
    /// user is at the first moment that waits for them.
    pub fn go_on_sorting(&mut self, ctx: &egui::Context) {
        if self.sorting().is_none() {
            return;
        }
        (self.finish.asked, self.finish.away) = (true, false);
        (self.notes_open, self.show_settings) = (false, false);
        self.open_names(ctx);
        let Some(v) = &mut self.viewer else { return };
        if v.names.is_running() {
            self.finish.step = Some(Step::Naming);
        } else if !v.name_tasks(false).is_empty() {
            self.name_picks(ctx, false);
            self.finish.step = Some(Step::Naming);
        } else {
            if let Some(&row) = v.unnamed_rows().first() {
                v.go_to_name_row(row);
            }
            // What is named now follows into its folder when the window is closed.
            self.finish.step = Some(Step::Checking);
        }
    }

    /// The question at the end.
    pub(super) fn draw_finish(&mut self, ctx: &egui::Context) {
        if self.finish.step != Some(Step::Ask) || self.is_page_open() {
            return;
        }
        let p = theme::current(ctx);
        let icon = self.icons.names.clone();
        let saved = self.finish.saved.clone();
        let (mut sort, mut stop) = (false, false);
        let open = dialog(ctx, "Sort the keepers?", &icon, |ui| {
            if let Some(s) = saved {
                ui.label(s);
                ui.add_space(UNIT);
            }
            ui.label(
                RichText::new(
                    "Imai can now name the birds and animals and put the saved copies into \
                     species folders. Those it is not sure of go to a folder “To name”. Your \
                     originals stay as they are.",
                )
                .color(p.text2),
            );
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                sort = ui.add(go_button(&p, "Start sorting")).clicked();
                stop = ui.button("Stop here").clicked();
            });
        });
        if sort {
            self.go_on_sorting(ctx);
        } else if stop || !open {
            self.stop_here();
        }
    }

    /// The user only wanted to cull.
    pub(super) fn stop_here(&mut self) {
        self.finish.asked = true;
        self.finish.step = None;
        if let Some(v) = &mut self.viewer {
            v.note = Some("Done. To sort the keepers later, press Ctrl+N".to_owned());
        }
    }
}

/// A folder's name without what Windows refuses, whatever system the shoot's folder is on.
fn allowed(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c))
        .collect();
    kept.trim().trim_end_matches(['.', ' ']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn a_shoots_name_is_kept_as_far_as_every_system_allows() {
        assert_eq!(allowed("100NCZ_8"), "100NCZ_8");
        assert_eq!(allowed("வால்பாறை: day 1?."), "வால்பாறை day 1");
        assert_eq!(allowed("..."), "");
    }
}
