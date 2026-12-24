// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! `models`, `identify` and `accuracy`: wildlife identification from the command line. Photos
//! are only read; nothing is written except, with `--online`, Imai's own GBIF cache and, with
//! `models --download`, Imai's own model folder.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, bail};
use imai_id::engine::{FoundBy, Identification, Status, Subject};
use imai_id::locality::{Locality, PlacePriors};
use imai_id::pack::{Group, Pack};
use imai_id::{Engine, lists::Fetch};
use serde_json::json;

/// `--place` (each photo's GPS) or `--place=<town>` (that town when a photo has no GPS).
#[derive(Debug, Clone, PartialEq, Eq)]
enum PlaceArg {
    Gps,
    Typed(String),
}

/// Options shared by the identification commands.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // command-line switches
pub(crate) struct Opts {
    models: Option<PathBuf>,
    cpu: bool,
    json: bool,
    online: bool,
    place: Option<PlaceArg>,
    groups: Option<Vec<Group>>,
    download: Vec<Group>,
    version: Option<String>,
    verify: bool,
    rest: Vec<String>,
}

/// Parses `--models DIR`, `--cpu`, `--json`, `--online`, `--place[=TEXT]`, `--groups a,b`.
///
/// # Errors
/// On an unknown option or a missing value.
pub(crate) fn parse(args: &[String]) -> anyhow::Result<Opts> {
    let mut o = Opts::default();
    let mut it = args.iter();
    let groups = |v: &str| -> anyhow::Result<Vec<Group>> {
        v.split(',')
            .map(|g| {
                Group::from_key(g).with_context(|| {
                    format!(
                        "unknown group {g:?} (birds, mammals, reptiles, butterflies, amphibians)"
                    )
                })
            })
            .collect()
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--models" => {
                o.models = Some(PathBuf::from(it.next().context("--models needs a folder")?));
            }
            "--cpu" => o.cpu = true,
            "--json" => o.json = true,
            "--online" => o.online = true,
            "--verify" => o.verify = true,
            "--place" => o.place = Some(PlaceArg::Gps),
            "--groups" => o.groups = Some(groups(it.next().context("--groups needs a list")?)?),
            "--download" => o.download = groups(it.next().context("--download needs groups")?)?,
            "--version" => o.version = Some(it.next().context("--version needs a tag")?.clone()),
            p if p.starts_with("--place=") => {
                o.place = Some(PlaceArg::Typed(p["--place=".len()..].to_owned()));
            }
            p if p.starts_with("--") => bail!("unknown option {p:?}"),
            _ => o.rest.push(a.clone()),
        }
    }
    if o.online && !cfg!(feature = "online") {
        bail!("this build has no network features (build with --features online)");
    }
    Ok(o)
}

fn models_dir(o: &Opts) -> anyhow::Result<PathBuf> {
    o.models
        .clone()
        .or_else(imai_id::pack::default_models_dir)
        .context("no model folder: pass --models <folder>")
}

fn open_pack(o: &Opts, verify: bool) -> anyhow::Result<Pack> {
    let dir = models_dir(o)?;
    let pack = Pack::open(&dir, verify, o.groups.as_deref())
        .with_context(|| format!("model pack in {}", dir.display()))?;
    for g in o.groups.iter().flatten() {
        if pack.not_installed().contains(g) || pack.manifest.group(*g).is_none() {
            eprintln!(
                "warning: {g} was asked for but is not installed; imai-cli models --download {}",
                g.key()
            );
        }
    }
    Ok(pack)
}

#[cfg(feature = "onnx")]
fn engine(o: &Opts, pack: &Pack) -> anyhow::Result<Engine> {
    let loader = imai_id::onnx::OnnxLoader {
        device: if o.cpu {
            imai_id::onnx::Device::Cpu
        } else {
            imai_id::onnx::Device::Auto
        },
        threads: 0,
    };
    Ok(Engine::load(
        pack,
        &loader,
        imai_id::EngineConfig::default(),
    )?)
}

#[cfg(not(feature = "onnx"))]
fn engine(_o: &Opts, _pack: &Pack) -> anyhow::Result<Engine> {
    bail!("this build cannot run models (build imai-cli with --features onnx)")
}

#[cfg(feature = "online")]
fn https(o: &Opts) -> Option<imai_id::download::Https> {
    o.online.then(imai_id::download::Https::default)
}

#[cfg(not(feature = "online"))]
fn https(_o: &Opts) -> Option<NoNet> {
    None
}

/// Stands in for the network in builds without it.
#[cfg(not(feature = "online"))]
pub(crate) struct NoNet;

