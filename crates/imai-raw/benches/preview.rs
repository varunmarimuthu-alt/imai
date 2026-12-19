// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Preview benchmarks on a Z8-sized synthetic NEF (8256 × 5504 embedded JPEG, ~45 MB file).
//!
//! - `extract`: open + inspect + locate the largest preview and copy its bytes out (the
//!   < 15 ms target);
//! - `decode_1920`: decode that preview fitted to 1920 × 1280 (DCT-scaled);
//! - `decode_thumb_320`: a 320-pixel thumbnail.
//!
//! Run: `cargo bench -p imai-raw --bench preview`.

#![allow(clippy::unwrap_used, missing_docs)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use imai_raw::RawFile;

fn bench(c: &mut Criterion) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("z8.nef");
    std::fs::write(&path, imai_raw::fixtures::big_nef()).unwrap();

    let mut g = c.benchmark_group("z8_nef");
    g.bench_function("extract", |b| {
        b.iter(|| {
            let f = RawFile::open(black_box(&path)).unwrap();
            // Copy the JPEG out, as a caller handing it to a decoder thread would: taking only
            // the slice's length would never touch the mapped pages.
            black_box(f.preview_bytes().unwrap().to_vec())
        });
    });
    let f = RawFile::open(&path).unwrap();
    assert_eq!(
        f.inspection().preview.as_ref().map(|p| (p.width, p.height)),
        Some((8256, 5504))
    );
    g.sample_size(20);
    g.bench_function("decode_1920", |b| {
        b.iter(|| black_box(f.decode_preview(Some((1920, 1280))).unwrap()));
    });
    g.bench_function("decode_thumb_320", |b| {
        b.iter(|| black_box(f.decode_thumbnail((320, 320)).unwrap()));
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
