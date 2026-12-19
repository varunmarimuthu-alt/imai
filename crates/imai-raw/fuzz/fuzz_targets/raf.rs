// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! RAF header parsing.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut f = b"FUJIFILMCCD-RAW ".to_vec();
    f.extend_from_slice(data);
    if let Some(r) = imai_raw::raf::parse(&f) {
        if let Some(j) = r.jpeg {
            assert!(j.end <= f.len());
        }
    }
});