#[cfg(not(feature = "online"))]
impl Fetch for NoNet {
    fn get(&self, _url: &str) -> Result<Vec<u8>, imai_id::IdError> {
        Err(imai_id::IdError::Network("no network in this build".into()))
    }
}

fn gbif_cache(o: &Opts) -> anyhow::Result<PathBuf> {
    let m = models_dir(o)?;
    Ok(m.parent()
        .map_or_else(|| m.join("gbif"), |p| p.join("gbif")))
}

/// `imai-cli models`: what is installed, what is missing, and how to get it.
///
/// # Errors
/// If no pack can be read or a download fails.
pub(crate) fn models(args: &[String], out: &mut impl Write) -> anyhow::Result<()> {
    let o = parse(args)?;
    let dir = models_dir(&o)?;
    if !o.download.is_empty() {
        return download(&o, &dir, out);
    }
    let pack = open_pack(&o, true)?;
    writeln!(out, "Model pack {} in {}", pack.summary(), dir.display())?;
    for spec in &pack.manifest.groups {
        writeln!(
            out,
            "  {:<12} {:>6} species  {}  ({}, built {})",
            spec.group.name(),
            spec.species_count,
            spec.source,
            spec.licence,
            spec.built
        )?;
    }
    let problems = pack.problems();
    for (g, p) in &problems {
        writeln!(out, "  ! {g}: {p}")?;
    }
    let missing: Vec<Group> = problems
        .iter()
        .map(|p| p.0)
        .chain(pack.not_installed())
        .collect();
    if !missing.is_empty() {
        let keys: Vec<&str> = missing.iter().map(|g| g.key()).collect();
        writeln!(
            out,
            "To download {} again: imai-cli models --download {} (uses the network)",
            keys.join(", "),
            keys.join(",")
        )?;
    }
    if !pack.problems().is_empty() {
        std::process::exit(2);
    }
    Ok(())
}

#[cfg(feature = "online")]
fn download(o: &Opts, dir: &Path, out: &mut impl Write) -> anyhow::Result<()> {
    let installed = Pack::open(dir, false, None).ok();
    let version = o
        .version
        .clone()
        .or_else(|| installed.as_ref().map(|p| p.manifest.version.clone()))
        .unwrap_or_else(|| "models-v3".into());
    // Groups already installed are fetched too (kept if whole), so every group matches the new
    // manifest and none is left damaged by a version change.
    let mut groups = o.download.clone();
    if let Some(p) = &installed {
        for g in p.groups.keys() {
            if !p.not_installed().contains(g) && !groups.contains(g) {
                groups.push(*g);
            }
        }
    }
    let https = imai_id::download::Https::default();
    let mut last = 0;
    let m =
        imai_id::download::install(&https, dir, &version, &groups, &mut |done, total, name| {
            let pct = (done * 100).checked_div(total).unwrap_or(100);
            if pct >= last + 5 || done == total {
                last = pct;
                eprintln!("{pct:>3}%  {name}");
            }
        })?;
    writeln!(
        out,
        "Installed {} ({}) in {}",
        m.version,
        o.download
            .iter()
            .map(|g| g.key())
            .collect::<Vec<_>>()
            .join(", "),
        dir.display()
    )?;
    Ok(())
}

#[cfg(not(feature = "online"))]
fn download(_o: &Opts, _dir: &Path, _out: &mut impl Write) -> anyhow::Result<()> {
    bail!("this build has no network features (build with --features online)")
}

fn describe(id: &Identification) -> serde_json::Value {
    let subject = match &id.subject {
        Subject::Species(g) => json!({"group": g.key()}),
        Subject::Insect {
            order,
            name,
            probability,
        } => {
            json!({"group": "insects", "order": order, "order_name": name, "probability": probability})
        }
        Subject::GroupOnly(g) => json!({"group": g.key(), "species_list": false}),
        Subject::OtherAnimal => json!({"group": "other animal"}),
        Subject::Nothing => json!(null),
    };
    json!({
        "status": id.status.label(),
        "headline": id.headline(),
        "subject": subject,
        "guesses": id.guesses.iter().map(|g| json!({
            "common": g.species.common, "scientific": g.species.scientific, "code": g.species.code,
            "probability": g.probability})).collect::<Vec<_>>(),
        "route": id.route.iter().map(|(l, p)| json!({"label": l, "probability": p})).collect::<Vec<_>>(),
        "found_by": match id.found_by { FoundBy::Detector => "detector", FoundBy::FocusPoint => "focus point", FoundBy::None => "" },
        "box": id.bbox.map(|b| [b.0, b.1, b.2, b.3]),
        "animals_in_frame": id.animals_in_frame,
        "note": id.note,
        "expected_here": id.expected_here,
    })
}

