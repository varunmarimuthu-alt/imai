// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The X3F container parser.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut f = b"FOVb".to_vec();
    f.extend_from_slice(data);
    if let Some(x) = imai_raw::x3f::parse(&f) {
        for r in x.jpegs {
            assert!(r.end <= f.len());
        }
    }
});
