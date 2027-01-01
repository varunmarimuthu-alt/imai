// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Field Notes: after culling, what the photos say about how they were taken. [`assess`] measures
//! kept and rejected photos on a worker thread, [`report`] turns that into charts and lessons.
//! Everything stays on this computer; photos are only read.
//!
//! The same worker measures every photo in the background for its quality score, the best in
//! focus of each burst, and Autopick (see `app/score.rs`).
//!
//! What was measured is kept in Imai's settings folder (`notes/notes-<hash>.json`), and a line
//! per session in `notes/history.json`, to show progress.

pub mod assess;
pub mod progress;
pub mod report;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use assess::{Job, ToldFace};
use imai_id::faces::{Lesson, Lessons};
use imai_id::image::Rgb;
use imai_raw::ReadMode;
use report::{Assessed, Summary};
use serde::{Deserialize, Serialize};

use crate::decoder::CardBytes;
use crate::naming::ModelsFrom;
use crate::shown::Heard;
use crate::storage::Store;

/// Photos measured at most: enough for every lesson, and done while the kettle boils.
pub const MOST: usize = 400;
/// Of those, how many have their RAW data read for the exposure.
pub const MOST_RAW: usize = 60;
/// The side of an example picture.
pub const EXAMPLE_PX: usize = 220;

pub(crate) const FOLDER: &str = "notes";
const HISTORY: &str = "history.json";
/// Changed when the measurements would come out differently.
pub const VERSION: u32 = 5;

#[derive(Default, Serialize, Deserialize)]
struct Record {
    version: u32,
    root: String,
    photos: BTreeMap<String, Assessed>,
    /// Photos Autopick decided (true: picked), until the user decides them.
    #[serde(default)]
    auto: BTreeMap<String, bool>,
}

enum Msg {
    /// The animal cannot be looked for: why.
    NoFinder(String),
    One(String, Option<Assessed>, Option<ToldFace>),
    Face(Heard),
}

/// A photo, and what is measured in it: one photo can come more than once, for different things.
type Kind = (String, Option<assess::More>, bool, Option<[u32; 2]>);

fn kind(j: &Job) -> Kind {
    let told = j.told.map(|t| t.at.map(f32::to_bits));
    (j.id.clone(), j.more.map(|m| m.1), j.raw, told)
}

/// What the window and the worker share.
#[derive(Default)]
struct Shared {
    /// What to measure, and the job in hand or just done.
    queue: Mutex<(VecDeque<Job>, Option<Kind>)>,
    stop: AtomicBool,
    /// Wait: the photo on screen is being decoded.
    hold: AtomicBool,
    /// Nothing more will come: end once the queue is empty.
    last: AtomicBool,
}

impl Shared {
    fn put(&self, jobs: Vec<Job>) {
        self.last.store(jobs.is_empty(), Ordering::Relaxed);
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        // The photo in hand is still missing from what the window knows: not twice.
        // But the photo last in hand may be the only one that needs something more.
        q.0 = jobs
            .into_iter()
            .filter(|j| q.1.as_ref() != Some(&kind(j)))
            .collect();
    }

