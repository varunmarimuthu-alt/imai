// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Maker notes of every maker. The first byte picks the maker and byte order; the rest is
//! the maker note, embedded in a TIFF whose base is the start of the input.

#![no_main]

use imai_raw::bytes::{Bytes, Endian};
use imai_raw::model::Metadata;
use imai_raw::tiff::{Entry, Magic, Tiff};
use libfuzzer_sys::fuzz_target;

const MAKES: [&str; 6] = ["NIKON CORPORATION", "Canon", "SONY", "FUJIFILM", "OLYMPUS", "PENTAX"];

fuzz_target!(|data: &[u8]| {
    let Some((&sel, _)) = data.split_first() else { return };
    let endian = if sel & 0x80 == 0 { Endian::Little } else { Endian::Big };
    let t = Tiff { data: Bytes::new(data, endian), base: 0, magic: Magic::Tiff, first_ifd: 0 };
    let len = u32::try_from(data.len() - 1).unwrap_or(u32::MAX);
    let e = Entry { tag: 0x927C, typ: 7, count: len, value_at: 1, raw: 1 };
    let mut m = Metadata { make: Some(MAKES[usize::from(sel & 0x7F) % MAKES.len()].into()), ..Metadata::default() };
    let info = imai_raw::makernote::read(&t, &e, &mut m);
    for (r, _, _) in info.previews {
        assert!(r.end <= data.len());
    }
    if let Some(ifd) = t.ifd_at(1) {
        let _ = imai_raw::makernote::read_canon(&t, &ifd, &mut m);
    }
});
