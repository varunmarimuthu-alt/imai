// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writes one synthetic file per container into a folder (for fuzz seeds and manual checks).
//!
//! `cargo run -p imai-raw --example gen_fixtures --features fixtures -- <folder>`

use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let dir = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("fixtures"), PathBuf::from);
    std::fs::create_dir_all(&dir)?;
    for (_, name, bytes) in imai_raw::fixtures::all()
        .into_iter()
        .chain(imai_raw::fixtures::extra())
    {
        std::fs::write(dir.join(name), bytes)?;
    }
    Ok(())
}
