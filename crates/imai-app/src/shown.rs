// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The faces the user showed with "This is the face", and what was learned from them
//! ([`imai_id::faces`]). Kept in Imai's settings folder (`learned/faces.json`, through
//! [`crate::storage`]): numbers saying what a small part of a photo looks like, no pictures, file
//! names, places or paths. Nothing leaves the computer.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use imai_id::faces::{Correction, Lesson, Lessons};

use crate::storage::Store;

const FOLDER: &str = "learned";
const FILE: &str = "faces.json";
const DAMAGED: &str = "faces-damaged.json";
const SAVE_EVERY: Duration = Duration::from_secs(20);

/// Something about faces heard from a worker or the user.
#[derive(Debug, Clone)]
pub enum Heard {
    /// The user showed this one.
    Shown(Lesson),
    /// The finder was very sure of this one.
    Sound(Lesson),
    /// The user took back what they showed in this photo.
    TakenBack(String),
    /// What the finder goes by now: learned from the user, or tried and not better.
    Learned(Correction),
}

/// The lessons, and their file.
pub struct ShownFaces {
    lessons: Arc<Lessons>,
    reading: Option<Receiver<Option<Vec<u8>>>>,
    /// Heard before the file was read.
    waiting: Vec<Heard>,
    /// How the last try to learn from them went.
    pub learned: Option<Correction>,
    dirty: bool,
    saved: Instant,
}

impl ShownFaces {
    /// Starts reading what was shown before.
    pub fn new(store: &Store) -> Self {
        Self {
            lessons: Arc::default(),
            reading: Some(store.read_later(Some(FOLDER), FILE)),
            waiting: Vec::new(),
            learned: None,
            dirty: false,
            saved: Instant::now(),
        }
    }

    /// Everything shown, for the worker that finds faces.
    pub fn lessons(&self) -> Arc<Lessons> {
        Arc::clone(&self.lessons)
    }

    /// Faces the user has shown.
    pub fn count(&self) -> usize {
        self.lessons.shown.len()
    }

    /// Takes in the file.
    pub fn poll(&mut self, store: &Store) {
        let Some(rx) = &self.reading else { return };
        let bytes = match rx.try_recv() {
            Ok(b) => b,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.reading = None;
        match bytes.map(|b| serde_json::from_slice(&b).map_err(|_| b)) {
            Some(Ok(l)) => self.lessons = Arc::new(l),
            Some(Err(damaged)) => {
                tracing::error!(op = "faces", "damaged: set aside, starting anew");
                store.save(Some(FOLDER), DAMAGED, damaged);
            }
            None => {}
        }
        for h in std::mem::take(&mut self.waiting) {
            self.hear(h);
        }
    }

    /// Takes in something heard.
    pub fn hear(&mut self, h: Heard) {
        if self.reading.is_some() {
            self.waiting.push(h);
            return;
        }
        match h {
            Heard::Shown(l) => Arc::make_mut(&mut self.lessons).show(l),
            Heard::Sound(l) => {
                Arc::make_mut(&mut self.lessons).note(l);
                // Not worth a file of its own before the user has shown one.
                self.dirty |= self.count() > 0;
                return;
            }
            Heard::TakenBack(key) => {
                if !Arc::make_mut(&mut self.lessons).take_back(&key) {
                    return;
                }
            }
            Heard::Learned(c) => {
                let line = serde_json::json!({"op": "learning_faces", "shown": c.from,
                    "before": c.before, "after": c.after, "spoiled": c.spoiled,
                    "used": c.is_better()});
                tracing::info!(target: crate::logging::CULL_TARGET, "{line}");
                self.learned = Some(c);
                return;
            }
        }
        self.dirty = true;
    }

    /// Forgets everything shown.
    pub fn forget(&mut self) {
        self.lessons = Arc::default();
        self.learned = None;
        self.dirty = true;
    }

    /// Writes the file if something changed, now and then or `now`.
    pub fn save(&mut self, store: &Store, now: bool) {
        if !self.dirty || !(now || self.saved.elapsed() > SAVE_EVERY) {
            return;
        }
        store.save(
            Some(FOLDER),
            FILE,
            serde_json::to_vec(&*self.lessons).unwrap_or_default(),
        );
        self.dirty = false;
        self.saved = Instant::now();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn shown_faces_are_kept_taken_back_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_path_buf()));
        let settle = |s: &mut ShownFaces| {
            store.flush();
            s.poll(&store);
        };
        let lesson = |k: &str| Lesson::new(k.into(), &[1.0; 8], &[-1.0; 8]);
        let mut s = ShownFaces::new(&store);
        // Before the file is read.
        s.hear(Heard::Shown(lesson("a")));
        settle(&mut s);
        s.hear(Heard::Shown(lesson("b")));
        s.hear(Heard::TakenBack("b".into()));
        s.save(&store, true);
        let mut again = ShownFaces::new(&store);
        settle(&mut again);
        assert_eq!((again.count(), again.lessons()), (1, s.lessons()));
        again.forget();
        again.save(&store, true);
        let mut third = ShownFaces::new(&store);
        settle(&mut third);
        assert_eq!(third.count(), 0);
        // Damaged: set aside, and it goes on.
        store.flush();
        std::fs::write(dir.path().join("learned/faces.json"), b"{oops").unwrap();
        let mut fourth = ShownFaces::new(&store);
        settle(&mut fourth);
        store.flush();
        assert_eq!(fourth.count(), 0);
        assert!(dir.path().join("learned/faces-damaged.json").is_file());
    }
}
