// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole pipeline on arbitrary bytes: format detection, every container, EXIF, maker
//! notes, preview selection and focus mapping.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(i) = imai_raw::inspect(data) {
        for j in &i.images {
            assert!(j.range.end <= data.len());
        }
        if let Some(f) = &i.metadata.focus {
            assert!((0.0..=1.0).contains(&f.x) && (0.0..=1.0).contains(&f.y));
        }
    }
});