fn priors_for(
    loc: &Locality,
    o: &Opts,
    gps: Option<(f64, f64)>,
    fetch: Option<&dyn Fetch>,
    cache: &Path,
) -> PlacePriors {
    let typed = match &o.place {
        Some(PlaceArg::Typed(t)) => Some(t.as_str()),
        _ => None,
    };
    match loc.place(gps, typed) {
        Some(p) => loc.priors(&p, fetch.map(|f| (f, cache))),
        None => PlacePriors::default(),
    }
}

/// `imai-cli identify <file>…`: a suggestion per photo.
///
/// # Errors
/// If the pack or the models cannot be loaded.
pub(crate) fn identify(args: &[String], out: &mut impl Write) -> anyhow::Result<bool> {
    let o = parse(args)?;
    if o.rest.is_empty() {
        bail!("identify needs at least one photo");
    }
    let pack = open_pack(&o, true)?;
    for (g, p) in pack.problems() {
        eprintln!(
            "warning: {g} cannot be used: {p}; imai-cli models --download {}",
            g.key()
        );
    }
    let mut eng = engine(&o, &pack)?;
    let loc = Locality::load(&pack)?;
    let net = https(&o);
    let cache = gbif_cache(&o)?;
    let mut all_ok = true;
    let mut values = Vec::new();
    for f in &o.rest {
        let path = Path::new(f);
        let v = match imai_id::photo::load(path) {
            Ok(photo) => {
                let pp = if o.place.is_some() {
                    priors_for(
                        &loc,
                        &o,
                        photo.gps,
                        net.as_ref().map(|n| n as &dyn Fetch),
                        &cache,
                    )
                } else {
                    PlacePriors::default()
                };
                let id = eng.identify(&photo.pixels, photo.focus, &pp.priors)?;
                let mut v = describe(&id);
                v["path"] = json!(f);
                v["place"] = json!(pp.place.map(|p| p.label()));
                v["lists"] = json!(
                    pp.lists
                        .iter()
                        .map(|(g, l)| (g.key(), l))
                        .collect::<BTreeMap<_, _>>()
                );
                v
            }
            Err(e) => {
                all_ok = false;
                json!({"path": f, "error": e.to_string()})
            }
        };
        if o.json {
            values.push(v);
        } else {
            writeln!(
                out,
                "{f}: {} [{}]{}",
                v["headline"].as_str().unwrap_or("?"),
                v["status"].as_str().unwrap_or("error"),
                v["note"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            )?;
            if let Some(e) = v.get("error") {
                writeln!(out, "  error: {}", e.as_str().unwrap_or(""))?;
            }
        }
    }
    if o.json {
        serde_json::to_writer_pretty(&mut *out, &values)?;
        writeln!(out)?;
    }
    Ok(all_ok)
}

/// What a test folder says the photo shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Truth {
    Species(Group, usize),
    Insect(String),
    NoAnimal,
}

impl Truth {
    fn group_name(&self) -> &'static str {
        match self {
            Self::Species(g, _) => g.name(),
            Self::Insect(_) => "Insects",
            Self::NoAnimal => "No animal",
        }
    }
}

fn is_photo(p: &Path) -> bool {
    imai_raw::has_raw_extension(p)
        || p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["jpg", "jpeg"].iter().any(|j| j.eq_ignore_ascii_case(e)))
}

fn photos_in(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            photos_in(&p, out);
        } else if is_photo(&p) {
            out.push(p);
        }
    }
}

fn is_no_animal(name: &str) -> bool {
    matches!(
        imai_id::taxonomy::normalise(name).as_str(),
        "no animal" | "none" | "empty" | "nothing"
    )
}

