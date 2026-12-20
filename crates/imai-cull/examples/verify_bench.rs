// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Measures what verification costs: saving N Z 8-sized keepers (30 MB) with verified copies
//! against the same copies without hashing or read-back. Target (Part 3 addendum): verified at
//! most 1.5x unverified on a local SSD.
//!
//! `cargo run --release -p imai-cull --features test-hooks --example verify_bench -- [N] [DIR]`
//!
//! Dev tool: writes its sources and copies under DIR (default: the system temp folder) and
//! deletes them afterwards. Listed in SECURITY.md.

#![allow(
    clippy::print_stdout, // a command-line dev tool
    clippy::similar_names,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::path::{Path, PathBuf};
use std::time::Instant;

use imai_cull::{GuardedWriter, Job, save_keepers};

const SIZE: usize = 30 * 1024 * 1024;
const SOURCES: usize = 20;

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(200);
    let base = args.next().map_or_else(std::env::temp_dir, PathBuf::from);
    let root = tempfile::tempdir_in(&base).unwrap();
    let card = root.path().join("card");
    std::fs::create_dir(&card).unwrap();
    // 20 distinct 30 MB sources, each saved n/20 times under different names.
    let srcs: Vec<PathBuf> = (0..SOURCES)
        .map(|i| {
            let p = card.join(format!("DSC_{i:04}.NEF"));
            let body: Vec<u8> = (0..SIZE)
                .map(|k| ((k as u64).wrapping_mul(0x9E37_79B9) >> (i % 7 + 3)) as u8)
                .collect();
            std::fs::write(&p, body).unwrap();
            p
        })
        .collect();

    let run = |label: &str, verify: bool| {
        let out = root.path().join(label);
        let w = GuardedWriter::new(&card, &out).unwrap();
        let jobs: Vec<Job> = (0..n)
            .map(|k| Job {
                src: srcs[k % SOURCES].clone(),
                dest: Path::new("Picks").join(format!("K{k:04}.NEF")),
            })
            .collect();
        let t = Instant::now();
        if verify {
            let report = save_keepers(&w, &jobs, || false);
            assert_eq!(report.copied.len(), n);
        } else {
            for j in &jobs {
                w.copy_file_unverified(&j.src, &j.dest).unwrap();
            }
        }
        let secs = t.elapsed().as_secs_f64();
        std::fs::remove_dir_all(&out).unwrap();
        secs
    };
    let plain = run("plain", false);
    let verified = run("verified", true);
    let mb = (n * SIZE) as f64 / 1e6;
    println!(
        "{n} keepers x 30 MB: unverified {plain:.1} s ({:.0} MB/s), verified {verified:.1} s ({:.0} MB/s), ratio {:.2}",
        mb / plain,
        mb / verified,
        verified / plain
    );
}
