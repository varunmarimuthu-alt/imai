// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is done to each decoded screen preview (1600 × 1067): grey, sharpness at the focus
//! point and across the frame, and the clipped shares. Target: under 20 ms (checked in CI).

#![allow(missing_docs, clippy::many_single_char_names)] // c, w, h, b, s: the usual names

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

fn bench(c: &mut Criterion) {
    let (w, h) = (1600usize, 1067usize);
    // Detail-like content: a fixed pattern of strokes and a little noise.
    let mut s = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let grey: Vec<u8> = (0..w * h)
        .map(|i| {
            let stroke = if (i % w) % 37 < 2 || (i / w) % 29 < 2 {
                90
            } else {
                0
            };
            #[allow(clippy::cast_possible_truncation)] // 0..=255
            let n = (rnd() % 12) as u8;
            100u8.saturating_add(stroke).saturating_add(n)
        })
        .collect();
    let mut g = c.benchmark_group("sharpness");
    // Everything done to a decoded preview: grey, sharpness (focus point and whole frame)
    // and the clipped shares. The JPEG decode before it is benchmarked in imai-raw.
    let rgb: Vec<u8> = grey
        .iter()
        .flat_map(|&v| [v, v.saturating_add(3), v])
        .collect();
    g.bench_function("preview_1600", |b| {
        b.iter(|| {
            let grey = imai_vision::grey_from_rgb(black_box(&rgb));
            let s = imai_vision::sharpness(&grey, w, h, Some((0.5, 0.4, 0.1, 0.1)));
            (s, imai_vision::overlay::clipped_shares(black_box(&rgb)))
        });
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
