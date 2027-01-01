// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looking for the faces while a card is still being copied. Each photo that is on the computer,
//! checked, is measured as it would be in the viewer; when its folder is opened, what is known of
//! it is there at once. Only while no folder is open: culling always comes first.
//!
//! What is found before the folder is opened is kept in Imai's settings folder
//! (`notes/ahead.json`), so the cull can be another day.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use imai_raw::ReadMode;
use serde::{Deserialize, Serialize};

use super::ImaiApp;
use crate::decoder::CardBytes;
use crate::import::Arrived;
use crate::notes::assess::{Job, More};
use crate::notes::report::Assessed;
use crate::notes::{FOLDER, Notes, VERSION};

const FILE: &str = "ahead.json";
/// More photos than this are not remembered: the first go, which are the earliest days.
const MOST: usize = 20_000;
/// How often what was found is written down.
const SAVE_EVERY: Duration = Duration::from_secs(20);

/// A photo measured before its folder was opened.
#[derive(Clone, Serialize, Deserialize)]
struct Known {
    bytes: u64,
    seen: Assessed,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    version: u32,
    photos: BTreeMap<String, Known>,
}

/// What was found, and what is still to look at.
#[derive(Default)]
pub(super) struct Ahead {
    notes: Notes,
    /// With the name each goes by here.
    todo: Vec<(String, Arrived)>,
    /// Those looked at, and from how much that was counted.
    counted: Option<([usize; 3], usize)>,
    /// Photos (without extension) whose RAW came: a JPEG beside it is no photo of its own.
    raws: HashSet<PathBuf>,
    known: BTreeMap<String, Known>,
    reading: Option<Receiver<Option<Vec<u8>>>>,
    asked: bool,
    saved: Option<Instant>,
    /// Whether the open folder was done with, when last looked.
    idle: Option<(Instant, bool)>,
    dirty: bool,
    /// The open folder was given what was known: that many photos, of this folder.
    given: Option<(PathBuf, usize)>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl Ahead {
    fn arrived(&mut self, a: Arrived) {
        let ext = a
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase());
        let stem = a.path.with_extension("");
        let jpeg = matches!(ext.as_deref(), Some("jpg" | "jpeg" | "jpe"));
        if jpeg && self.raws.contains(&stem) {
            return;
        }
        if !jpeg {
            self.raws.insert(stem);
        }
        self.todo.push((key(&a.path), a));
    }

    /// First where the face of every photo is, then each at full size.
    fn jobs(&self) -> Vec<Job> {
        let (mut first, mut closer) = (Vec::new(), Vec::new());
        for (n, (id, a)) in self.todo.iter().enumerate() {
            if self.known.contains_key(id) || self.notes.is_unreadable(id) {
                continue;
            }
            let job = |more| Job {
                id: id.clone(),
                path: a.path.clone(),
                // Each by itself: the animal is not followed from one to the next.
                moment: usize::MAX - n,
                focus: a.focus,
                raw: false,
                told: None,
                quick: true,
                more,
            };
            match self.notes.get(id) {
                None => first.push(job(None)),
                Some(s) if !s.closer_tried => closer.push(job(Some((*s, More::Closer)))),
                Some(_) => {}
            }
        }
        first.extend(closer);
        first
    }

    /// Counts the photos looked at, if anything changed since.
    fn count(&mut self) -> (usize, usize) {
        let generation = usize::try_from(self.notes.generation).unwrap_or(0);
        let from = [generation, self.todo.len(), self.known.len()];
        if self.counted.is_none_or(|c| c.0 != from) {
            let done = self.todo.iter().filter(|(id, _)| {
                self.known.contains_key(id)
                    || self.notes.is_unreadable(id)
                    || self.notes.get(id).is_some_and(|s| s.closer_tried)
            });
            self.counted = Some((from, done.count()));
        }
        (self.counted.map_or(0, |c| c.1), self.todo.len())
    }

    /// What was measured to the end goes to what is known.
    fn gather(&mut self) {
        let (notes, known) = (&self.notes, &mut self.known);
        let before = known.len();
        for (id, a) in &self.todo {
            if !known.contains_key(id)
                && let Some(seen) = notes.get(id).filter(|s| s.closer_tried).copied()
            {
                known.insert(
                    id.clone(),
                    Known {
                        bytes: a.bytes,
                        seen,
                    },
                );
            }
        }
        self.dirty |= known.len() != before;
    }
}

