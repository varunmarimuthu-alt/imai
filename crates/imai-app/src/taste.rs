// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the user keeps and rejects, for Autopick ([`imai_vision::taste`]) and for the star
//! ([`imai_vision::keeper`]). Every decision they
//! make is learned from, in every folder, while they cull. Kept in Imai's settings folder
//! (`learned/culling.json`, through [`crate::storage`]): measurements and decisions, no
//! pictures, file names, places or paths. Nothing leaves the computer.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use imai_vision::keeper::Keeper;
use imai_vision::taste::{Example, Taste};
use serde::{Deserialize, Serialize};

use crate::storage::Store;

const FOLDER: &str = "learned";
const FILE: &str = "culling.json";
const DAMAGED: &str = "culling-damaged.json";
/// The most decisions kept: the oldest folders go first, so it follows a changing taste.
const MOST: usize = 12_000;
const SAVE_EVERY: Duration = Duration::from_secs(20);
/// Changed when the measurements behind the examples change.
const MEASURE: u32 = 3;

/// A folder's decisions.
#[derive(Clone, Serialize, Deserialize)]
struct Shoot {
    /// The folder, as a number that does not tell its name.
    key: String,
    examples: Vec<Example>,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// How the photos were measured ([`MEASURE`]).
    #[serde(default)]
    measure: u32,
    shoots: Vec<Shoot>,
}

/// The decisions, and what was learned from them.
pub struct Tastes {
    shoots: Vec<Shoot>,
    taste: Option<Taste>,
    keeper: Option<Keeper>,
    reading: Option<Receiver<Option<Vec<u8>>>>,
    learning: Option<Receiver<(Option<Taste>, Option<Keeper>)>>,
    /// Changed since it was last learned from.
    stale: bool,
    dirty: bool,
    saved: Instant,
    /// Counts what was learned.
    pub generation: u64,
    /// The decisions in the open folder when everything was forgotten: not learned again.
    forgotten: Option<(String, Vec<Example>)>,
}

impl Tastes {
    /// Starts reading what was kept before.
    pub fn new(store: &Store) -> Self {
        Self {
            shoots: Vec::new(),
            taste: None,
            keeper: None,
            reading: Some(store.read_later(Some(FOLDER), FILE)),
            learning: None,
            stale: false,
            dirty: false,
            saved: Instant::now(),
            generation: 0,
            forgotten: None,
        }
    }

    /// What was learned, once there is enough.
    pub fn taste(&self) -> Option<&Taste> {
        self.taste.as_ref()
    }

    /// Which frame of a moment the user keeps, once there is enough to learn it from.
    pub fn keeper(&self) -> Option<&Keeper> {
        self.keeper.as_ref()
    }

    /// Decisions known: kept, and all.
    pub fn known(&self) -> (usize, usize) {
        let all = self.shoots.iter().flat_map(|s| &s.examples);
        (all.clone().filter(|e| e.kept).count(), all.count())
    }

    /// Whether the earlier decisions are there.
    pub fn is_read(&self) -> bool {
        self.reading.is_none()
    }

