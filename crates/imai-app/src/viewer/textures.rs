// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The textures kept on the graphics card.

use std::collections::HashMap;

use egui::TextureHandle;

use crate::pipeline::{Key, Level};

/// Uploaded textures, least recently used dropped first.
#[derive(Default)]
pub(super) struct Textures {
    pub(super) map: HashMap<Key, (TextureHandle, u64)>,
    tick: u64,
    counts: [usize; 3],
}

pub(super) fn level_index(l: Level) -> usize {
    match l {
        Level::Thumb => 0,
        Level::Screen => 1,
        Level::Full => 2,
    }
}

impl Textures {
    pub(super) fn get(&mut self, key: Key) -> Option<TextureHandle> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(&key).map(|(h, used)| {
            *used = t;
            h.clone()
        })
    }

    pub(super) fn insert(&mut self, key: Key, h: TextureHandle) {
        self.tick += 1;
        if self.map.insert(key, (h, self.tick)).is_none() {
            self.counts[level_index(key.1)] += 1;
        }
        // Kept on the GPU: plenty of thumbnails, a few screen previews, two full ones. Only
        // the inserted level is checked, and only when over its limit.
        let max = match key.1 {
            Level::Thumb => 800,
            Level::Screen => 8,
            Level::Full => 2,
        };
        while self.counts[level_index(key.1)] > max {
            let oldest = self
                .map
                .iter()
                .filter(|(k, _)| k.1 == key.1 && **k != key)
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| *k);
            let Some(k) = oldest else { break };
            self.map.remove(&k);
            self.counts[level_index(key.1)] -= 1;
        }
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.counts = [0; 3];
    }
}
