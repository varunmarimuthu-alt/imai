// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The MRW container parser.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut f = b"\0MRM".to_vec();
    f.extend_from_slice(data);
    if let Some(r) = imai_raw::mrw::ttw(&f) {
        assert!(r.end <= f.len());
    }
});
