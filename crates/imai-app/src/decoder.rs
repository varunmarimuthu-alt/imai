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
/// Longest side of a full preview, in pixels: the largest texture the renderer asks the GPU
/// for (egui-wgpu requests `max_texture_dimension_2d: 8192`). A bigger texture is refused by the
/// GPU and stops the app, and many cameras embed larger previews (Nikon Z 8 and Z 9: 8256 ×
/// 5504), so those are scaled to fit; the loupe still lays them out at their true size, so
/// 100 % stays 100 %, a touch softer.
pub const FULL_PX: u32 = 8192;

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
            let file = RawFile::open_with(&path, self.mode).map_err(|e| describe(&e))?;
            if cancel.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            let img = match level {
                Level::Thumb => file.decode_thumbnail((THUMB_PX, THUMB_PX)),
                Level::Screen => file.decode_preview(Some((SCREEN_PX, SCREEN_PX))),
                Level::Full => file.decode_preview(Some((FULL_PX, FULL_PX))),
            }
            .map_err(|e| describe(&e))?;
            if cancel.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            to_decoded(&img, level == Level::Screen)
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

/// An imai-raw error for the user and the log, without the file's full path (docs/LOGGING.md:
/// paths name the user's folders; the log records the file name separately).
pub fn describe(e: &imai_raw::RawError) -> String {
    match e {
        imai_raw::RawError::Io { source, .. } => format!("cannot read the file: {source}"),
        other => other.to_string(),
    }
}

/// RGB to egui's image, with histograms for screen previews (on the worker).
///
/// # Errors
/// If the pixel count does not match the size (egui would stop the app on such an image).
pub fn to_decoded(img: &RgbImage, with_histogram: bool) -> Result<Decoded, String> {
    let size = [img.width as usize, img.height as usize];
    let pixels: Vec<egui::Color32> = img
        .pixels
        .as_chunks::<3>()
        .0
        .iter()
        .map(|px| egui::Color32::from_rgb(px[0], px[1], px[2]))
        .collect();
    if pixels.len() != size[0] * size[1] {
        return Err(format!(
            "preview has {} pixels for {} × {}",
            pixels.len(),
            size[0],
            size[1]
        ));
    }
    let image = egui::ColorImage::new(size, pixels);
    let histogram = with_histogram.then(|| Arc::new(histograms(image.as_raw())));
    Ok(Decoded {
        size,
        image: Arc::new(image),
        histogram,
    })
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
            assert_eq!(
                img.image.pixels().len(),
                img.size[0] * img.size[1],
                "{level:?}"
            );
            assert_eq!(img.image.resolution(), img.size, "{level:?}");
            assert_eq!(img.histogram.is_some(), level == Level::Screen);
        }
    }

    #[test]
    fn full_previews_fit_the_largest_texture_the_gpu_takes() {
        // Regression: a full preview wider than 8192 px (Nikon Z 8: 8256) became a texture
        // the GPU refuses, which stops the app. Close-up is open by default, so the full
        // preview of the first photo is decoded as soon as a folder opens.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("WIDE.JPG");
        std::fs::write(&p, imai_raw::fixtures::jpeg(8300, 16)).unwrap();
        let d = RawDecoder::new(
            Arc::new(RwLock::new(vec![p])),
            dir.path().to_path_buf(),
            ReadMode::Mapped,
        );
        let img = d.decode(0, Level::Full, &Cancel::default()).unwrap();
        assert!(img.size[0] <= FULL_PX as usize, "{:?}", img.size);
    }

    #[test]
    fn read_errors_do_not_carry_the_full_path() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("private-folder").join("a.nef");
        let d = RawDecoder::new(
            Arc::new(RwLock::new(vec![p])),
            dir.path().to_path_buf(),
            ReadMode::Mapped,
        );
        let e = d.decode(0, Level::Screen, &Cancel::default()).unwrap_err();
        assert!(!e.contains("private-folder"), "{e}");
        assert!(e.starts_with("cannot read the file"), "{e}");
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
