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
use imai_id::second::SecondOpinion;
use imai_id::workflow::{self, By, MakeJpeg, Moment, Options, Step};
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
    ai: bool,
    ai_service: Option<String>,
    ai_model: Option<String>,
    ai_url: Option<String>,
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
            "--ai" => o.ai = true,
            "--ai-model" => {
                o.ai = true;
                o.ai_model = Some(it.next().context("--ai-model needs a name")?.clone());
            }
            "--ai-url" => {
                o.ai = true;
                o.ai_url = Some(it.next().context("--ai-url needs an address")?.clone());
            }
            p if p.starts_with("--ai=") => {
                o.ai = true;
                o.ai_service = Some(p["--ai=".len()..].to_owned());
            }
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
    if (o.online || o.ai) && !cfg!(feature = "online") {
        bail!("this build has no network features (build with --features online)");
    }
    Ok(o)
}

fn models_dir(o: &Opts) -> anyhow::Result<PathBuf> {
    o.models
        .clone()
        .or_else(imai_id::pack::installed_models_dir)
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
    // Beside Imai's own model folder, wherever the pack in use sits (it may be the read-only one
    // that came with the program).
    let m = match &o.models {
        Some(m) => m.clone(),
        None => imai_id::pack::default_models_dir().context("no folder for the cache")?,
    };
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
        "found_by": match id.found_by { FoundBy::Detector => "detector", FoundBy::FocusPoint => "focus point", FoundBy::Frame => "whole frame", FoundBy::None => "" },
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
    month: Option<u32>,
    fetch: Option<&dyn Fetch>,
    cache: &Path,
) -> PlacePriors {
    let typed = match &o.place {
        Some(PlaceArg::Typed(t)) => Some(t.as_str()),
        _ => None,
    };
    match loc.place(gps, typed) {
        Some(p) => loc.priors(&p, month, fetch.map(|f| (f, cache))),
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
    // Without --place no place is used, not even the photo's GPS.
    let loc = if o.place.is_some() {
        Locality::load(&pack)?
    } else {
        Locality::default()
    };
    let net = https(&o);
    let cache = gbif_cache(&o)?;
    let ai = second_opinion(&o)?;
    let moments: Vec<Vec<PathBuf>> = o.rest.iter().map(|f| vec![PathBuf::from(f)]).collect();
    let options = Options {
        typed_place: match &o.place {
            Some(PlaceArg::Typed(t)) => Some(t),
            _ => None,
        },
        nearby: net.as_ref().map(|n| (n as &dyn Fetch, cache.as_path())),
        second: ai
            .as_ref()
            .map(|c| (c as &dyn SecondOpinion, &picture as MakeJpeg<'_>)),
        ..Options::default()
    };
    let mut shown = Ok(());
    let report = workflow::run(&mut eng, &loc, &moments, &options, &mut |step| {
        // Without a second opinion every answer is final, so it is printed at once.
        if let (false, None, Step::Offline { moment, .. }) = (o.json, &options.second, step) {
            shown = print_moment(out, moment);
        }
        shown.is_ok()
    })?;
    shown?;
    if o.json {
        let values: Vec<_> = report.moments.iter().map(moment_json).collect();
        serde_json::to_writer_pretty(&mut *out, &values)?;
        writeln!(out)?;
    } else if options.second.is_some() {
        for m in &report.moments {
            print_moment(out, m)?;
        }
        writeln!(
            out,
            "asked the AI about {} of {}, settled {}",
            report.asked,
            report.moments.len(),
            report.settled
        )?;
    }
    if let Some(p) = &report.second_problem {
        eprintln!("warning: {p}");
    }
    Ok(report.moments.iter().all(|m| m.unreadable.is_empty()))
}

fn moment_json(m: &Moment) -> serde_json::Value {
    let path = m.photos.first().map(|p| p.display().to_string());
    if let Some((_, e)) = m.unreadable.first() {
        return json!({"path": path, "error": e});
    }
    let mut v = describe(&m.id);
    v["path"] = json!(path);
    v["place"] = json!(m.place.as_ref().map(imai_id::places::Place::label));
    v["by"] = json!(match m.by {
        By::Offline => "offline",
        By::Second => "ai",
    });
    v["folder"] = json!(workflow::folder(&m.id));
    v
}

fn print_moment(out: &mut impl Write, m: &Moment) -> std::io::Result<()> {
    for (i, p) in m.photos.iter().enumerate() {
        if let Some((_, e)) = m.unreadable.iter().find(|u| u.0 == i) {
            writeln!(out, "{}: error: {e}", p.display())?;
            continue;
        }
        let note = if m.id.note.is_empty() {
            String::new()
        } else {
            format!(" ({})", m.id.note)
        };
        let by = if m.by == By::Second { ", AI" } else { "" };
        writeln!(
            out,
            "{}: {} [{}{by}]{note}",
            p.display(),
            m.id.headline(),
            m.id.status.label()
        )?;
    }
    Ok(())
}

/// The AI asked for, if any. Keys come from the environment, never the command line, where other
/// programs could read them.
#[cfg(feature = "online")]
fn choose_ai(o: &Opts) -> anyhow::Result<imai_id::ai::Ai> {
    use imai_id::ai::{ANY_KEY_VARIABLE, Ai, SERVICES, service};
    let var = |name: &str| {
        (!name.is_empty())
            .then(|| std::env::var(name).ok())
            .flatten()
            .filter(|v| !v.trim().is_empty())
    };
    let any = var(ANY_KEY_VARIABLE);
    let (url, model) = (o.ai_url.as_deref(), o.ai_model.as_deref());
    let known = || {
        let names: Vec<_> = SERVICES.iter().map(|s| s.key).collect();
        names.join(", ")
    };
    let s = match (&o.ai_service, url) {
        (Some(name), _) => {
            service(name).with_context(|| format!("unknown AI {name:?} (known: {})", known()))?
        }
        (None, Some(url)) => return Ok(Ai::at(url, any.as_deref(), model)?),
        // None named: the one whose key is there, if there is just one.
        (None, None) => {
            let with_key: Vec<_> = SERVICES
                .iter()
                .filter(|s| var(s.key_variable).is_some())
                .collect();
            match with_key[..] {
                [one] => one,
                [] => bail!("which AI? --ai=<name>, one of: {}", known()),
                ref many => bail!(
                    "keys for several AIs are set; choose one with --ai=<name>: {}",
                    many.iter().map(|s| s.key).collect::<Vec<_>>().join(", ")
                ),
            }
        }
    };
    let key = var(s.key_variable).or(any);
    Ok(Ai::new(s, url, key.as_deref(), model)?)
}

#[cfg(feature = "online")]
fn second_opinion(o: &Opts) -> anyhow::Result<Option<imai_id::ai::Ai>> {
    if !o.ai {
        return Ok(None);
    }
    let ai = choose_ai(o)?;
    if ai.model().is_empty() {
        bail!(
            "{} has no usual model: choose one that sees pictures with --ai-model <name>; \
             imai-cli ai {} lists them",
            ai.name(),
            o.ai_service.as_deref().unwrap_or("--ai-url <address>")
        );
    }
    if ai.stays_here() {
        eprintln!(
            "Photos Imai is unsure of are put to {} on this computer ({}). Nothing leaves it.",
            ai.name(),
            ai.model()
        );
    } else {
        eprintln!(
            "Photos Imai is unsure of: a small crop, the region and the month go to {} ({}, {}).",
            ai.name(),
            ai.address(),
            ai.model()
        );
    }
    Ok(Some(ai))
}

/// `imai-cli ai`: the AIs to choose from; `imai-cli ai <name>`: the models one offers.
///
/// # Errors
/// If the AI is unknown, needs a key, or does not answer.
#[cfg(feature = "online")]
pub(crate) fn ai(args: &[String], out: &mut impl Write) -> anyhow::Result<()> {
    use imai_id::ai::{ANY_KEY_VARIABLE, SERVICES};
    let mut o = parse(args)?;
    if let [name] = o.rest.as_slice() {
        o.ai_service = Some(name.clone());
        o.ai = true;
    }
    if o.ai {
        let ai = choose_ai(&o)?;
        for m in ai.models()? {
            writeln!(out, "{m}")?;
        }
        return Ok(());
    }
    for s in SERVICES {
        let key = if s.key_variable.is_empty() {
            "no key needed".to_owned()
        } else if std::env::var_os(s.key_variable).is_some_and(|v| !v.is_empty()) {
            format!("key found in {}", s.key_variable)
        } else {
            format!("key in {}", s.key_variable)
        };
        writeln!(out, "  {:<11} {:<50} {key}", s.key, s.about)?;
    }
    writeln!(
        out,
        "\nUse one with --ai=<name> (identify, accuracy); --ai-model <model> picks another model and\n\
         imai-cli ai <name> lists them. Any other service that speaks OpenAI's chat/completions form\n\
         works with --ai-url <address> --ai-model <model>. {ANY_KEY_VARIABLE} is used for whichever AI is\n\
         chosen when its own variable is not set."
    )?;
    Ok(())
}

#[cfg(not(feature = "online"))]
pub(crate) fn ai(_args: &[String], _out: &mut impl Write) -> anyhow::Result<()> {
    bail!("this build has no network features (build with --features online)")
}

#[cfg(feature = "online")]
fn picture(p: &imai_id::photo::Photo, id: &Identification) -> Option<Vec<u8>> {
    imai_id::ai::subject_jpeg(&p.pixels, id.bbox)
}

#[cfg(not(feature = "online"))]
#[allow(clippy::unnecessary_wraps)] // the same type as with the network
fn second_opinion(_o: &Opts) -> anyhow::Result<Option<NoNet>> {
    Ok(None)
}

#[cfg(not(feature = "online"))]
fn picture(_: &imai_id::photo::Photo, _: &Identification) -> Option<Vec<u8>> {
    None
}

#[cfg(not(feature = "online"))]
impl SecondOpinion for NoNet {
    fn ask(
        &self,
        _: &imai_id::second::Question,
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<imai_id::second::Answer, imai_id::second::NoAnswer> {
        Err(imai_id::second::NoAnswer::Refused(
            "no network in this build".into(),
        ))
    }
    fn name(&self) -> &'static str {
        "none"
    }
}

/// What a test folder says the photo shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Truth {
    Species(Group, usize),
    Insect(String),
    Others,
    NoAnimal,
}

impl Truth {
    fn group_name(&self) -> &'static str {
        match self {
            Self::Species(g, _) => g.name(),
            Self::Insect(_) => "Insects",
            Self::Others => "Others",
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

/// Labels the test folder: `<species>/…`, `<group>/<species>/…`, `others/…` or `no animal/…`, and
/// with more groups asked for `insects/<order>/…`. Unknown names are returned to report.
fn label(root: &Path, eng: &Engine) -> (Vec<(PathBuf, Truth)>, Vec<String>) {
    let mut out = Vec::new();
    let mut unknown = Vec::new();
    let find = |name: &str, only: Option<Group>| -> Option<Truth> {
        let (g, i) = match only {
            Some(g) => (g, eng.group(g)?.taxonomy.find(name)?),
            None => eng.find(name)?,
        };
        Some(Truth::Species(g, i))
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
        let others = ["other", "others", "other animals"]
            .contains(&imai_id::taxonomy::normalise(&name).as_str());
        let unnamed = insects || as_group.is_some_and(|g| !Group::NAMED.contains(&g));
        if others || (unnamed && eng.config.others) {
            photos_in(&d, &mut photos);
            out.extend(photos.into_iter().map(|p| (p, Truth::Others)));
            continue;
        }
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
            Truth::Others => {
                let ok = id.subject == Subject::OtherAnimal;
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

fn question(
    jpeg: Vec<u8>,
    id: &Identification,
    pp: &PlacePriors,
    photo: &imai_id::photo::Photo,
    loc: &Locality,
) -> imai_id::second::Question {
    imai_id::second::Question {
        jpeg,
        place: pp.place.as_ref().map(|p| workflow::wide_place(loc, p)),
        month: photo.month,
        hints: workflow::hints(id),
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
    let ai = second_opinion(&o)?;
    let mut helped: BTreeMap<&str, Tally> = BTreeMap::new();
    let (mut asked, mut answered, mut failures) = (0usize, 0usize, 0usize);
    let mut ai_problem = None;
    let go_on = std::sync::atomic::AtomicBool::new(false);
    let (mut t_load, mut t_id) = (Vec::new(), Vec::new());
    let mut failed = Vec::new();
    let mut no_place = 0usize;
    let mut rows = Vec::new();
    for (n, (path, truth)) in photos.iter().enumerate() {
        eprint!("\r{} of {} photos ", n + 1, photos.len());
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
        let mut last = (id.clone(), PlacePriors::default());
        let placed = if with_place {
            let pp = priors_for(
                &loc,
                &o,
                photo.gps,
                photo.month,
                net.as_ref().map(|n| n as &dyn Fetch),
                &cache,
            );
            if pp.place.is_none() {
                no_place += 1;
            }
            let r = eng.rescore(&id, &pp.priors);
            last = (r.clone(), pp);
            let pp = &last.1;
            with.entry(truth.group_name()).or_default().add(truth, &r);
            with.entry("Overall").or_default().add(truth, &r);
            Some((r, pp.place.as_ref().map(imai_id::places::Place::label)))
        } else {
            None
        };
        let second = ai.as_ref().map(|c| {
            let (r, pp) = &last;
            // As the workflow does, only photos left to check are asked about.
            let r = if workflow::worth_asking(r) && ai_problem.is_none() {
                asked += 1;
                match picture(&photo, r).map(|j| c.ask(&question(j, r, pp, &photo, &loc), &go_on)) {
                    Some(Ok(a)) => {
                        answered += 1;
                        failures = 0;
                        imai_id::second::hear(&eng, c, r, &a, &pp.priors)
                    }
                    Some(Err(e)) => {
                        failures += 1;
                        // As the workflow: one that never answers is not asked for ever.
                        if e.is_final() || failures >= workflow::GIVE_UP {
                            ai_problem = Some(e.to_string());
                        }
                        r.clone()
                    }
                    _ => r.clone(),
                }
            } else {
                r.clone()
            };
            helped.entry(truth.group_name()).or_default().add(truth, &r);
            helped.entry("Overall").or_default().add(truth, &r);
            r
        });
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
            if let Some(r) = second {
                v["with_ai"] = describe(&r);
            }
            rows.push(v);
        }
    }
    eprintln!();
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
            "with_ai": if ai.is_some() { json!(helped) } else { json!(null) },
            "asked_ai": asked,
            "ai_problem": ai_problem,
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
    if ai.is_some() {
        table(out, "With the AI's second opinion as well", &helped)?;
        writeln!(
            out,
            "The AI was asked about {asked} of {} photos.{}\n",
            photos.len(),
            ai_problem
                .as_ref()
                .map(|p| format!(" It stopped answering: {p}."))
                .unwrap_or_default()
        )?;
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