    /// The next job; `None` to end.
    fn next(&self) -> Option<Job> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return None;
            }
            if !self.hold.load(Ordering::Relaxed) {
                // Read before the queue: jobs put in between are then not missed.
                let last = self.last.load(Ordering::Relaxed);
                let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(job) = q.0.pop_front() {
                    q.1 = Some(kind(&job));
                    return Some(job);
                }
                if last {
                    return None;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

struct Running {
    rx: Receiver<Msg>,
    shared: Arc<Shared>,
    /// When it was last told what to measure.
    told: Instant,
    done: usize,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// How often the worker is told again what to measure first.
const TELL_EVERY: Duration = Duration::from_secs(1);

type Pictures = Receiver<(usize, Option<Rgb>)>;

/// Field Notes of an open folder.
#[derive(Default)]
pub struct Notes {
    root: String,
    photos: BTreeMap<String, Assessed>,
    /// Could not be read, so not tried again while the folder is open.
    unreadable: std::collections::BTreeSet<String>,
    auto: BTreeMap<String, bool>,
    /// Where the user said a face is, while the folder is open; what was measured keeps it.
    told: HashMap<String, ToldFace>,
    /// Heard about faces, for the app to take.
    pub faces: Vec<Heard>,
    reading: Option<Receiver<Option<Vec<u8>>>>,
    running: Option<Running>,
    /// Counts changes, to work the report out again.
    pub generation: u64,
    dirty: bool,
    /// Why animals were not looked for, if they were not.
    pub no_finder: Option<String>,
    /// Example pictures, once decoded.
    pub pictures: HashMap<usize, Option<egui::TextureHandle>>,
    picture_rx: Option<Pictures>,
}

impl Notes {
    fn file(root: &Path) -> String {
        crate::session::record_name(root).replacen("session-", "notes-", 1)
    }

    /// Starts reading what was measured before, once.
    pub fn read(&mut self, root: &Path, store: &Store) {
        if self.root.is_empty() {
            self.root = root.to_string_lossy().into_owned();
            self.reading = Some(store.read_later(Some(FOLDER), &Self::file(root)));
        }
    }

    /// The record has been read, so it is known what is still to measure.
    pub fn is_ready(&self) -> bool {
        !self.root.is_empty() && self.reading.is_none()
    }

    /// What was measured in a photo.
    pub fn get(&self, id: &str) -> Option<&Assessed> {
        self.photos.get(id)
    }

    /// Takes in what was measured elsewhere, unless this photo was measured here. Whether it was
    /// new.
    pub(crate) fn take_in(&mut self, id: String, seen: Assessed) -> bool {
        let new = !self.photos.contains_key(&id);
        if new {
            self.photos.insert(id, seen);
            self.dirty = true;
            self.generation += 1;
        }
        new
    }

    /// Whether a job still has to be done.
    pub fn wants(&self, job: &Job) -> bool {
        match self.photos.get(&job.id) {
            Some(a) => job.raw && !a.room_tried && !self.unreadable.contains(&job.id),
            None => !self.unreadable.contains(&job.id),
        }
    }

    /// The user says where the face is in these photos: they are measured again, there.
    pub fn tell_faces(&mut self, faces: Vec<(String, ToldFace)>) {
        for (id, told) in faces {
            self.photos.remove(&id);
            self.told.insert(id, told);
        }
        self.dirty = true;
        self.generation += 1;
    }

    /// Imai finds the face in these photos by itself again. Whether it had been told.
    pub fn untell_faces<'a>(&mut self, ids: impl IntoIterator<Item = &'a String>) -> bool {
        let mut any = false;
        for id in ids {
            if self.told.remove(id).is_some() {
                self.photos.remove(id);
                self.faces.push(Heard::TakenBack(self.lesson_key(id)));
                any = true;
            }
        }
        self.dirty |= any;
        self.generation += u64::from(any);
        any
    }

    /// Where the user said the face is in a photo.
    pub fn told_face(&self, id: &str) -> Option<ToldFace> {
        self.told.get(id).copied()
    }

    /// A photo of this folder as a number.
    fn lesson_key(&self, id: &str) -> String {
        key_of(&self.root, id)
    }

    /// Whether a photo was tried and could not be read.
    pub fn is_unreadable(&self, id: &str) -> bool {
        self.unreadable.contains(id)
    }

    /// What Autopick decided about a photo, if it did and the user has not since.
    pub fn auto(&self, id: &str) -> Option<bool> {
        self.auto.get(id).copied()
    }

    /// How many choices of Autopick there are.
    pub fn autos(&self) -> usize {
        self.auto.len()
    }

    /// Autopick decided these.
    pub fn set_auto(&mut self, ids: impl IntoIterator<Item = (String, bool)>) {
        self.auto.extend(ids);
        self.dirty = true;
    }

    /// The user decided a photo.
    pub fn clear_auto(&mut self, id: &str) {
        self.dirty |= self.auto.remove(id).is_some();
    }

    /// Whether the worker is measuring, or waiting to.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether to work out again what to measure: often enough to follow the user, seldom
    /// enough to cost nothing.
    pub fn wants_telling(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| r.told.elapsed() >= TELL_EVERY)
    }

    /// Replaces what the running worker is to measure; nothing means it can end.
    pub fn tell(&mut self, jobs: Vec<Job>) {
        if let Some(r) = &mut self.running {
            r.shared.put(jobs);
            r.told = Instant::now();
        }
    }

    /// Makes the worker wait while the photo on screen is decoded.
    pub fn hold(&self, on: bool) {
        if let Some(r) = &self.running {
            r.shared.hold.store(on, Ordering::Relaxed);
        }
    }

    /// Measures `jobs` on a worker thread, and what it is told later, finding faces as the
    /// user has shown (`lessons`). With `animals_only`, not at all when animals cannot be looked
    /// for.
    #[allow(clippy::too_many_arguments)] // one place starts it
    pub fn start(
        &mut self,
        jobs: Vec<Job>,
        lessons: Arc<Lessons>,
        models: &ModelsFrom,
        bytes: Arc<CardBytes>,
        mode: ReadMode,
        animals_only: bool,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.running.is_some() || jobs.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let (s, m, total) = (Arc::clone(&shared), Arc::clone(&models.0), jobs.len());
        shared.put(jobs);
        let root = self.root.clone();
        let spawned = std::thread::Builder::new()
            .name("imai-notes".into())
            .spawn(move || {
                // Loaded with the first photo that needs it.
                let (mut finds, mut asked) = (None, false);
                let (mut tells, mut asked_tells) = (None, false);
                let (mut photos, mut took) = (0u32, Duration::ZERO);
                while let Some(job) = s.next() {
                    let needs_finder = job.more.is_none_or(|m| m.1 == assess::More::Closer);
                    if needs_finder && !asked {
                        asked = true;
                        match m.finder() {
                            Ok(mut f) => {
                                let learned = lessons.learn(imai_id::head::head_weights());
                                if let Some(c) = learned {
                                    let use_it = c.is_better().then(|| Arc::new(c.clone()));
                                    f.learn(use_it);
                                    let _ = tx.send(Msg::Face(Heard::Learned(c)));
                                }
                                finds = Some(assess::Seer::new(f));
                            }
                            Err(e) => {
                                let _ = tx.send(Msg::NoFinder(e));
                                if animals_only {
                                    break;
                                }
                            }
                        }
                    }
                    let needs_search = job.more.map_or(!job.quick, |(a, m)| {
                        m == assess::More::Closer && a.doing.is_none()
                    });
                    if needs_search && !asked_tells {
                        asked_tells = true;
                        tells = m
                            .search(false)
                            .map_err(|e| tracing::info!(op = "notes", why = %e, "no behaviour"))
                            .ok()
                            .filter(|t| t.tells() != 0);
                    }
                    let begun = Instant::now();
                    let whole = job.more.is_none();
                    let seen = crate::logging::unharmed("notes", &job.path, || {
                        assess::assess(&bytes, mode, &job, finds.as_mut(), tells.as_mut())
                    })
                    .flatten();
                    if whole {
                        photos += 1;
                        took += begun.elapsed();
                    }
                    if let Some((shown, (right, rival))) =
                        finds.as_mut().and_then(assess::Seer::take_lesson)
                    {
                        let l = Lesson::new(key_of(&root, &job.id), &right, &rival);
                        let heard = if shown { Heard::Shown(l) } else { Heard::Sound(l) };
                        let _ = tx.send(Msg::Face(heard));
                    }
                    if tx.send(Msg::One(job.id, seen, job.told)).is_err() {
                        return;
                    }
                    repaint();
                }
                if photos > 0 {
                    let each = took.as_millis() / u128::from(photos);
                    let line = serde_json::json!({"op": "scoring", "photos": photos, "ms_each": u64::try_from(each).unwrap_or(0)});
                    tracing::info!(target: crate::logging::CULL_TARGET, "{line}");
                }
                drop(tx);
                repaint();
            });
        match spawned {
            Ok(_) => {
                tracing::info!(op = "notes", photos = total, "measuring started");
                self.running = Some(Running {
                    rx,
                    shared,
                    told: Instant::now(),
                    done: 0,
                });
            }
            Err(e) => tracing::error!(op = "notes", error = %e, "worker not started"),
        }
    }

    /// Stops after the photo in hand; what is measured is kept.
    pub fn stop(&mut self) {
        if let Some(r) = &self.running {
            r.shared.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Takes in what the workers have done.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.reading {
            let bytes = match rx.try_recv() {
                Ok(b) => Some(b),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(None),
            };
            if let Some(b) = bytes {
                self.reading = None;
                self.generation += 1;
                let r = b
                    .and_then(|b| serde_json::from_slice::<Record>(&b).ok())
                    .filter(|r| r.version == VERSION && r.root == self.root)
                    .unwrap_or_default();
                (self.photos, self.auto) = (r.photos, r.auto);
            }
        }
        if let Some(r) = &mut self.running {
            loop {
                match r.rx.try_recv() {
                    Ok(Msg::NoFinder(why)) => self.no_finder = Some(why),
                    Ok(Msg::Face(h)) => self.faces.push(h),
                    // Measured before the user showed, or took back, where the face is.
                    Ok(Msg::One(id, _, told)) if self.told.get(&id).copied() != told => {
                        self.generation += 1;
                    }
                    Ok(Msg::One(id, seen, _)) => {
                        r.done += 1;
                        self.generation += 1;
                        match seen {
                            Some(a) => {
                                self.photos.insert(id, a);
                                self.dirty = true;
                            }
                            None => {
                                self.unreadable.insert(id);
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        tracing::info!(op = "notes", done = r.done, "measuring ended");
                        self.running = None;
                        break;
                    }
                }
            }
        }
        if let Some(rx) = &self.picture_rx {
            loop {
                match rx.try_recv() {
                    Ok((i, img)) => {
                        let t = img.map(|img| {
                            ctx.load_texture(
                                format!("notes-{i}"),
                                egui::ColorImage::from_rgb([img.width, img.height], &img.pixels),
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        self.pictures.insert(i, t);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.picture_rx = None;
                        break;
                    }
                }
            }
        }
    }

    /// Decodes example pictures on a worker thread.
    pub fn show(
        &mut self,
        want: Vec<(usize, Job, Option<[f32; 4]>)>,
        bytes: Arc<CardBytes>,
        mode: ReadMode,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.picture_rx.is_some() || want.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("imai-notes-pictures".into())
            .spawn(move || {
                for (i, job, animal) in want {
                    let img = assess::example(&bytes, mode, &job, animal, EXAMPLE_PX);
                    if tx.send((i, img)).is_err() {
                        return;
                    }
                    repaint();
                }
            });
        if spawned.is_ok() {
            self.picture_rx = Some(rx);
        }
    }

    /// Photos that could not be read are tried again: the card is back.
    pub fn retry(&mut self) {
        self.unreadable.clear();
        self.generation += 1;
    }

    /// The photos were re-sorted: pictures are kept by place, so they are made again.
    pub fn resorted(&mut self) {
        self.pictures.clear();
        self.picture_rx = None;
    }

    /// Whether there is something to write.
    pub fn is_dirty(&self) -> bool {
        self.dirty && self.no_finder.is_none()
    }

    /// Writes what was measured, if it changed. Not what was measured without looking for the
    /// animal: once the models are there, that would stand in the way of better.
    pub fn save(&mut self, root: &Path, store: &Store) {
        if !self.is_dirty() {
            return;
        }
        let record = Record {
            version: VERSION,
            root: self.root.clone(),
            photos: self.photos.clone(),
            auto: self.auto.clone(),
        };
        store.save(
            Some(FOLDER),
            &Self::file(root),
            serde_json::to_vec(&record).unwrap_or_default(),
        );
        self.dirty = false;
    }

    /// Stops and lets go of the models (on exit).
    pub fn finish(&mut self, most: Duration) {
        self.stop();
        let end = Instant::now() + most;
        while let Some(r) = &self.running {
            match r.rx.try_recv() {
                Err(TryRecvError::Disconnected) => self.running = None,
                Err(TryRecvError::Empty) if Instant::now() >= end => return,
                Err(TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(Msg::One(id, Some(a), told)) if self.told.get(&id).copied() == told => {
                    self.photos.insert(id, a);
                    self.dirty = true;
                }
                Ok(Msg::NoFinder(why)) => self.no_finder = Some(why),
                Ok(Msg::Face(h)) => self.faces.push(h),
                Ok(Msg::One(..)) => {}
            }
        }
    }
}

/// A photo as a number that does not tell its name.
fn key_of(root: &str, id: &str) -> String {
    format!(
        "{:016x}",
        xxhash_rust::xxh3::xxh3_64(format!("{root}|{id}").as_bytes())
    )
}

/// Every session's summary, by its folder's hash and its day.
#[derive(Default)]
pub struct History {
    sessions: BTreeMap<String, Summary>,
    generation: u64,
    reading: Option<Receiver<Option<Vec<u8>>>>,
    asked: bool,
}

impl History {
    /// Starts reading, once.
    pub fn read(&mut self, store: &Store) {
        if !self.asked {
            self.asked = true;
            self.reading = Some(store.read_later(Some(FOLDER), HISTORY));
        }
    }

    /// Takes in the file.
    pub fn poll(&mut self) {
        let Some(rx) = &self.reading else { return };
        let bytes = match rx.try_recv() {
            Ok(b) => b,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.reading = None;
        self.generation += 1;
        self.sessions = bytes
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
    }

    /// Keeps a session's summary, in place of an earlier one of the same folder and day: a
    /// card has the same folder every time.
    pub fn keep(&mut self, root: &Path, s: Summary, store: &Store) {
        if self.reading.is_some() || !self.asked || s.told < report::ENOUGH || s.day.is_empty() {
            return;
        }
        let key = format!("{} {}", Notes::file(root), s.day);
        if self.sessions.get(&key) == Some(&s) {
            return;
        }
        self.sessions.insert(key, s);
        self.generation += 1;
        store.save(
            Some(FOLDER),
            HISTORY,
            serde_json::to_vec(&self.sessions).unwrap_or_default(),
        );
    }

    /// How the user's picks differed from the rejects, the latest sessions last.
    pub fn choices(&self) -> Vec<[f32; 4]> {
        let all = self.last(usize::MAX);
        all.iter().flat_map(|s| s.choices.iter().copied()).collect()
    }

    /// Changes when a session is added or changed.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The last `n` sessions, oldest first.
    pub fn last(&self, n: usize) -> Vec<&Summary> {
        let mut v: Vec<&Summary> = self.sessions.values().collect();
        v.sort_by(|a, b| a.day.cmp(&b.day));
        v.split_off(v.len().saturating_sub(n))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn the_photo_last_in_hand_is_measured_again_for_something_else() {
        // Regression: the closer look at it was dropped as "in hand" each time, and the worker
        // waited for ever when no other photo needed one.
        let whole = Job {
            id: "a".into(),
            path: "a.nef".into(),
            moment: 0,
            focus: None,
            raw: false,
            told: None,
            quick: false,
            more: None,
        };
        let seen: Assessed = serde_json::from_value(serde_json::json!({
            "verdict": "sharp", "clear": null, "focus": null, "closer": null,
            "closer_tried": false, "light": {"blown_animal": 0.0, "blown_frame": 0.0,
            "lights": 0.0}, "head": null, "on_head": false, "animal": null, "grain": null,
            "room": null, "room_tried": false, "head_sure": 0.0}))
        .unwrap();
        let closer = Job {
            more: Some((seen, assess::More::Closer)),
            ..whole.clone()
        };
        let s = Shared::default();
        s.put(vec![whole.clone()]);
        assert!(s.next().unwrap().more.is_none());
        // The window does not know yet that it is done: not twice.
        s.put(vec![whole]);
        assert_eq!(s.queue.lock().unwrap().0.len(), 0);
        s.put(vec![closer]);
        assert!(s.next().is_some_and(|j| j.more.is_some()));
        s.put(Vec::new());
        assert!(s.next().is_none());
    }

    #[test]
    fn a_card_culled_on_two_days_counts_as_two_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_path_buf()));
        let mut h = History::default();
        h.read(&store);
        store.flush();
        h.poll();
        let of = |day: &str, sharp| Summary {
            day: day.into(),
            told: 40,
            sharp,
            ..Summary::default()
        };
        let card = Path::new("E:/DCIM");
        for (day, sharp) in [("2026-12-24", 20), ("2026-12-20", 10), ("2026-12-24", 30)] {
            h.keep(card, of(day, sharp), &store);
        }
        let seen: Vec<usize> = h.last(12).iter().map(|s| s.sharp).collect();
        assert_eq!(seen, [10, 30], "oldest first, the same day once");
    }
}
