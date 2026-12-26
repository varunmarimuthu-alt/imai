// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Makes pretend NEFs out of a folder of JPEG photos, with the settings from their EXIF, to try
//! the app on RAW files without anybody's real ones. They hold no sensor data.
//!
//! `cargo run -p imai-raw --example wrap_photos --features fixtures -- <photos> <new folder> [pixels]`
//!
//! With a size, their longer side is scaled to it (8256 as from a Z 8).

use std::io::{Cursor, Error};
use std::path::PathBuf;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};
use imai_raw::RawFile;
use imai_raw::fixtures::{Shot, nef_shot};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        return Err(Error::other("two folders are needed"));
    };
    let long: Option<u32> = args.next().and_then(|w| w.to_str()?.parse().ok());
    let to = PathBuf::from(to);
    // Only ever a new folder: nothing is written over.
    std::fs::create_dir(&to)?;
    for e in std::fs::read_dir(from)? {
        let path = e?.path();
        let Ok(raw) = RawFile::open(&path) else {
            continue;
        };
        let bytes = std::fs::read(&path)?;
        let img = image::load_from_memory(&bytes).map_err(Error::other)?;
        let preview = match long {
            Some(n) => encode(&img.resize(n, n, FilterType::Triangle).to_rgb8())?,
            None => encode(&img.to_rgb8())?,
        };
        let small = |n: u32| encode(&DynamicImage::thumbnail(&img, n, n).to_rgb8());
        let nef = nef_shot(preview, small(640)?, small(160)?, &shot(&raw));
        if let Some(name) = path.file_name() {
            std::fs::write(to.join(name).with_extension("NEF"), nef)?;
        }
    }
    Ok(())
}

fn encode(img: &RgbImage) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    img.write_with_encoder(JpegEncoder::new_with_quality(Cursor::new(&mut out), 93))
        .map_err(Error::other)?;
    Ok(out)
}

fn shot(raw: &RawFile) -> Shot {
    let m = raw.metadata();
    let mut s = Shot {
        ev: (0, 1),
        ..Shot::default()
    };
    if let Some(iso) = m.iso.and_then(|i| u16::try_from(i).ok()) {
        s.iso = iso;
    }
    // To the nearest unit in the last place given.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let part = |v: f64, of: u32| ((v * f64::from(of)).round() as u32, of);
    if let Some(v) = m.shutter_s {
        s.shutter = part(v, 1_000_000);
    }
    if let Some(v) = m.aperture {
        s.aperture = part(v, 10);
    }
    if let Some(v) = m.focal_length_mm {
        s.focal = part(v, 1);
    }
    if let Some(l) = &m.lens {
        s.lens.clone_from(l);
    }
    if let Some(t) = &m.captured {
        s.date = format!(
            "{:04}:{:02}:{:02} {:02}:{:02}:{:02}",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        );
        s.subsec = format!("{:03}", t.nanos / 1_000_000);
    }
    s
}
