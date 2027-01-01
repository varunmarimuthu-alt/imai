// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Offline wildlife identification, as suggestions only.
//!
//! One image embedding per photo (`BioCLIP` 2) does two jobs: a router names the group (bird,
//! mammal, reptile, amphibian, butterfly, moth, other insect, other animal, no animal), then the
//! group's species list names the species (top 3). Insects other than butterflies stop at their
//! order. Places shift the odds softly and never rule a species out. Nothing here writes outside
//! Imai's own model folder, and nothing goes on the network unless a caller turns on the
//! `online` feature and the user opts in.
//!
//! The pieces, in the order a photo meets them: [`pack`] (what is installed, checked by
//! SHA-256), [`image`] (crops and model inputs, matching Pillow), [`detector`] (`MegaDetector`),
//! [`engine`] (subject, route, species, status), [`places`] and [`lists`] (where, and what is
//! expected there), [`moments`] (frames of a moment decide together), [`second`] (what an opt-in
//! second opinion is worth), [`learned`] (what the user has confirmed before), [`workflow`] (a culled list in, names out) and [`embeddings`] (kept
//! for search).

#![forbid(unsafe_code)]

/// The `tracing` target of the app's culling log (see its `logging` module): each message is one
/// JSON object.
pub const CULL_LOG: &str = "imai::cull";

#[cfg(feature = "online")]
pub mod ai;
pub mod csv;
pub mod detector;
#[cfg(feature = "online")]
pub mod download;
pub mod embeddings;
pub mod engine;
pub mod faces;
pub mod head;
pub mod image;
pub mod learned;
pub mod lists;
pub mod locality;
pub mod model;
pub mod moments;
pub mod npy;
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod own_files;
pub mod pack;
pub mod photo;
pub mod places;
pub mod regions;
pub mod reserves;
pub mod search;
pub mod seasons;
pub mod second;
pub mod taxonomy;
#[cfg(feature = "online")]
pub mod updates;
pub mod workflow;

pub use engine::{Engine, EngineConfig, Guess, Identification, Status};
pub use pack::{Group, Pack};

/// What can go wrong.
#[derive(Debug, thiserror::Error)]
pub enum IdError {
    /// The model pack is missing, incomplete, damaged or not one this version reads.
    #[error("model pack: {0}")]
    Pack(String),
    /// A model failed to load or run.
    #[error("model: {0}")]
    Model(String),
    /// The opt-in network request failed (the caller falls back to offline lists).
    #[error("network: {0}")]
    Network(String),
    /// Reading or writing Imai's own model folder failed.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}
