// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Each photo's image embedding, kept in memory for the session so photos can later be found
//! by a description or by another photo. Never written to disk here.

use std::collections::HashMap;

/// Embeddings by photo key (the photo's path within its folder).
#[derive(Debug, Default, Clone)]
pub struct EmbeddingStore {
    by_photo: HashMap<String, (Vec<f32>, bool)>,
}

impl EmbeddingStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps a photo's embedding; `shared` when it came from another frame of its moment.
    pub fn insert(&mut self, photo: &str, embedding: Vec<f32>, shared: bool) {
        if !embedding.is_empty() {
            self.by_photo.insert(photo.to_owned(), (embedding, shared));
        }
    }

    /// A photo's embedding, and whether it was shared.
    pub fn get(&self, photo: &str) -> Option<(&[f32], bool)> {
        self.by_photo.get(photo).map(|(e, s)| (e.as_slice(), *s))
    }

    /// How many photos.
    pub fn len(&self) -> usize {
        self.by_photo.len()
    }

    /// Whether empty.
    pub fn is_empty(&self) -> bool {
        self.by_photo.is_empty()
    }

    /// Photos most like `query` (a normalised embedding), best first, by cosine similarity.
    pub fn search(&self, query: &[f32], limit: usize) -> Vec<(String, f32)> {
        let mut hits: Vec<(String, f32)> = self
            .by_photo
            .iter()
            .filter(|(_, (e, _))| e.len() == query.len())
            .map(|(k, (e, _))| (k.clone(), e.iter().zip(query).map(|(a, b)| a * b).sum()))
            .collect();
        hits.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        hits.truncate(limit);
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_closest() {
        let mut s = EmbeddingStore::new();
        s.insert("a.NEF", vec![1.0, 0.0], false);
        s.insert("b.NEF", vec![0.0, 1.0], true);
        s.insert("c.NEF", Vec::new(), false);
        assert_eq!(s.len(), 2);
        assert_eq!(s.search(&[0.6, 0.8], 1)[0].0, "b.NEF");
        assert_eq!(s.get("b.NEF").map(|g| g.1), Some(true));
    }
}
