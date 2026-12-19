// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The CRW container parser.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut f = b"II\x1a\0\0\0HEAPCCDR".to_vec();
    f.extend_from_slice(data);
    if let Some(c) = imai_raw::crw::parse(&f) {
        for r in c.jpegs {
            assert!(r.end <= f.len());
        }
    }
});
