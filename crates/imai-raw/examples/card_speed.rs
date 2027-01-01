// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! How much of each photo is read from a card, and that it says the same as a whole read:
//! `cargo run --release -p imai-raw --example card_speed -- <files>`.

#![allow(clippy::print_stdout)] // a report for the terminal

use imai_raw::{RawFile, ReadMode};

fn main() {
    for path in std::env::args_os().skip(1).map(std::path::PathBuf::from) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = name.unwrap_or_default();
        let whole = RawFile::open_with(&path, ReadMode::Mapped);
        let parts = RawFile::open_with(&path, ReadMode::Copied);
        let (Ok(whole), Ok(parts)) = (whole, parts) else {
            println!("{name}: not read");
            continue;
        };
        let same = format!("{:?}", whole.inspection()) == format!("{:?}", parts.inspection())
            && whole.preview_bytes() == parts.preview_bytes()
            && whole.thumbnail_bytes() == parts.thumbnail_bytes();
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        println!(
            "{name}: {} KB of {} KB for its pictures, {}",
            parts.held() / 1024,
            size / 1024,
            if same { "the same" } else { "DIFFERENT" }
        );
    }
}