impl ImaiApp {
    /// Takes in photos that have come, and looks at them while nothing is being culled.
    pub(super) fn poll_ahead(&mut self, ctx: &egui::Context) {
        let arrived = self
            .import
            .as_mut()
            .map(crate::import::ImportWindow::take_arrived);
        let importing = self
            .import
            .as_ref()
            .is_some_and(crate::import::ImportWindow::running);
        let a = &mut self.ahead;
        for p in arrived.unwrap_or_default() {
            a.arrived(p);
        }
        if !a.asked {
            a.asked = true;
            a.reading = Some(self.store.read_later(Some(FOLDER), FILE));
        }
        if let Some(rx) = &a.reading {
            let bytes = match rx.try_recv() {
                Ok(b) => b,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            a.reading = None;
            let r = bytes.and_then(|b| serde_json::from_slice::<Record>(&b).ok());
            if let Some(r) = r.filter(|r| r.version == VERSION) {
                a.known.extend(r.photos);
            }
        }
        a.notes.poll(ctx);
        // What is learned from faces is heard from folders, where the user sees them.
        a.notes.faces.clear();
        // A folder that is open comes first, until all in it is looked at.
        let idle = self.viewer.as_ref().is_none_or(|v| {
            importing && v.ready && !v.notes.is_running() && {
                // Going through the whole folder is not for every frame.
                if a.idle
                    .is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(2))
                {
                    a.idle = Some((Instant::now(), v.scores_complete()));
                }
                a.idle.is_some_and(|i| i.1)
            }
        });
        let free = idle && self.opening.is_none() && self.review.is_none() && self.settings.score;
        if !free || a.notes.no_finder.is_some() {
            a.notes.stop();
        } else if a.notes.is_running() {
            if a.notes.wants_telling() {
                let jobs = a.jobs();
                // While more is coming the models stay loaded.
                if !(jobs.is_empty() && importing) {
                    a.notes.tell(jobs);
                }
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        } else {
            let jobs = a.jobs();
            if !jobs.is_empty() {
                self.models.0.use_graphics_card(self.settings.graphics_card);
                a.notes.start(
                    jobs,
                    self.shown.lessons(),
                    &self.models,
                    Arc::new(CardBytes::new(64 << 20)),
                    ReadMode::Mapped,
                    true,
                    super::repaint_fn(ctx),
                );
            }
        }
        let due = a.saved.is_none_or(|t| t.elapsed() > SAVE_EVERY) || !a.notes.is_running();
        if due && !a.todo.is_empty() {
            self.save_ahead();
        }
    }

    /// Writes what was found ahead, if there is something new.
    fn save_ahead(&mut self) {
        let a = &mut self.ahead;
        a.saved = Some(Instant::now());
        a.gather();
        if !a.dirty || a.reading.is_some() {
            return;
        }
        a.dirty = false;
        while a.known.len() > MOST {
            a.known.pop_first();
        }
        let record = Record {
            version: VERSION,
            photos: a.known.clone(),
        };
        let json = serde_json::to_vec(&record).unwrap_or_default();
        self.store.save(Some(FOLDER), FILE, json);
    }

    /// Gives the open folder what is known of its photos already.
    pub(super) fn use_what_is_known(&mut self) {
        let Some(v) = &mut self.viewer else { return };
        if !v.ready || !v.notes.is_ready() || self.ahead.notes.is_running() {
            return;
        }
        if !self.ahead.todo.is_empty() {
            self.ahead.gather();
        }
        let now = Some((v.lib.root.clone(), self.ahead.known.len()));
        if self.ahead.given == now {
            return;
        }
        let v_root = v.lib.root.clone();
        let root = key(&v_root);
        let mut taken = 0;
        let found: Vec<(usize, String)> = v
            .lib
            .photos
            .iter()
            .enumerate()
            .map(|(i, p)| (i, key(&p.path)))
            .collect();
        for (i, id) in found {
            let Some(k) = self.ahead.known.remove(&id) else {
                continue;
            };
            let Some(p) = v.lib.photos.get(i) else {
                continue;
            };
            // The size is known from listing the folder; nothing is read here.
            if p.bytes == k.bytes && v.notes.take_in(crate::viewer::notes::id(p), k.seen) {
                taken += 1;
            }
            self.ahead.dirty = true;
        }
        let here = format!("{root}/");
        self.ahead.todo.retain(|(id, _)| !id.starts_with(&here));
        if self.ahead.dirty {
            tracing::info!(op = "ahead", photos = taken, "faces were found before");
            self.save_ahead();
        }
        self.ahead.given = Some((v_root, self.ahead.known.len()));
    }

    /// Stops looking and writes down what was found (on exit).
    pub(super) fn finish_ahead(&mut self) {
        self.ahead.notes.finish(Duration::from_secs(5));
        self.save_ahead();
    }

    /// Photos looked at before their folder is opened, and all that have come (tests, and the
    /// window of the card).
    pub fn looked_ahead(&mut self) -> (usize, usize) {
        self.ahead.count()
    }
}
