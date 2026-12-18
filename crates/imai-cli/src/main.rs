// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `imai-cli`: command-line tools for Imai. Part 1 only reports its version.

#![forbid(unsafe_code)]

use std::io::Write;

const USAGE: &str = "imai-cli - command-line tools for Imai

Usage:
  imai-cli --version   print the version
  imai-cli --help      print this help

More commands arrive in later parts.";

fn main() -> anyhow::Result<()> {
    let arg = std::env::args().nth(1);
    let mut out = std::io::stdout().lock();
    match arg.as_deref() {
        Some("--version" | "-V") => writeln!(out, "imai-cli {}", env!("CARGO_PKG_VERSION"))?,
        None | Some("--help" | "-h") => writeln!(out, "{USAGE}")?,
        Some(other) => anyhow::bail!("unknown argument {other:?}\n\n{USAGE}"),
    }
    Ok(())
}
