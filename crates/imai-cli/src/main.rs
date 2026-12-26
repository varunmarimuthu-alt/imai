// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `imai-cli`: command-line tools for Imai.
//!
//! - `imai-cli inspect <file>…` prints everything `imai-raw` reads from each file as JSON
//!   (one object per file, or an array for several). Files are only ever read.
//! - `--histogram` adds the histogram: from the raw data (builds with `--features
//!   full-decode`), otherwise from the embedded JPEG, with `source` saying which and why.
//! - `imai-cli search` says how well photos fit some words (see [`search`]).
//! - `imai-cli models`, `identify` and `accuracy`: wildlife identification (see [`id`]).

#![forbid(unsafe_code)]

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use serde::Serialize;

mod id;
mod search;

const USAGE: &str = "imai-cli - command-line tools for Imai

Usage:
  imai-cli inspect [--histogram] <file>...   print metadata and previews as JSON
  imai-cli models [--download <groups>]       show the installed model packs; fetch groups
  imai-cli identify [options] <photo>...      suggest the species in each photo
  imai-cli accuracy [options] <folder>        score the packs on folders named by species
  imai-cli search [--models <folder>] <words> <photo>...
                                              how well each photo fits the words, best first
  imai-cli ai [<name>]                       the AIs to choose from; the models one offers
  imai-cli --version                         print the version
  imai-cli --help                            print this help

inspect only reads files. --histogram uses the raw data in builds with --features
full-decode and the embedded JPEG otherwise (or when the raw data cannot be decoded).

Identification options:
  --models <folder>    the model pack (default: Imai's model folder, else
                       the pack that came with the program)
  --groups <a,b>       groups to use (birds, mammals, reptiles, butterflies, amphibians)
  --place[=<town>]     use the place list: each photo's GPS, else the town typed
  --online             with --place: GBIF records within 100 km (opt-in; cached)
  --ai[=<name>]        ask an AI about the photos Imai is unsure of (opt-in): sends a small
                       crop, the region and the month, unless the AI is on this computer
  --ai-model <model>   another model than the AI's usual one
  --ai-url <address>   any other AI that speaks OpenAI's chat/completions form
  --cpu                do not try the GPU
  --json               print JSON

accuracy reads <folder>/<species>/..., <folder>/<group>/<species>/...,
<folder>/insects/<order>/... and <folder>/no animal/...; species may be named by English
name, scientific name or code. Photos are only read.";

#[derive(Serialize)]
struct Report {
    path: PathBuf,
    #[serde(flatten)]
    inspection: imai_raw::Inspection,
    #[serde(skip_serializing_if = "Option::is_none")]
    histogram: Option<serde_json::Value>,
}

#[derive(Serialize)]
struct Failure {
    path: PathBuf,
    error: String,
}

fn inspect_one(path: &Path, histogram: bool) -> Result<Report, String> {
    let file = imai_raw::RawFile::open(path).map_err(|e| e.to_string())?;
    let histogram = if histogram {
        Some(raw_histogram(&file))
    } else {
        None
    };
    Ok(Report {
        path: path.to_path_buf(),
        inspection: file.inspection().clone(),
        histogram,
    })
}

/// The RAW histogram, or the embedded JPEG's when the raw data cannot be decoded
/// (`source` says which, and why).
fn raw_histogram(file: &imai_raw::RawFile) -> serde_json::Value {
    match file.histogram() {
        Ok(h) => serde_json::to_value(h).unwrap_or(serde_json::Value::Null),
        Err(e) => serde_json::json!({ "error": e.to_string() }),
    }
}

fn inspect(args: &[String], out: &mut impl Write) -> anyhow::Result<bool> {
    let histogram = args.iter().any(|a| a == "--histogram");
    let files: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if let Some(bad) = args
        .iter()
        .find(|a| a.starts_with("--") && *a != "--histogram")
    {
        bail!("unknown option {bad:?}\n\n{USAGE}");
    }
    if files.is_empty() {
        bail!("inspect needs at least one file\n\n{USAGE}");
    }
    let mut all_ok = true;
    let mut values = Vec::new();
    for f in &files {
        let path = Path::new(f.as_str());
        let v = match inspect_one(path, histogram) {
            Ok(r) => serde_json::to_value(r),
            Err(error) => {
                all_ok = false;
                serde_json::to_value(Failure {
                    path: path.to_path_buf(),
                    error,
                })
            }
        }
        .context("serialising the report")?;
        values.push(v);
    }
    let json = if values.len() == 1 {
        values.remove(0)
    } else {
        serde_json::Value::Array(values)
    };
    serde_json::to_writer_pretty(&mut *out, &json).context("writing JSON")?;
    writeln!(out)?;
    Ok(all_ok)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = std::io::stdout().lock();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => writeln!(out, "imai-cli {}", env!("CARGO_PKG_VERSION"))?,
        None | Some("--help" | "-h") => writeln!(out, "{USAGE}")?,
        Some("inspect") => {
            if !inspect(&args[1..], &mut out)? {
                // Reports were printed; the exit status says not every file could be read.
                std::process::exit(2);
            }
        }
        Some("models") => id::models(&args[1..], &mut out)?,
        Some("identify") => {
            if !id::identify(&args[1..], &mut out)? {
                std::process::exit(2);
            }
        }
        Some("search") => {
            if !search::search(&args[1..], &mut out)? {
                std::process::exit(2);
            }
        }
        Some("ai") => id::ai(&args[1..], &mut out)?,
        Some("accuracy") => id::accuracy(&args[1..], &mut out)?,
        Some(other) => bail!("unknown command {other:?}\n\n{USAGE}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_prints_json_for_every_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let mut args = Vec::new();
        for (_, name, bytes) in imai_raw::fixtures::all() {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            args.push(p.to_string_lossy().into_owned());
        }
        let mut out = Vec::new();
        assert!(inspect(&args, &mut out).unwrap());
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), args.len());
        let nef = &arr[0];
        assert_eq!(nef["format"], "NEF");
        assert_eq!(nef["metadata"]["model"], "NIKON Z 8");
        assert_eq!(nef["metadata"]["captured"]["year"], 2026);
        assert_eq!(
            nef["metadata"]["captured"]["text"],
            "2026-03-14T06:41:07.25+05:30"
        );
        assert!(nef["metadata"]["focus"]["x"].as_f64().is_some());
        assert_eq!(nef["preview"]["width"], 640);
    }

    #[test]
    fn unreadable_files_are_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("notes.txt");
        std::fs::write(&bad, b"hello").unwrap();
        let mut out = Vec::new();
        let ok = inspect(&[bad.to_string_lossy().into_owned()], &mut out).unwrap();
        assert!(!ok);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(v["error"].as_str().unwrap().contains("not a supported"));
    }

    #[test]
    fn options_are_checked() {
        let mut out = Vec::new();
        assert!(inspect(&["--bogus".into(), "x".into()], &mut out).is_err());
        assert!(inspect(&[], &mut out).is_err());
    }
}
