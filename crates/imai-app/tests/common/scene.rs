// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Photos of a pretend animal, sharp or spoiled on purpose.

#![allow(dead_code, clippy::unwrap_used)]

use imai_raw::fixtures::{Endian, Spec, Val, tiff, with_exif};

const W: usize = 640;
const H: usize = 480;

/// Slanted blocks of random grey; the middle half, where the pretend animal is found, and a little
/// more above and to its left, where its pretend head can be, smeared or out of focus.
pub(crate) fn photo(spoil: &str, seed: u32) -> Vec<u8> {
    let mut s = seed;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f32::from(u8::try_from(s >> 24).unwrap()) * 0.8 + 20.0
    };
    let cells: Vec<f32> = (0..W / 16 * (H / 16)).map(|_| next()).collect();
    let at = |x: usize, y: usize| {
        let (u, v) = ((x + y / 2) % W, (y + (W - x) / 2) % H);
        cells[v / 16 * (W / 16) + u / 16]
    };
    let around: Vec<(isize, isize)> = match spoil {
        "smeared" => (-8..=8).map(|d| (d, 0)).collect(),
        "soft" => (-6isize..=6)
            .flat_map(|y| (-6isize..=6).map(move |x| (x, y)))
            .filter(|(x, y)| x * x + y * y <= 36)
            .collect(),
        _ => vec![(0, 0)],
    };
    let mut rgb = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for x in 0..W {
            let animal = (W * 3 / 16..W * 3 / 4).contains(&x) && (H / 8..H * 3 / 4).contains(&y);
            let v = if animal {
                let sum: f32 = around
                    .iter()
                    .map(|(dx, dy)| at(x.saturating_add_signed(*dx), y.saturating_add_signed(*dy)))
                    .sum();
                #[allow(clippy::cast_precision_loss)]
                let n = around.len() as f32;
                sum / n
            } else {
                at(x, y)
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            rgb.extend([v as u8; 3]);
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
        .encode(
            &rgb,
            u32::try_from(W).unwrap(),
            u32::try_from(H).unwrap(),
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    out.into_inner()
}

/// The same photo, taken `ms` milliseconds after six in the morning (below a minute).
pub(crate) fn taken_at(jpeg: &[u8], ms: u32) -> Vec<u8> {
    let exif = Spec::default()
        .with(
            0x9003,
            Val::Ascii(format!(
                "2026:12:20 {:02}:{:02}:{:02}",
                6 + ms / 3_600_000,
                ms / 60_000 % 60,
                ms / 1000 % 60
            )),
        )
        .with(0x9291, Val::Ascii(format!("{:03}", ms % 1000)));
    let camera = Spec::default()
        .with(0x010F, Val::Ascii("NIKON CORPORATION".into()))
        .with(0x0110, Val::Ascii("NIKON Z 8".into()))
        .with(0x8769, Val::Ifd(Box::new(exif)));
    with_exif(jpeg, &tiff(Endian::Little, 42, &[camera]))
}