/// Labels the test folder: `<species>/…`, `<group>/<species>/…`, `insects/<order>/…` or
/// `no animal/…`. Unknown names are returned to report.
fn label(root: &Path, eng: &Engine) -> (Vec<(PathBuf, Truth)>, Vec<String>) {
    let mut out = Vec::new();
    let mut unknown = Vec::new();
    let find = |name: &str, only: Option<Group>| -> Option<Truth> {
        let groups = only.map_or_else(|| eng.groups(), |g| vec![g]);
        groups.into_iter().find_map(|g| {
            eng.group(g)?
                .taxonomy
                .find(name)
                .map(|i| Truth::Species(g, i))
        })
    };
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for d in dirs {
        let name = d
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut photos = Vec::new();
        if is_no_animal(&name) {
            photos_in(&d, &mut photos);
            out.extend(photos.into_iter().map(|p| (p, Truth::NoAnimal)));
            continue;
        }
        let as_group = Group::from_key(&name);
        let insects = imai_id::taxonomy::normalise(&name) == "insects";
        if as_group.is_some() || insects {
            let mut subs: Vec<PathBuf> = std::fs::read_dir(&d)
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            subs.sort();
            for s in subs {
                let sname = s
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let truth = if insects {
                    Some(Truth::Insect(sname.clone()))
                } else {
                    find(&sname, as_group)
                };
                match truth {
                    Some(t) => {
                        let mut ph = Vec::new();
                        photos_in(&s, &mut ph);
                        out.extend(ph.into_iter().map(|p| (p, t.clone())));
                    }
                    None => unknown.push(format!("{name}/{sname}")),
                }
            }
            continue;
        }
        match find(&name, None) {
            Some(t) => {
                photos_in(&d, &mut photos);
                out.extend(photos.into_iter().map(|p| (p, t.clone())));
            }
            None => unknown.push(name),
        }
    }
    (out, unknown)
}

#[derive(Debug, Default, Clone, serde::Serialize)]
struct Tally {
    photos: usize,
    first: usize,
    top3: usize,
    sorted: usize,
    sorted_right: usize,
    check: usize,
    missed: usize,
    no_animal: usize,
}

impl Tally {
    fn add(&mut self, truth: &Truth, id: &Identification) {
        self.photos += 1;
        let (first, top3) = match truth {
            Truth::Species(g, i) => {
                let ok = id.subject == Subject::Species(*g);
                (
                    ok && id.best().is_some_and(|b| b.index == *i),
                    ok && id.guesses.iter().any(|b| b.index == *i),
                )
            }
            Truth::Insect(o) => {
                let ok = matches!(&id.subject, Subject::Insect { order, .. } if order.eq_ignore_ascii_case(o));
                (ok, ok)
            }
            Truth::NoAnimal => {
                let ok = id.status == Status::NoAnimal;
                (ok, ok)
            }
        };
        self.first += usize::from(first);
        self.top3 += usize::from(top3);
        match id.status {
            Status::Identified => {
                self.sorted += 1;
                self.sorted_right += usize::from(first);
            }
            Status::Check => self.check += 1,
            Status::NoAnimal => {}
        }
        if *truth != Truth::NoAnimal {
            if id.status == Status::NoAnimal {
                self.no_animal += 1;
            } else if !top3 {
                self.missed += 1;
            }
        }
    }

    fn row(&self, name: &str) -> String {
        #[allow(clippy::cast_precision_loss)] // photo counts
        let pct = |n: usize, d: usize| {
            if d == 0 {
                "-".to_owned()
            } else {
                format!("{:.1}%", n as f64 * 100.0 / d as f64)
            }
        };
        format!(
            "{name:<14} {:>6} {:>8} {:>8} {:>8} {:>10} {:>8} {:>8} {:>9}",
            self.photos,
            pct(self.first, self.photos),
            pct(self.top3, self.photos),
            pct(self.sorted, self.photos),
            pct(self.sorted_right, self.sorted),
            pct(self.check, self.photos),
            pct(self.missed, self.photos),
            pct(self.no_animal, self.photos),
        )
    }
}

const HEADER: &str =
    "group          photos    first     top3   sorted  precision    check   missed no animal";

