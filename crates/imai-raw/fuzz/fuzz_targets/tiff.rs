// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! TIFF header, IFD chains and every value accessor.

#![no_main]

use imai_raw::bytes::{Bytes, Endian};
use imai_raw::tiff::Tiff;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(t) = Tiff::parse(Bytes::new(data, Endian::Little), 0) else { return };
    for ifd in t.chain() {
        for e in &ifd.entries {
            let _ = t.value_bytes(e);
            let _ = t.text(e);
            for i in 0..e.count.min(8) {
                let _ = t.uint(e, i);
                let _ = t.int(e, i);
                let _ = t.real(e, i);
            }
            if let Some(off) = t.uint(e, 0) {
                let _ = t.chain_from(off);
            }
        }
    }
});
