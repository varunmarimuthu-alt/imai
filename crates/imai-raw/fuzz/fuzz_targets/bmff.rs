// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! CR3 box parsing. Inputs are forced to start like a CR3 so the fuzzer explores the boxes.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut f = b"\0\0\0\x18ftypcrx \0\0\0\x01crx isom".to_vec();
    f.extend_from_slice(data);
    if let Some(c) = imai_raw::bmff::parse(&f) {
        for r in c.cmt.iter().flatten().chain(c.track_samples.iter()).chain(c.preview.iter()).chain(c.thumbnail.iter()) {
            assert!(r.start <= r.end && r.end <= f.len());
        }
    }
    let _ = imai_raw::bmff::parse(data);
});
