// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `#![deny(unsafe_code)]` in lib.rs can be lifted by any module with `#![allow(unsafe_code)]`.
//! This test keeps the exception to `mmap.rs`, as CLAUDE.md says.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn unsafe_code_is_only_in_the_mmap_module() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.iter().any(|f| f.ends_with("mmap.rs")));
    for file in files {
        if file.ends_with("mmap.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for needle in [
            "allow(unsafe_code)",
            "expect(unsafe_code)",
            "unsafe {",
            "unsafe fn",
            "unsafe impl",
        ] {
            assert!(
                !text.contains(needle),
                "{} contains `{needle}`; unsafe code belongs in mmap.rs only",
                file.display()
            );
        }
    }
}
