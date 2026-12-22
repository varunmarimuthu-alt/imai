// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Focus peaking and the clipping view: the rules, on the CPU. The app draws both on the GPU
//! with a shader that applies these same rules to the photo on screen; this module is the
//! reference the shader is tested against, and measures clipping for the last pass.

/// Peaking sensitivity: how strong an edge must be to light up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Sensitivity {
    /// Only the crispest edges.
    Low,
    /// The default.
    #[default]
    Medium,
    /// Softer edges too.
    High,
}

impl Sensitivity {
    /// All of them, in order.
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    /// The squared Sobel gradient (grey levels on the 3 × 3-blurred image, as in
    /// [`crate::Measure::Tenengrad`]) above which a pixel is an edge.
    pub fn threshold(self) -> f32 {
        match self {
            Self::Low => 1600.0,
            Self::Medium => 900.0,
            Self::High => 400.0,
        }
    }

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
}

/// A channel at or above this (of 255) is blown.
pub const HIGHLIGHT: u8 = 252;
/// A pixel whose channels are all at or below this (of 255) is blocked.
pub const SHADOW: u8 = 3;

/// What the clipping view shows at a pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clip {
    /// Nothing.
    None,
    /// A blown channel.
    Highlight,
    /// Blocked shadow.
    Shadow,
}

/// The clipping rule for one RGB pixel.
pub fn clip(rgb: [u8; 3]) -> Clip {
    if rgb.iter().any(|&c| c >= HIGHLIGHT) {
        Clip::Highlight
    } else if rgb.iter().all(|&c| c <= SHADOW) {
        Clip::Shadow
    } else {
        Clip::None
    }
}

/// Shares (0–1) of an RGB image (3 bytes a pixel) that are blown and blocked.
pub fn clipped_shares(rgb: &[u8]) -> (f64, f64) {
    let px = rgb.as_chunks::<3>().0;
    if px.is_empty() {
        return (0.0, 0.0);
    }
    let (mut hi, mut lo) = (0usize, 0usize);
    for p in px {
        match clip(*p) {
            Clip::Highlight => hi += 1,
            Clip::Shadow => lo += 1,
            Clip::None => {}
        }
    }
    #[allow(clippy::cast_precision_loss)] // pixel counts
    let n = px.len() as f64;
    #[allow(clippy::cast_precision_loss)]
    (hi as f64 / n, lo as f64 / n)
}

/// The peaking mask of an 8-bit grey image: true where the squared gradient of the 3 × 3-blurred
/// image is above `s`'s threshold. Borders are never edges.
#[allow(clippy::many_single_char_names)] // w, h, x, y
pub fn peaking_mask(grey: &[u8], w: usize, h: usize, s: Sensitivity) -> Vec<bool> {
    let mut out = vec![false; w * h];
    if w < 5 || h < 5 || grey.len() < w * h {
        return out;
    }
    let t = f64::from(s.threshold());
    let region = crate::Region {
        x0: 0,
        y0: 0,
        x1: w,
        y1: h,
    };
    crate::sharpness::each_pixel(grey, w, h, region, crate::Measure::Tenengrad, |x, y, v| {
        if v > t {
            out[y * w + x] = true;
        }
    });
    out
}
