// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hand-built hostile files for holes found in the independent audit of Part 2: inputs
//! that are tiny but would make a parser loop for hours or allocate gigabytes.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::time::{Duration, Instant};

use imai_raw::inspect;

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
