// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks a folder of real camera files (the raw.pixls.us CC0 masterset in CI): every file
//! must yield a decodable preview and sane metadata. Files are only read.
//!
//! `cargo run --release -p imai-raw --example check_samples -- <folder> [report.json] [known-gaps.txt]`
//!
//! Files listed in the known-gaps file (path, tab, reason) are reported separately and do not
//! fail the run; every other problem does, including a file with no embedded preview whose
//! preview had to be developed from the raw data.
//!
//! Writes a Markdown summary to `$GITHUB_STEP_SUMMARY` when set, a JSON report if asked,
//! and exits with status 1 if any file fails.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use imai_raw::RawFile;
use serde::Serialize;

#[derive(Serialize)]
struct Row {
    path: String,
    camera: String,
    format: String,
    preview: Option<(u32, u32)>,
    preview_source: Option<&'static str>,
    focus: Option<String>,
    pre_release: Option<bool>,
    ms: f64,
    problems: Vec<String>,
    known_gap: Option<String>,
    notes: Vec<String>,
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files(&p, out);
        } else if !matches!(
            p.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("sha256" | "sha1" | "md5" | "txt" | "html" | "json" | "xmp")
        ) {
            out.push(p);
        }
    }
}

/// A one-line-per-IFD dump of a TIFF's structure, for diagnosing files without a preview.
fn tiff_dump(path: &Path) -> Vec<String> {
    use imai_raw::bytes::{Bytes, Endian};
    use imai_raw::tiff::Tiff;
    let Ok(map) = imai_raw::MappedFile::open(path) else {
        return vec![];
    };
    let Some(t) = Tiff::parse(Bytes::new(map.bytes(), Endian::Little), 0) else {
        return vec![format!(
            "not TIFF; first bytes {:02X?}",
            &map.bytes()[..map.bytes().len().min(16)]
        )];
    };
    let mut out = Vec::new();
    let mut queue: Vec<(String, u32)> = vec![("IFD0".into(), t.first_ifd)];
    let mut seen = Vec::new();
    while let Some((name, off)) = queue.pop() {
        if seen.contains(&off) || seen.len() > 32 {
            continue;
        }
        seen.push(off);
        let Some(ifd) = t.ifd(off) else { continue };
        let get = |tag| ifd.get(tag).and_then(|e| t.uint(e, 0));
        let count = |tag| ifd.get(tag).map_or(0, |e| e.count);
        out.push(format!(
            "{name}: {}x{} compression={:?} photometric={:?} spp={:?} bps={:?} strips={} tiles={} jpeg_ifo={:?} subfile={:?} tags={:04X?}",
            get(0x0100).unwrap_or(0), get(0x0101).unwrap_or(0), get(0x0103), get(0x0106), get(0x0115), get(0x0102),
            count(0x0111), count(0x0144), get(0x0201), get(0x00FE),
            ifd.entries.iter().map(|e| e.tag).collect::<Vec<_>>()
        ));
        if let Some(n) = ifd.next {
            queue.push((format!("{name}+next"), n));
        }
        if let Some(e) = ifd.get(0x014A) {
            for i in 0..e.count.min(8) {
                if let Some(o) = t.uint(e, i) {
                    queue.push((format!("{name}/sub{i}"), o));
                }
            }
        }
    }
    out
}

fn check(path: &Path, root: &Path) -> Row {
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned();
    let start = Instant::now();
    let mut row = Row {
        path: rel,
        camera: String::new(),
        format: String::new(),
        preview: None,
        preview_source: None,
        focus: None,
        pre_release: None,
        ms: 0.0,
        problems: Vec::new(),
        known_gap: None,
        notes: Vec::new(),
    };
    let f = match RawFile::open(path) {
        Ok(f) => f,
        Err(e) => {
            row.problems.push(format!("open: {e}"));
            return row;
        }
    };
    let i = f.inspection();
    let m = &i.metadata;
    row.format = format!("{:?}", i.format);
    row.camera = format!(
        "{} {}",
        m.make.as_deref().unwrap_or("?"),
        m.model.as_deref().unwrap_or("?")
    );
    row.preview = i.preview.as_ref().map(|p| (p.width, p.height));
    row.preview_source = i.preview.as_ref().map(|p| p.source);
    row.focus = m
        .focus
        .as_ref()
        .map(|f| format!("{:.2},{:.2} ({})", f.x, f.y, f.source));
    row.pre_release = m.burst.pre_release_capture;
    row.notes.clone_from(&m.notes);

    // The fast path must find an embedded preview. rawler's developed preview (full-decode)
    // still has to work, but a file that needs it is listed, so a parser regression cannot
    // hide behind the fallback.
    if i.preview.is_none() {
        row.problems
            .push("no embedded preview (needs the rawler fallback)".into());
    }
    match f.decode_thumbnail((256, 256)) {
        Ok(img) if img.width > 0 && img.height > 0 => {}
        Ok(_) => row
            .problems
            .push("preview decoded to an empty image".into()),
        Err(e) => row.problems.push(format!("preview: {e}")),
    }
    if m.make.is_none() && m.model.is_none() {
        row.problems.push("no camera make or model".into());
    }
    if let Some(t) = m.captured
        && !(1990..=2035).contains(&t.year)
    {
        row.problems
            .push(format!("implausible capture year {}", t.year));
    }
    if m.shutter_s.is_some_and(|s| !(1e-6..=3600.0).contains(&s)) {
        row.problems
            .push(format!("implausible shutter {:?}", m.shutter_s));
    }
    if m.aperture.is_some_and(|a| !(0.5..=128.0).contains(&a)) {
        row.problems
            .push(format!("implausible aperture {:?}", m.aperture));
    }
    if let Some(f) = &m.focus
        && (!(0.0..=1.0).contains(&f.x) || !(0.0..=1.0).contains(&f.y))
    {
        row.problems.push("focus outside the image".into());
    }
    row.ms = start.elapsed().as_secs_f64() * 1000.0;
    if !row.problems.is_empty() {
        row.notes.extend(tiff_dump(path));
    }
    row
}

