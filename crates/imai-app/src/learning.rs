// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What Imai has learned from the names the user confirmed, for every folder
//! ([`imai_id::learned`]). Kept in Imai's settings folder (`learned/learned.json`, through
//! [`crate::storage`]): names and embeddings, no pictures, file names, places or paths. Nothing
//! leaves the computer, and everything can be forgotten from Settings.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use imai_id::learned::{Learned, Look, Reference};
use serde::{Deserialize, Serialize};

use crate::storage::Store;

const FOLDER: &str = "learned";
const FILE: &str = "learned.json";
const DAMAGED: &str = "learned-damaged.json";

/// One confirmed moment as stored.
#[derive(Serialize, Deserialize)]
struct Stored {
    key: String,
    model: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    scientific: String,
    common: String,
    look: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sure_of: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    references: Vec<Stored>,
}

/// An embedding as text.
pub fn to_text(look: &Look) -> String {
    base64::engine::general_purpose::STANDARD.encode(look.to_bytes())
}

/// An embedding from its text.
pub fn from_text(text: &str) -> Option<Look> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    Look::from_bytes(&bytes)
}

/// Something the user confirmed or took back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// A moment got this name.
    Confirmed(Reference),
    /// A moment's name was taken back.
    TakenBack(String),
}

/// What was learned, and its file.
pub struct Learning {
    learned: Arc<Learned>,
    reading: Option<Receiver<Option<Vec<u8>>>>,
    /// Heard before the file was read.
    waiting: Vec<Heard>,
    dirty: bool,
    saved: Instant,
}

impl Learning {
    /// Starts reading what was learned before.
    pub fn new(store: &Store) -> Self {
        Self {
            learned: Arc::default(),
            reading: Some(store.read_later(Some(FOLDER), FILE)),
            waiting: Vec::new(),
            dirty: false,
            saved: Instant::now(),
        }
    }

    /// What is known now.
    pub fn learned(&self) -> &Arc<Learned> {
        &self.learned
    }

    /// Takes in the file, once read. A damaged one is set aside, not written over.
    pub fn poll(&mut self, store: &Store) {
        let Some(rx) = &self.reading else { return };
        let bytes = match rx.try_recv() {
            Ok(b) => b,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.reading = None;
        let record: Record = match bytes.map(|b| serde_json::from_slice(&b).map_err(|_| b)) {
            Some(Ok(r)) => r,
            Some(Err(damaged)) => {
                tracing::error!(op = "learned", "damaged: set aside, starting anew");
                store.save(Some(FOLDER), DAMAGED, damaged);
                Record::default()
            }
            None => Record::default(),
        };
        self.learned = Arc::new(Learned::new(
            record
                .references
                .into_iter()
                .filter_map(|s| {
                    Some(Reference {
                        look: from_text(&s.look)?,
                        key: s.key,
                        model: s.model,
                        group: s.group,
                        scientific: s.scientific,
                        common: s.common,
                        sure_of: s.sure_of,
                    })
                })
                .collect(),
        ));
        for h in std::mem::take(&mut self.waiting) {
            self.hear(h);
        }
    }

    /// Learns or unlearns one moment.
    pub fn hear(&mut self, h: Heard) {
        if self.reading.is_some() {
            self.waiting.push(h);
            return;
        }
        let l = Arc::make_mut(&mut self.learned);
        match h {
            Heard::Confirmed(r) => {
                l.learn(r);
                self.dirty = true;
            }
            Heard::TakenBack(key) => self.dirty |= l.forget(&key),
        }
    }

    /// Forgets a name, or with `None` everything.
    pub fn forget(&mut self, name: Option<(&str, &str)>) {
        match name {
            Some((group, common)) => Arc::make_mut(&mut self.learned).forget_name(group, common),
            None => self.learned = Arc::default(),
        }
        self.dirty = true;
    }

    /// Writes the file if something changed, not more than every few seconds unless `now`.
    pub fn save(&mut self, store: &Store, now: bool) {
        if !self.dirty || !(now || self.saved.elapsed() > Duration::from_secs(5)) {
            return;
        }
        let record = Record {
            references: self
                .learned
                .references()
                .iter()
                .map(|r| Stored {
                    key: r.key.clone(),
                    model: r.model.clone(),
                    group: r.group.clone(),
                    scientific: r.scientific.clone(),
                    common: r.common.clone(),
                    look: to_text(&r.look),
                    sure_of: r.sure_of.clone(),
                })
                .collect(),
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

    #[test]
    fn a_damaged_file_is_set_aside_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_path_buf()));
        store.save(Some(FOLDER), FILE, b"{\"references\": [half".to_vec());
        let mut l = Learning::new(&store);
        store.flush();
        l.poll(&store);
        l.forget(None);
        l.save(&store, true);
        store.flush();
        let aside = store.load(Some(FOLDER), DAMAGED).unwrap();
        assert_eq!(aside, b"{\"references\": [half");
    }
}
