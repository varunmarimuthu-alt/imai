// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The real decoder behind the pipeline: imai-raw's embedded previews, oriented, scaled and
//! turned into RGBA on a worker thread.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use imai_raw::{RawFile, ReadMode, RgbImage};

use crate::pipeline::{Cancel, Decode, Decoded, Level, histograms};

/// Longest side of a filmstrip thumbnail, in pixels.
pub const THUMB_PX: u32 = 256;
/// Longest side of a screen preview, in pixels: sharp at fit on a 2560-wide display.
pub const SCREEN_PX: u32 = 2560;

/// The message shown when the card has gone.
pub const CARD_REMOVED: &str = "Card removed. Put it back to continue.";

/// Decodes photos by id from imai-raw.
pub struct RawDecoder {
    paths: Arc<RwLock<Vec<PathBuf>>>,
    root: PathBuf,
    mode: ReadMode,
}

impl RawDecoder {
    /// A decoder for the photos at `paths` (index = photo id) under `root`, read with `mode`
    /// (copied into memory from a card, mapped from a fixed disk).
    pub fn new(paths: Arc<RwLock<Vec<PathBuf>>>, root: PathBuf, mode: ReadMode) -> Self {
        Self { paths, root, mode }
    }
}

impl Decode for RawDecoder {
    fn decode(&self, id: usize, level: Level, cancel: &Cancel) -> Result<Decoded, String> {
        let path = self
            .paths
            .read()
            .map_err(|_| "photo list unavailable".to_owned())?
            .get(id)
            .cloned()
            .ok_or_else(|| "no such photo".to_owned())?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let result = (|| {
            let file = RawFile::open_with(&path, self.mode).map_err(|e| e.to_string())?;
            if cancel.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            let img = match level {
                Level::Thumb => file.decode_thumbnail((THUMB_PX, THUMB_PX)),
                Level::Screen => file.decode_preview(Some((SCREEN_PX, SCREEN_PX))),
                Level::Full => file.decode_preview(None),
            }
            .map_err(|e| e.to_string())?;
            if cancel.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            Ok(to_decoded(&img, level == Level::Screen))
        })();
        result.map_err(|e| {
            // A card pulled out shows as a missing folder, whatever the read error said.
            if !self.root.exists() {
                return CARD_REMOVED.to_owned();
            }
            if e != "cancelled" {
                tracing::warn!(
                    op = "decode_preview",
                    file = %name,
                    level = ?level,
                    error = %e,
                    "preview could not be decoded"
                );
            }
            e
        })
    }
}

/// RGB to RGBA, with histograms for screen previews.
pub fn to_decoded(img: &RgbImage, with_histogram: bool) -> Decoded {
    let mut rgba = Vec::with_capacity(img.pixels.len() / 3 * 4);
    for px in img.pixels.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    let histogram = with_histogram.then(|| Arc::new(histograms(&rgba)));
    Decoded {
        size: [img.width as usize, img.height as usize],
        rgba: Arc::new(rgba),
        histogram,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_fixture_previews_at_each_level() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.nef");
        std::fs::write(&p, imai_raw::fixtures::nef(1, 0)).unwrap();
        let d = RawDecoder::new(
            Arc::new(RwLock::new(vec![p])),
            dir.path().to_path_buf(),
            ReadMode::Mapped,
        );
        for level in Level::ALL {
            let img = d.decode(0, level, &Cancel::default()).unwrap();
            assert_eq!(img.rgba.len(), img.size[0] * img.size[1] * 4, "{level:?}");
            assert_eq!(img.histogram.is_some(), level == Level::Screen);
        }
    }

    #[test]
    fn a_vanished_folder_reads_as_card_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("card");
        std::fs::create_dir(&root).unwrap();
        let p = root.join("a.nef");
        std::fs::write(&p, imai_raw::fixtures::nef(1, 0)).unwrap();
        let d = RawDecoder::new(
            Arc::new(RwLock::new(vec![p])),
            root.clone(),
            ReadMode::Copied,
        );
        std::fs::remove_dir_all(&root).unwrap();
        let e = d.decode(0, Level::Screen, &Cancel::default()).unwrap_err();
        assert_eq!(e, CARD_REMOVED);
    }
}