    /// Takes in the file and what was learned. Learns again, on a thread of its own, when there
    /// is something new.
    pub fn poll(&mut self, store: &Store, repaint: impl FnOnce() + Send + 'static) {
        if let Some(rx) = &self.reading {
            let bytes = match rx.try_recv() {
                Ok(b) => b,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            self.reading = None;
            let r: Record = match bytes.map(|b| serde_json::from_slice(&b).map_err(|_| b)) {
                Some(Ok(r)) => r,
                Some(Err(damaged)) => {
                    tracing::error!(op = "taste", "damaged: set aside, starting anew");
                    store.save(Some(FOLDER), DAMAGED, damaged);
                    Record::default()
                }
                None => Record::default(),
            };
            // Measured another way, the numbers mean something else. The decisions themselves are
            // with their folders, and learned from again when one is opened.
            if r.measure == MEASURE {
                self.shoots = r.shoots;
            }
            self.stale = !self.shoots.is_empty();
        }
        if let Some(rx) = &self.learning {
            match rx.try_recv() {
                Ok((t, k)) => {
                    if let Some(t) = &t {
                        let line = serde_json::json!({"op": "learning", "decisions": t.from,
                            "covers": t.covers, "right": t.right, "ready": t.is_ready()});
                        tracing::info!(target: crate::logging::CULL_TARGET, "{line}");
                    }
                    if let Some(k) = &k {
                        let line = serde_json::json!({"op": "learning_the_star",
                            "moments": k.moments, "right": k.right, "ready": k.is_ready(),
                            "sharpest_right": k.sharpest_right, "usual": k.usual});
                        tracing::info!(target: crate::logging::CULL_TARGET, "{line}");
                    }
                    (self.taste, self.keeper) = (t, k);
                    self.generation += 1;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.learning = None;
        }
        if !self.stale {
            return;
        }
        self.stale = false;
        let all: Vec<(usize, Example)> = self
            .shoots
            .iter()
            .enumerate()
            .flat_map(|(i, s)| s.examples.iter().map(move |e| (i, *e)))
            .collect();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("imai-taste".into())
            .spawn(move || {
                let _ = tx.send((Taste::learn(&all), Keeper::learn(&all)));
                repaint();
            });
        if spawned.is_ok() {
            self.learning = Some(rx);
        }
    }

    /// The decisions in a folder as they stand now, in place of those known from it.
    pub fn hear(&mut self, key: &str, mut examples: Vec<Example>) {
        if !self.is_read() {
            return;
        }
        if let Some((k, old)) = &self.forgotten
            && k == key
        {
            examples.retain(|e| !old.contains(e));
        }
        let at = self.shoots.iter().position(|s| s.key == key);
        if at.map_or(examples.is_empty(), |i| self.shoots[i].examples == examples) {
            return;
        }
        if let Some(i) = at {
            self.shoots.remove(i);
        }
        if !examples.is_empty() {
            self.shoots.push(Shoot {
                key: key.to_owned(),
                examples,
            });
        }
        while self.shoots.len() > 1 && self.known().1 > MOST {
            self.shoots.remove(0);
        }
        (self.stale, self.dirty) = (true, true);
    }

    /// Forgets every decision. Those in the folder heard last, still open, stay forgotten.
    pub fn forget(&mut self) {
        self.forgotten = self
            .shoots
            .last()
            .map(|s| (s.key.clone(), s.examples.clone()));
        self.shoots.clear();
        (self.taste, self.keeper) = (None, None);
        self.learning = None;
        self.generation += 1;
        (self.stale, self.dirty) = (false, true);
    }

    /// Writes the file if something changed, now and then or `now`.
    pub fn save(&mut self, store: &Store, now: bool) {
        if !self.dirty || !(now || self.saved.elapsed() > SAVE_EVERY) {
            return;
        }
        let record = Record {
            measure: MEASURE,
            shoots: self.shoots.clone(),
        };
        store.save(
            Some(FOLDER),
            FILE,
            serde_json::to_vec(&record).unwrap_or_default(),
        );
        self.dirty = false;
        self.saved = Instant::now();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    /// Someone who keeps what is sharp.
    fn shoot(n: usize) -> Vec<Example> {
        (0..n)
            .map(|i| {
                let sharp = u8::try_from(i * 37 % 101).unwrap();
                let mut look = [50; imai_vision::taste::FEATURES];
                look[0] = sharp;
                Example {
                    look,
                    kept: sharp > 70,
                    moment: i / 4,
                }
            })
            .collect()
    }

    fn settle(t: &mut Tastes, store: &Store) {
        let until = Instant::now() + Duration::from_mins(1);
        loop {
            t.poll(store, || ());
            if t.is_read() && t.learning.is_none() && !t.stale {
                return;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn decisions_add_up_over_folders_and_runs_and_can_be_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_path_buf()));
        let mut t = Tastes::new(&store);
        settle(&mut t, &store);
        t.hear("a", shoot(150));
        settle(&mut t, &store);
        assert!(t.taste().is_none(), "not enough yet");
        t.hear("b", shoot(150));
        settle(&mut t, &store);
        assert!(t.taste().unwrap().is_ready(), "{:?}", t.taste());
        // The same folder again counts once, as it stands now.
        t.hear("b", shoot(160));
        assert_eq!(t.known().1, 310);
        t.save(&store, true);
        store.flush();

        let mut again = Tastes::new(&store);
        settle(&mut again, &store);
        assert_eq!(again.known(), t.known());
        assert!(again.taste().unwrap().is_ready());
        again.forget();
        again.hear("b", shoot(160));
        assert_eq!(again.known(), (0, 0), "the open folder's too");
        again.save(&store, true);
        store.flush();
        let mut empty = Tastes::new(&store);
        settle(&mut empty, &store);
        assert_eq!(empty.known(), (0, 0));
        assert!(empty.taste().is_none());
    }

    #[test]
    fn the_oldest_folders_go_first_and_a_damaged_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_path_buf()));
        store.save(Some(FOLDER), FILE, b"{\"shoots\": [half".to_vec());
        let mut t = Tastes::new(&store);
        settle(&mut t, &store);
        for key in ["a", "b", "c"] {
            t.hear(key, shoot(5000));
        }
        assert_eq!(t.known().1, 10_000);
        assert_eq!(t.shoots[0].key, "b");
        store.flush();
        let aside = store.load(Some(FOLDER), DAMAGED).unwrap();
        assert_eq!(aside, b"{\"shoots\": [half");
    }
}
