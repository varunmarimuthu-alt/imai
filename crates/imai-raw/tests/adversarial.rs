// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hand-built hostile files for holes found in the independent audit of Part 2: inputs
//! that are tiny but would make a parser loop for hours or allocate gigabytes.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::time::{Duration, Instant};

use imai_raw::{Orientation, inspect};

/// Runs `f` on a thread and fails if it does not finish within `limit`.
fn within<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| panic!("did not finish within {limit:?}"))
}

/// A CIFF (CRW) file whose root heap has 512 entries, each declaring the root heap itself
/// as a sub-heap. Without a global budget the walk visits 512^5 entries.
fn crw_self_referencing_heaps() -> Vec<u8> {
    let n: u16 = 512;
    let heap_len = 2 + usize::from(n) * 10 + 4;
    let mut f = b"II".to_vec();
    f.extend_from_slice(&26u32.to_le_bytes());
    f.extend_from_slice(b"HEAPCCDR");
    f.resize(26, 0);
    f.extend_from_slice(&n.to_le_bytes());
    for _ in 0..n {
        f.extend_from_slice(&0x2800u16.to_le_bytes()); // sub-heap, value in the heap
        f.extend_from_slice(&u32::try_from(heap_len).unwrap().to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes()); // offset 0: the root heap again
    }
    f.extend_from_slice(&0u32.to_le_bytes()); // directory at heap offset 0
    f
}

#[test]
fn crw_heap_cycles_finish_quickly() {
    let f = crw_self_referencing_heaps();
    let i = within(Duration::from_secs(10), move || {
        let t = Instant::now();
        let r = inspect(&f).map(|i| i.format);
        (r.ok(), t.elapsed())
    });
    assert_eq!(i.0, Some(imai_raw::Format::Crw));
    assert!(i.1 < Duration::from_secs(2), "took {:?}", i.1);
}

/// A real 16 × 16 JPEG whose frame header is patched to claim `w` × `h` pixels.
fn jpeg_claiming(w: u16, h: u16) -> Vec<u8> {
    let mut j = imai_raw::fixtures::jpeg(16, 16);
    let sof = j.windows(2).position(|m| m == [0xFF, 0xC0]).unwrap();
    j[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
    j[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
    j
}

#[test]
fn huge_jpeg_headers_are_refused_before_allocating() {
    // 30000 × 30000 × 3 bytes would be 2.7 GB for a 100-byte file.
    let j = jpeg_claiming(30_000, 30_000);
    let err = imai_raw::decode::decode_jpeg(&j, Orientation::NORMAL, None).unwrap_err();
    assert!(err.to_string().contains("too large"), "{err}");
    // A fitted decode of the same header is scaled in the DCT domain first, but still refused:
    // the header alone cannot be trusted.
    let err = imai_raw::decode::decode_jpeg(&j, Orientation::NORMAL, Some((256, 256)));
    assert!(err.is_err());
}

#[test]
fn a_damaged_preview_falls_back_to_the_next_image() {
    let mut f = imai_raw::fixtures::nef(1, 3);
    let i = inspect(&f).unwrap();
    let p = i.preview.clone().unwrap();
    // Damage its first Huffman table (counts summing past 256): the frame header still
    // reads, so it is chosen as the preview, but it cannot be decoded.
    let jpeg = &f[p.range.clone()];
    let dht = p.range.start + jpeg.windows(2).position(|m| m == [0xFF, 0xC4]).unwrap();
    f[dht + 5..dht + 21].fill(0xFF);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("damaged.nef");
    std::fs::write(&path, &f).unwrap();
    let raw = imai_raw::RawFile::open(&path).unwrap();
    let bytes = raw.preview_bytes().unwrap();
    assert!(imai_raw::decode::decode_jpeg(bytes, Orientation::NORMAL, None).is_err());
    let img = raw.decode_preview(None).unwrap();
    assert!(img.width < p.width, "fell back to a smaller embedded image");
}
