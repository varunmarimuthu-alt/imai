// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The end of a cull, without the user having to ask for each step: the keepers are saved, Field
//! Notes say how it went, and then one question: sort the keepers into species folders, or stop
//! here. It starts by itself once every photo is decided, or with Save keepers (Ctrl+S).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::ImaiApp;
use crate::picker::Purpose;
use crate::session::{Summary, captured, thousands};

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
    /// Sort into species folders, or stop here? And where were they taken?
    Ask,
    /// The keepers are being named.
    Naming,
    /// The copies are being moved into their species folders.
    Sorting,
    /// What is sorted, what is left, and the next step to choose.
    Sorted,
    /// The user goes through the names Imai was not sure of.
    Checking,
    /// The user looks the species over, one by one.
    Review,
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
    pub(super) asked: bool,
    /// A folder nobody culled, only to be sorted: all of it is kept once the user says so.
    pub(super) whole_folder: bool,
    /// The keepers may not all be saved: that comes before they are named.
    pub(super) save_first: bool,
    /// Once they are saved, they are named without another question.
    pub(super) then_name: bool,
    /// The names and the picks (their generations) whose copies were last sent to their folders.
    pub(super) filed: Option<(u64, u64)>,
    /// Name again what the user has not named: the place was changed.
    pub(super) again: bool,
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
        // Every card has one of these: it says nothing about the shoot.
        let shoot = shoot.filter(|n| !n.eq_ignore_ascii_case("DCIM"));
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
        // Only if a mark or the end of the cull waits for it: a folder that was merely opened gets
        // no keepers folder by this.
        let waits = self.finish.step == Some(Step::Output);
        if self.viewer.as_ref().is_some_and(|v| {
            let marked = !v.cull.book.entries().is_empty();
            v.cull.output().is_none() && (waits || marked)
        }) {
            self.output_wanted();
        }
    }

    /// Starts the end of the cull when every photo is decided, and moves it along.
    #[allow(clippy::too_many_lines)] // one step after the other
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
                    let sorting = std::mem::take(&mut self.finish.then_name);
                    if !sorting && self.wants_notes() {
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
                self.finish.then_name = false;
            }
            Step::Saving => {
                // One that went wrong is shown; closing it goes on.
                let clean = |s: &Summary| {
                    !s.stopped && !s.sorted && s.failed.is_empty() && s.left.is_empty()
                };
                if self.summary.as_ref().is_some_and(clean)
                    && (self.finish.then_name || self.wants_notes() || self.wants_sorting())
                {
                    self.after_saving();
                }
            }
            Step::Notes if self.finish.then_name => self.name_keepers(ctx),
            Step::Notes => {
                if self.finish.away {
                    self.finish.away = !self.notes_open;
                } else if !page {
                    self.finish.step = self.wants_sorting().then_some(Step::Ask);
                }
            }
            Step::Naming => {
                if !v.names.is_naming() {
                    v.sort_named();
                    self.names_window = None;
                    self.finish.step = Some(Step::Sorting);
                }
            }
            Step::Sorting => {
                if v.cull.save_progress().is_none() {
                    // One that went wrong is shown first.
                    let clean = |s: &Summary| {
                        s.sorted && !s.stopped && s.failed.is_empty() && s.left.is_empty()
                    };
                    if self.summary.as_ref().is_some_and(clean) {
                        self.summary = None;
                    }
                    self.finish.step = Some(Step::Sorted);
                }
            }
            Step::Checking => {
                // The last one is named: on to the next step by itself.
                let all = v.unnamed_rows().is_empty() && v.names.asking.is_none();
                if all && !self.show_settings {
                    self.names_window = None;
                }
                // What was named by hand follows into its folder when the user is done with it.
                if self.names_window.is_none() && !v.names.is_naming() {
                    self.file_and_tell(ctx);
                }
            }
            Step::Review => {
                if self.review.is_none() {
                    self.file_and_tell(ctx);
                }
            }
            Step::Sorted => {
                // Named while a save ran, or in an earlier run of Imai, or picked since: into
                // their folders now.
                // Once for each change, so a file that cannot be moved is not tried for ever.
                let now = (v.names.generation, v.cull.generation);
                if v.cull.output().is_some()
                    && v.cull.save_progress().is_none()
                    && self.finish.filed != Some(now)
                {
                    self.finish.filed = Some(now);
                    if v.sort_named() {
                        self.finish.step = Some(Step::Sorting);
                    }
                }
                if self.finish.filed == Some(now) && self.finish.step == Some(Step::Sorted) {
                    v.settle_names();
                }
            }
            Step::Ask => {}
        }
        // Workers wake the window; this is for what changes without one.
        if matches!(
            step,
            Step::Output | Step::Saving | Step::Naming | Step::Sorting
        ) {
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
            // Nothing goes on by itself after that, now or with a later save.
            self.finish.step = None;
            self.finish.then_name = false;
            self.finish.again = false;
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
        if !self.finish.then_name && self.wants_notes() {
            self.open_notes();
            self.notes_shown = true;
        }
    }

    /// The user only wanted to cull.
    pub(super) fn stop_here(&mut self) {
        self.finish.asked = true;
        self.finish.step = None;
        self.finish.again = false;
        self.finish.save_first = false;
        let whole = std::mem::take(&mut self.finish.whole_folder);
        if let Some(v) = &mut self.viewer
            && !whole
        {
            v.note = Some("Done. File → Sort the keepers does it later".to_owned());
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
