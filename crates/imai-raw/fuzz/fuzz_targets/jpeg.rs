// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! JPEG marker walking.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut f = vec![0xFF, 0xD8, 0xFF];
    f.extend_from_slice(data);
    if let Some(i) = imai_raw::jpeg::info(&f) {
        if let Some(at) = i.exif_at {
            assert!(at <= f.len());
        }
    }
});
