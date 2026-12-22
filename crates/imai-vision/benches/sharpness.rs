// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sharpness on a screen preview (1600 × 1067): the focus point and the whole frame in one
//! pass. Target: under 20 ms (checked in CI).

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
    g.bench_function("preview_1600", |b| {
        b.iter(|| imai_vision::sharpness(black_box(&grey), w, h, Some((0.5, 0.4, 0.1, 0.1))));
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