/// `imai-cli accuracy <folder>`: how well the installed packs do on sorted photos.
///
/// # Errors
/// If the pack or models cannot be loaded or the folder has no labelled photos.
#[allow(clippy::too_many_lines)] // one report
pub(crate) fn accuracy(args: &[String], out: &mut impl Write) -> anyhow::Result<()> {
    let o = parse(args)?;
    let [root] = o.rest.as_slice() else {
        bail!("accuracy needs one folder of species folders");
    };
    let root = Path::new(root);
    let pack = open_pack(&o, true)?;
    for (g, p) in pack.problems() {
        writeln!(
            out,
            "warning: {g} cannot be used: {p}; imai-cli models --download {}",
            g.key()
        )?;
    }
    let mut eng = engine(&o, &pack)?;
    let loc = Locality::load(&pack)?;
    let net = https(&o);
    let cache = gbif_cache(&o)?;
    let (photos, unknown) = label(root, &eng);
    if photos.is_empty() {
        bail!(
            "no labelled photos in {} (folders named by species, group/species, insects/<order> or 'no animal')",
            root.display()
        );
    }
    let with_place = o.place.is_some();
    let mut without: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut with: BTreeMap<&str, Tally> = BTreeMap::new();
    let (mut t_load, mut t_id) = (Vec::new(), Vec::new());
    let mut failed = Vec::new();
    let mut no_place = 0usize;
    let mut rows = Vec::new();
    for (path, truth) in &photos {
        let t0 = Instant::now();
        let photo = match imai_id::photo::load(path) {
            Ok(p) => p,
            Err(e) => {
                failed.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let t1 = Instant::now();
        let id = eng.identify(&photo.pixels, photo.focus, &BTreeMap::new())?;
        let t2 = Instant::now();
        t_load.push((t1 - t0).as_secs_f64() * 1000.0);
        t_id.push((t2 - t1).as_secs_f64() * 1000.0);
        without
            .entry(truth.group_name())
            .or_default()
            .add(truth, &id);
        without.entry("Overall").or_default().add(truth, &id);
        let placed = if with_place {
            let pp = priors_for(
                &loc,
                &o,
                photo.gps,
                net.as_ref().map(|n| n as &dyn Fetch),
                &cache,
            );
            if pp.place.is_none() {
                no_place += 1;
            }
            let r = eng.rescore(&id, &pp.priors);
            with.entry(truth.group_name()).or_default().add(truth, &r);
            with.entry("Overall").or_default().add(truth, &r);
            Some((r, pp.place.map(|p| p.label())))
        } else {
            None
        };
        if o.json {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned();
            let mut v = json!({"photo": rel, "truth": format!("{truth:?}"), "without_place": describe(&id)});
            if let Some((r, place)) = placed {
                v["with_place"] = describe(&r);
                v["place"] = json!(place);
            }
            rows.push(v);
        }
    }
    let stats = |v: &mut Vec<f64>| -> (f64, f64) {
        if v.is_empty() {
            return (0.0, 0.0);
        }
        v.sort_by(f64::total_cmp);
        #[allow(clippy::cast_precision_loss)] // photo counts
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (mean, v[v.len() / 2])
    };
    let (load_mean, load_med) = stats(&mut t_load);
    let (id_mean, id_med) = stats(&mut t_id);
    if o.json {
        let doc = json!({
            "pack": pack.summary(),
            "device": eng.device(),
            "without_place": without,
            "with_place": if with_place { json!(with) } else { json!(null) },
            "speed_ms": {"read_mean": load_mean, "read_median": load_med, "identify_mean": id_mean, "identify_median": id_med},
            "unknown_folders": unknown,
            "unreadable": failed,
            "photos_without_place": no_place,
            "photos": rows,
        });
        serde_json::to_writer_pretty(&mut *out, &doc)?;
        writeln!(out)?;
        return Ok(());
    }
    writeln!(out, "Model pack {}", pack.summary())?;
    writeln!(out, "Models run on {}\n", eng.device())?;
    let table =
        |out: &mut dyn Write, title: &str, t: &BTreeMap<&str, Tally>| -> std::io::Result<()> {
            writeln!(out, "{title}")?;
            writeln!(out, "{HEADER}")?;
            for (g, v) in t.iter().filter(|(g, _)| **g != "Overall") {
                writeln!(out, "{}", v.row(g))?;
            }
            if let Some(v) = t.get("Overall") {
                writeln!(out, "{}", v.row("Overall"))?;
            }
            writeln!(out)
        };
    table(out, "Without the place list", &without)?;
    if with_place {
        table(out, "With the place list", &with)?;
        if no_place > 0 {
            writeln!(
                out,
                "{no_place} photo(s) had no GPS{}: scored without a place.\n",
                if matches!(o.place, Some(PlaceArg::Typed(_))) {
                    " and the typed place was not found"
                } else {
                    ""
                }
            )?;
        }
    }
    writeln!(
        out,
        "Speed: reading {load_mean:.0} ms a photo (median {load_med:.0}), identifying {id_mean:.0} ms (median {id_med:.0})"
    )?;
    writeln!(
        out,
        "first: first guess right; top3: right species in the top 3; sorted: identified without asking; precision: of those, right;"
    )?;
    writeln!(
        out,
        "check: shown to check; missed: an animal named wrongly (not in the top 3); no animal: an animal photo that came back with none."
    )?;
    for u in &unknown {
        writeln!(
            out,
            "skipped folder (no such species in the installed groups): {u}"
        )?;
    }
    for f in &failed {
        writeln!(out, "unreadable: {f}")?;
    }
    Ok(())
}
