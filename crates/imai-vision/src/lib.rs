// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Image analysis for culling: sharpness at the focus point and across the frame, scores
//! normalised per camera, a quality score, bursts and moments, the first and last pass, autopick, and the rules for focus
//! peaking and the clipping view. Pure functions on pixels and times; all of it runs off the
//! UI thread.

#![forbid(unsafe_code)]

pub mod assist;
pub mod autopick;
pub mod bursts;
pub mod clarity;
pub mod keeper;
pub mod overlay;
pub mod quality;
pub mod sharpness;
pub mod taste;

pub use bursts::{
    BURST_GAP_DEFAULT, Frame, Split, group_bursts, moments, rank, seconds, split_moments,
};
pub use sharpness::{
    MEASURE, Measure, Region, Sharpness, focus_region, grey_from_rgb, laplacian_variance, measure,
    normalise, sharpness,
};