fn problems_md(md: &mut String, rows: &[Row], failed: &[&Row]) {
    let gaps: Vec<&Row> = rows.iter().filter(|r| r.known_gap.is_some()).collect();
    if !gaps.is_empty() {
        let _ = writeln!(
            md,
            "\n### Known gaps (listed in known-gaps.txt)\n\n| File | Camera | Why |\n| --- | --- | --- |"
        );
        for r in &gaps {
            let _ = writeln!(
                md,
                "| `{}` | {} | {} |",
                r.path,
                r.camera,
                r.known_gap.as_deref().unwrap_or("")
            );
        }
    }
    if !failed.is_empty() {
        let _ = writeln!(
            md,
            "\n### Failures\n\n| File | Camera | Problems |\n| --- | --- | --- |"
        );
        for r in failed {
            let _ = writeln!(
                md,
                "| `{}` | {} | {} |",
                r.path,
                r.camera,
                r.problems.join("; ")
            );
        }
        let _ = writeln!(
            md,
            "\n<details><summary>Structure of failing files</summary>\n\n```"
        );
        for r in failed {
            let _ = writeln!(md, "{}", r.path);
            for n in &r.notes {
                let _ = writeln!(md, "  {n}");
            }
        }
        let _ = writeln!(md, "```\n</details>");
    }
}

fn summary(rows: &[Row]) -> String {
    let failed: Vec<&Row> = rows
        .iter()
        .filter(|r| !r.problems.is_empty() && r.known_gap.is_none())
        .collect();
    // Per format: files, failures, focus found.
    let mut by_format: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    for r in rows {
        let e = by_format
            .entry(if r.format.is_empty() {
                "unrecognised"
            } else {
                r.format.as_str()
            })
            .or_default();
        e.0 += 1;
        e.1 += usize::from(!r.problems.is_empty());
        e.2 += usize::from(r.focus.is_some());
    }
    let mut md = String::new();
    let developed = rows
        .iter()
        .filter(|r| {
            r.preview.is_none()
                && r.problems
                    .iter()
                    .all(|p| p.starts_with("no embedded preview"))
        })
        .count();
    let _ = writeln!(
        md,
        "## raw.pixls.us check: {} files, {} failed, {} known gaps\n",
        rows.len(),
        failed.len(),
        rows.iter().filter(|r| r.known_gap.is_some()).count()
    );
    let _ = writeln!(
        md,
        "| Format | Files | Failed | Focus found |\n| --- | ---: | ---: | ---: |"
    );
    for (fmt, (n, bad, focus)) in &by_format {
        let _ = writeln!(md, "| {fmt} | {n} | {bad} | {focus} |");
    }
    let mut cameras: Vec<String> = rows
        .iter()
        .filter(|r| r.problems.is_empty())
        .map(|r| format!("{} ({})", r.camera, r.format))
        .collect();
    cameras.sort();
    cameras.dedup();
    let _ = writeln!(
        md,
        "\n**Cameras verified ({}):** {}",
        cameras.len(),
        cameras.join(", ")
    );
    problems_md(&mut md, rows, &failed);
    let mut times: Vec<f64> = rows.iter().map(|r| r.ms).collect();
    times.sort_by(f64::total_cmp);
    if let Some(&p50) = times.get(times.len() / 2) {
        let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
        let _ = writeln!(
            md,
            "\nOpen + inspect + 256-px thumbnail: median {p50:.1} ms, 95th percentile {p95:.1} ms."
        );
        let _ = writeln!(
            md,
            "{developed} file(s) had no embedded preview and were developed from raw data."
        );
    }
    md
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(root) = args.next().map(PathBuf::from) else {
        eprintln!("usage: check_samples <folder> [report.json]");
        std::process::exit(2);
    };
    let report = args.next().map(PathBuf::from);
    let gaps: Vec<(String, String)> = args
        .next()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| {
            t.lines()
                .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
                .filter_map(|l| {
                    l.split_once('\t')
                        .map(|(a, b)| (a.to_owned(), b.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut list = Vec::new();
    files(&root, &mut list);
    let mut rows: Vec<Row> = list.iter().map(|p| check(p, &root)).collect();
    for r in &mut rows {
        if let Some((_, why)) = gaps.iter().find(|(p, _)| *p == r.path)
            && !r.problems.is_empty()
        {
            r.known_gap = Some(why.clone());
        }
    }
    let failed: Vec<&Row> = rows
        .iter()
        .filter(|r| !r.problems.is_empty() && r.known_gap.is_none())
        .collect();

    let md = summary(&rows);
    let mut out = std::io::stdout().lock();
    writeln!(out, "{md}")?;
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let _ = std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(md.as_bytes()));
    }
    if let Some(r) = report {
        let json = serde_json::to_vec_pretty(&rows).map_err(std::io::Error::other)?;
        std::fs::write(r, json)?;
    }
    if rows.is_empty() || !failed.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}
