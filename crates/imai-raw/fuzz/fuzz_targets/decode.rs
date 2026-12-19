// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Preview decoding: JPEG decode, DCT scaling, resizing and orientation. The first byte picks
//! the orientation and target size.

#![no_main]

use imai_raw::Orientation;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&sel, jpeg)) = data.split_first() else { return };
    let o = Orientation::from_exif(u32::from(sel % 8) + 1);
    let fit = if sel & 0x80 == 0 { None } else { Some((u32::from(sel & 0x3F) + 1, 32)) };
    if let Ok(img) = imai_raw::decode::decode_jpeg(jpeg, o, fit) {
        assert_eq!(img.pixels.len(), img.width as usize * img.height as usize * 3);
    }
});
