// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is installed: the model pack's manifest, which groups are present, and whether every
//! file is whole (size, then SHA-256).
//!
//! Two manifest layouts are read. Pack format 1 (models-v2, Imai 1.x) is one bird pack.
//! Pack v3 keeps format 1's top-level sections (so Imai 1.x still reads its birds) and adds
//! `"pack_format": 3` and a `packs` section: `shared` (detector, image encoder, gazetteer),
//! `router` (class prompts and insect orders) and one entry per group, each with its own files.
//! The user's chosen groups are installed; a missing group is reported, never guessed around.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::IdError;

/// The manifest's file name.
pub const MANIFEST: &str = "manifest.json";
/// Where packs are published; the manifest's `version` is the release tag.
pub const RELEASE_BASE: &str = "https://github.com/varunmarimuthu-alt/imai/releases/download/";

/// The groups that name species.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// Birds.
    Birds,
    /// Mammals.
    Mammals,
    /// Reptiles.
    Reptiles,
    /// Butterflies (Papilionoidea).
    Butterflies,
    /// Amphibians: ready, but off unless the user turns it on.
    Amphibians,
}

impl Group {
    /// Every group, in display order.
    pub const ALL: [Self; 5] = [
        Self::Birds,
        Self::Mammals,
        Self::Reptiles,
        Self::Butterflies,
        Self::Amphibians,
    ];

    /// The groups Imai names unless others are asked for. Every other animal is "Others" for now;
    /// their lists stay in the pack for a later version.
    pub const NAMED: [Self; 2] = [Self::Birds, Self::Mammals];

    /// The key in the manifest and on the command line.
    pub fn key(self) -> &'static str {
        match self {
            Self::Birds => "birds",
            Self::Mammals => "mammals",
            Self::Reptiles => "reptiles",
            Self::Butterflies => "butterflies",
            Self::Amphibians => "amphibians",
        }
    }

    /// From a manifest or command-line key.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|g| g.key() == key.trim().to_lowercase())
    }

    /// The display name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Birds => "Birds",
            Self::Mammals => "Mammals",
            Self::Reptiles => "Reptiles",
            Self::Butterflies => "Butterflies",
            Self::Amphibians => "Amphibians",
        }
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One file as the manifest lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Lower-case hex SHA-256.
    pub sha256: String,
    /// Size in bytes.
    pub bytes: u64,
}

/// The image encoder.
#[derive(Debug, Clone, PartialEq)]
pub struct EncoderSpec {
    /// ONNX file.
    pub file: String,
    /// Input name.
    pub input: String,
    /// Input side in pixels.
    pub size: usize,
    /// Normalisation.
    pub mean: [f32; 3],
    /// Normalisation.
    pub std: [f32; 3],
    /// CLIP's logit scale.
    pub logit_scale: f32,
    /// Its weights are int8: fast on a processor, very slow on a graphics card.
    pub int8: bool,
    /// It also says what is in each part of the picture, for finding heads ([`crate::head`]).
    pub patches: bool,
}

/// The animal detector (`MegaDetector`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectorSpec {
    /// ONNX file.
    pub file: String,
    /// Input name.
    pub input: String,
    /// Input side in pixels.
    pub size: usize,
    /// Output layout: `e2e` (`[1, K, 6]`) or `boxes_scores`.
    pub layout: String,
    /// `RGB` or `BGR`.
    pub channels: String,
    /// Letterbox grey.
    pub pad: u8,
    /// The animal class's index.
    pub animal_class: u32,
}

/// The router: class prompts and insect orders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterSpec {
    /// Class labels, one per embedding row: bird, mammal, reptile, amphibian, butterfly, moth,
    /// other insect, other animal, no animal.
    pub labels: Vec<String>,
    /// Text embeddings for the labels.
    pub embeddings: String,
    /// Insect orders (scientific names), one per row.
    pub insect_orders: Vec<String>,
    /// English names of the insect orders, same order.
    pub insect_order_names: Vec<String>,
    /// Text embeddings for the insect orders.
    pub insect_order_embeddings: String,
    /// Its files.
    pub files: BTreeMap<String, FileEntry>,
}

/// One group's pack.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSpec {
    /// Which group.
    pub group: Group,
    /// Species CSV.
    pub species: String,
    /// Species text embeddings (float16).
    pub embeddings: String,
    /// Per-country species lists (JSON: country code → species indices).
    pub country_lists: Option<String>,
    /// GBIF species key → species index (CSV).
    pub gbif_keys: Option<String>,
    /// The GBIF taxon keys for nearby records (Aves 212; the butterfly families; …).
    pub gbif_taxon_keys: Vec<u64>,
    /// Where the species list comes from.
    pub source: String,
    /// Its licence.
    pub licence: String,
    /// Species count, as built.
    pub species_count: usize,
    /// Build date.
    pub built: String,
    /// On for new installs.
    pub enabled_by_default: bool,
    /// Its files.
    pub files: BTreeMap<String, FileEntry>,
}

/// A parsed manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// 1 (models-v2) or 3.
    pub pack_format: u32,
    /// Release tag, e.g. "models-v3".
    pub version: String,
    /// Build date.
    pub built: String,
    /// The image encoder.
    pub encoder: EncoderSpec,
    /// The detector, if the pack has one.
    pub detector: Option<DetectorSpec>,
    /// The gazetteer CSV, if any.
    pub gazetteer: Option<String>,
    /// Country code → name.
    pub country_names: BTreeMap<String, String>,
    /// Files every group needs (detector, encoder, gazetteer).
    pub shared_files: BTreeMap<String, FileEntry>,
    /// The router; `None` in a format 1 pack (birds only).
    pub router: Option<RouterSpec>,
    /// The groups the manifest knows, installed or not.
    pub groups: Vec<GroupSpec>,
}

/// File names are plain names, so a manifest can never point outside its folder.
fn safe_name(name: &str) -> Result<&str, IdError> {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    let ok = !name.is_empty()
        && name.len() <= 120
        && !reserved
        && !name.contains(['/', '\\', ':', '\0', '<', '>', '"', '|', '?', '*'])
        && !name.starts_with('.')
        && !name.ends_with(['.', ' ']);
    if ok {
        Ok(name)
    } else {
        Err(IdError::Pack(format!(
            "unsafe file name in manifest: {name:?}"
        )))
    }
}

fn bad(why: impl Into<String>) -> IdError {
    IdError::Pack(why.into())
}

fn s<'a>(v: &'a Value, key: &str, section: &str) -> Result<&'a str, IdError> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(format!("manifest section '{section}' has no '{key}'")))
}

fn n(v: &Value, key: &str, section: &str) -> Result<u64, IdError> {
    v.get(key).and_then(Value::as_u64).ok_or_else(|| {
        bad(format!(
            "manifest section '{section}' has no number '{key}'"
        ))
    })
}

fn opt_s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn strings(v: &Value, key: &str, section: &str) -> Result<Vec<String>, IdError> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .ok_or_else(|| bad(format!("manifest section '{section}' has no list '{key}'")))
}

fn three(v: &Value, key: &str, section: &str) -> Result<[f32; 3], IdError> {
    let a: Vec<f32> = v
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            #[allow(clippy::cast_possible_truncation)] // manifest values are small
            a.iter()
                .filter_map(Value::as_f64)
                .map(|x| x as f32)
                .collect()
        })
        .unwrap_or_default();
    <[f32; 3]>::try_from(a).map_err(|_| bad(format!("manifest '{section}.{key}' is not 3 numbers")))
}

fn files(v: Option<&Value>, section: &str) -> Result<BTreeMap<String, FileEntry>, IdError> {
    let Some(obj) = v.and_then(Value::as_object) else {
        return Err(bad(format!("manifest section '{section}' lists no files")));
    };
    let mut out = BTreeMap::new();
    for (name, info) in obj {
        safe_name(name)?;
        let sha = info.get("sha256").and_then(Value::as_str).unwrap_or("");
        let bytes = info.get("bytes").and_then(Value::as_u64).unwrap_or(0);
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) || bytes == 0 {
            return Err(bad(format!(
                "manifest entry for {name} has no valid sha256 or size"
            )));
        }
        out.insert(
            name.clone(),
            FileEntry {
                sha256: sha.to_ascii_lowercase(),
                bytes,
            },
        );
    }
    Ok(out)
}

/// The listed subset of `all` for `names`; each must be listed.
fn pick(
    all: &BTreeMap<String, FileEntry>,
    names: &[&str],
) -> Result<BTreeMap<String, FileEntry>, IdError> {
    names
        .iter()
        .map(|n| {
            all.get(*n)
                .map(|e| ((*n).to_owned(), e.clone()))
                .ok_or_else(|| bad(format!("manifest uses {n} but does not list it in files")))
        })
        .collect()
}

fn encoder(c: &Value) -> Result<EncoderSpec, IdError> {
    let sec = "classifier";
    #[allow(clippy::cast_possible_truncation)] // the logit scale is about 100
    let logit_scale = c
        .get("logit_scale")
        .and_then(Value::as_f64)
        .ok_or_else(|| bad("manifest classifier has no logit_scale"))? as f32;
    Ok(EncoderSpec {
        file: safe_name(s(c, "file", sec)?)?.to_owned(),
        input: s(c, "input", sec)?.to_owned(),
        size: usize::try_from(n(c, "size", sec)?).map_err(|_| bad("encoder size"))?,
        mean: three(c, "mean", sec)?,
        std: three(c, "std", sec)?,
        logit_scale,
        // Packs before v3 do not say; their encoder is int8 too.
        int8: c.get("precision").and_then(Value::as_str) != Some("fp32"),
        patches: c.get("patches").and_then(Value::as_str) == Some(crate::head::PATCHES),
    })
}

fn detector(d: &Value) -> Result<DetectorSpec, IdError> {
    let sec = "detector";
    let layout = s(d, "layout", sec)?.to_owned();
    let channels = s(d, "channels", sec)?.to_owned();
    if !matches!(layout.as_str(), "e2e" | "boxes_scores")
        || !matches!(channels.as_str(), "RGB" | "BGR")
    {
        return Err(bad(
            "manifest detector layout or channel order not understood",
        ));
    }
    Ok(DetectorSpec {
        file: safe_name(s(d, "file", sec)?)?.to_owned(),
        input: s(d, "input", sec)?.to_owned(),
        size: usize::try_from(n(d, "size", sec)?).map_err(|_| bad("detector size"))?,
        layout,
        channels,
        pad: u8::try_from(d.get("pad").and_then(Value::as_u64).unwrap_or(114)).unwrap_or(114),
        animal_class: u32::try_from(d.get("animal_class").and_then(Value::as_u64).unwrap_or(0))
            .unwrap_or(0),
    })
}

fn country_names(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.to_uppercase(), v.as_str()?.trim().to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

impl Manifest {
    /// Parses a manifest (format 1 or pack v3).
    ///
    /// # Errors
    /// [`IdError::Pack`] if it is not one this version reads.
    pub fn parse(text: &str) -> Result<Self, IdError> {
        let m: Value = serde_json::from_str(text)
            .map_err(|e| bad(format!("manifest is not valid JSON: {e}")))?;
        if m.get("format").and_then(Value::as_u64) != Some(1) {
            return Err(bad(
                "unsupported model pack format (this Imai reads format 1)",
            ));
        }
        let version = opt_s(&m, "version").unwrap_or_else(|| "unknown".into());
        if !is_release_tag(&version) {
            return Err(bad(format!(
                "manifest version {version:?} is not a release tag"
            )));
        }
        let built = opt_s(&m, "built").unwrap_or_default();
        match m.get("pack_format").and_then(Value::as_u64) {
            None | Some(1 | 2) => Self::parse_v1(&m, version, built),
            Some(3) => Self::parse_v3(&m, version, built),
            Some(other) => Err(bad(format!(
                "model pack v{other} is newer than this Imai reads (v3)"
            ))),
        }
    }

    fn parse_v1(m: &Value, version: String, built: String) -> Result<Self, IdError> {
        let all = files(m.get("files"), "files")?;
        let encoder = encoder(
            m.get("classifier")
                .ok_or_else(|| bad("manifest has no classifier"))?,
        )?;
        let detector = m
            .get("detector")
            .filter(|d| !d.is_null())
            .map(detector)
            .transpose()?;
        let text = m
            .get("text")
            .ok_or_else(|| bad("manifest has no text section"))?;
        let places = m.get("places").filter(|p| p.is_object());
        let gazetteer = places.and_then(|p| opt_s(p, "gazetteer"));
        let mut shared: Vec<&str> = vec![encoder.file.as_str()];
        shared.extend(detector.as_ref().map(|d| d.file.as_str()));
        shared.extend(gazetteer.as_deref());
        let species = safe_name(s(text, "species", "text")?)?.to_owned();
        let embeddings = safe_name(s(text, "embeddings", "text")?)?.to_owned();
        let country_lists = places.and_then(|p| opt_s(p, "country_lists"));
        let gbif_keys = places.and_then(|p| opt_s(p, "gbif_keys"));
        let mut own: Vec<&str> = vec![&species, &embeddings];
        own.extend(country_lists.as_deref());
        own.extend(gbif_keys.as_deref());
        let birds = GroupSpec {
            group: Group::Birds,
            files: pick(&all, &own)?,
            species: species.clone(),
            embeddings: embeddings.clone(),
            country_lists: country_lists.clone(),
            gbif_keys: gbif_keys.clone(),
            gbif_taxon_keys: vec![212],
            source: "eBird/Clements taxonomy".into(),
            licence: String::new(),
            species_count: usize::try_from(
                text.get("species_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            )
            .unwrap_or(0),
            built: built.clone(),
            enabled_by_default: true,
        };
        Ok(Self {
            pack_format: 1,
            version,
            built,
            shared_files: pick(&all, &shared)?,
            encoder,
            detector,
            gazetteer,
            country_names: country_names(places.and_then(|p| p.get("country_names"))),
            router: None,
            groups: vec![birds],
        })
    }

    fn parse_v3(m: &Value, version: String, built: String) -> Result<Self, IdError> {
        let packs = m
            .get("packs")
            .ok_or_else(|| bad("pack v3 manifest has no 'packs'"))?;
        let shared = packs
            .get("shared")
            .ok_or_else(|| bad("pack v3 manifest has no shared part"))?;
        let shared_files = files(shared.get("files"), "packs.shared")?;
        let encoder = encoder(
            shared
                .get("encoder")
                .ok_or_else(|| bad("shared part has no encoder"))?,
        )?;
        let detector = shared
            .get("detector")
            .filter(|d| !d.is_null())
            .map(detector)
            .transpose()?;
        let gazetteer = opt_s(shared, "gazetteer");
        let mut used: Vec<&str> = vec![&encoder.file];
        used.extend(detector.as_ref().map(|d| d.file.as_str()));
        used.extend(gazetteer.as_deref());
        pick(&shared_files, &used)?;

        let router = packs
            .get("router")
            .map(|r| -> Result<RouterSpec, IdError> {
                let section = "packs.router";
                let spec = RouterSpec {
                    labels: strings(r, "labels", section)?,
                    embeddings: safe_name(s(r, "embeddings", section)?)?.to_owned(),
                    insect_orders: strings(r, "insect_orders", section)?,
                    insect_order_names: strings(r, "insect_order_names", section)?,
                    insect_order_embeddings: safe_name(s(r, "insect_order_embeddings", section)?)?
                        .to_owned(),
                    files: files(r.get("files"), section)?,
                };
                if spec.insect_orders.len() != spec.insect_order_names.len() {
                    return Err(bad("router insect orders and names differ in length"));
                }
                pick(
                    &spec.files,
                    &[&spec.embeddings, &spec.insect_order_embeddings],
                )?;
                Ok(spec)
            })
            .transpose()?;

        let mut groups = Vec::new();
        for g in Group::ALL {
            let Some(p) = packs.get(g.key()) else {
                continue;
            };
            let section = format!("packs.{}", g.key());
            let gf = files(p.get("files"), &section)?;
            let spec = GroupSpec {
                group: g,
                species: safe_name(s(p, "species", &section)?)?.to_owned(),
                embeddings: safe_name(s(p, "embeddings", &section)?)?.to_owned(),
                country_lists: opt_s(p, "country_lists"),
                gbif_keys: opt_s(p, "gbif_keys"),
                gbif_taxon_keys: p
                    .get("gbif_taxon_keys")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default(),
                source: s(p, "source", &section)?.to_owned(),
                licence: s(p, "licence", &section)?.to_owned(),
                species_count: usize::try_from(n(p, "species_count", &section)?).unwrap_or(0),
                built: opt_s(p, "built").unwrap_or_else(|| built.clone()),
                enabled_by_default: p
                    .get("enabled_by_default")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                files: BTreeMap::new(),
            };
            let mut used: Vec<&str> = vec![&spec.species, &spec.embeddings];
            used.extend(spec.country_lists.as_deref());
            used.extend(spec.gbif_keys.as_deref());
            pick(&gf, &used)?;
            groups.push(GroupSpec { files: gf, ..spec });
        }
        if groups.is_empty() {
            return Err(bad("pack v3 manifest lists no groups"));
        }
        Ok(Self {
            pack_format: 3,
            version,
            built,
            encoder,
            detector,
            gazetteer,
            country_names: country_names(shared.get("country_names")),
            shared_files,
            router,
            groups,
        })
    }

    /// The group's spec, if the manifest knows it.
    pub fn group(&self, g: Group) -> Option<&GroupSpec> {
        self.groups.iter().find(|s| s.group == g)
    }

    /// Where a file of this pack is published.
    pub fn url(&self, name: &str) -> String {
        format!("{RELEASE_BASE}{}/{name}", self.version)
    }
}

/// A release tag as Imai publishes them ("models-v3"): letters, digits, `.`, `_`, `-`, so a tag
/// can never turn a download URL into another path.
pub fn is_release_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && !tag.starts_with('.')
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Why a part of the pack cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Not installed (the user did not choose it, or it was removed).
    NotInstalled,
    /// Some files are missing or the wrong size.
    Incomplete(Vec<String>),
    /// Some files fail their SHA-256.
    Damaged(Vec<String>),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("not installed"),
            Self::Incomplete(v) => write!(f, "missing or incomplete: {}", v.join(", ")),
            Self::Damaged(v) => write!(f, "damaged (checksum mismatch): {}", v.join(", ")),
        }
    }
}

/// One group's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupState {
    /// Installed and whole.
    Ready,
    /// Installed and whole, but off (all but birds and mammals, unless asked for).
    Off,
    /// Not usable.
    Unusable(Problem),
}

/// An installed pack: the folder, its manifest and the state of each part.
#[derive(Debug, Clone)]
pub struct Pack {
    /// The pack's folder (Imai's own model folder).
    pub folder: PathBuf,
    /// The manifest.
    pub manifest: Manifest,
    /// The router's state (`None` in a format 1 pack).
    pub router: Option<Result<(), Problem>>,
    /// Each known group's state.
    pub groups: BTreeMap<Group, GroupState>,
}

/// Imai's model folder: `%LOCALAPPDATA%\Imai\models` on Windows, `~/Library/Caches/Imai/models`
/// on macOS, `$XDG_CACHE_HOME/imai/models` or `~/.cache/imai/models` elsewhere.
pub fn default_models_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        env("LOCALAPPDATA").map(|d| d.join("Imai").join("models"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches/Imai/models"))
    } else {
        env("XDG_CACHE_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".cache")))
            .map(|d| d.join("imai").join("models"))
    }
}

/// The pack that came with the program: a `models` folder beside it, as in the offline package.
/// Only ever read.
pub fn bundled_models_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join("models");
    dir.join(MANIFEST).is_file().then_some(dir)
}

/// The pack to use when none is named: a downloaded one in Imai's model folder (the user asked
/// for it, so it comes first), else the one that came with the program. A downloaded one from
/// before the program's (Imai 1.x keeps its birds in the same folder) does not come first.
pub fn installed_models_dir() -> Option<PathBuf> {
    let own = default_models_dir();
    let Some(bundled) = bundled_models_dir() else {
        return own;
    };
    match own {
        Some(d) if is_as_new(&d, &bundled) => Some(d),
        _ => Some(bundled),
    }
}

/// Whether the pack in `own` can do what the one in `bundled` can, and was not built earlier.
fn is_as_new(own: &Path, bundled: &Path) -> bool {
    let read = |d: &Path| {
        let m = Manifest::parse(&std::fs::read_to_string(d.join(MANIFEST)).ok()?).ok()?;
        Some((m.pack_format, m.encoder.patches, m.built))
    };
    match (read(own), read(bundled)) {
        (Some(own), Some(bundled)) => own >= bundled,
        (own, _) => own.is_some(),
    }
}

/// The SHA-256 of a file, lower-case hex.
///
/// # Errors
/// If the file cannot be read.
pub fn sha256_file(path: &Path) -> Result<String, IdError> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
    }
    Ok(hex(&h.finalize()))
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Checks files by size, then (if `hashes`) by SHA-256.
fn check(folder: &Path, files: &BTreeMap<String, FileEntry>, hashes: bool) -> Result<(), Problem> {
    let missing: Vec<String> = files
        .iter()
        .filter(|(n, e)| std::fs::metadata(folder.join(n)).map(|m| m.len()).ok() != Some(e.bytes))
        .map(|(n, _)| n.clone())
        .collect();
    if missing.len() == files.len() && !files.is_empty() {
        return Err(Problem::NotInstalled);
    }
    if !missing.is_empty() {
        return Err(Problem::Incomplete(missing));
    }
    if hashes {
        let damaged: Vec<String> = files
            .iter()
            .filter(|(n, e)| {
                sha256_file(&folder.join(n)).ok().as_deref() != Some(e.sha256.as_str())
            })
            .map(|(n, _)| n.clone())
            .collect();
        if !damaged.is_empty() {
            return Err(Problem::Damaged(damaged));
        }
    }
    Ok(())
}

impl Pack {
    /// Opens the pack in `folder`, checking every file's size and, if `verify`, its SHA-256.
    /// `enabled` lists the groups the user turned on; `None` means each group's default.
    ///
    /// # Errors
    /// [`IdError::Pack`] if there is no usable manifest or the shared part (detector and image
    /// encoder) is missing or damaged: nothing can be identified without it.
    pub fn open(folder: &Path, verify: bool, enabled: Option<&[Group]>) -> Result<Self, IdError> {
        let text = std::fs::read_to_string(folder.join(MANIFEST))
            .map_err(|_| bad("no model pack is installed (manifest.json not found)"))?;
        let manifest = Manifest::parse(&text)?;
        if let Err(p) = check(folder, &manifest.shared_files, verify) {
            return Err(bad(format!("the shared models are {p}")));
        }
        let router = manifest
            .router
            .as_ref()
            .map(|r| check(folder, &r.files, verify));
        let groups = manifest
            .groups
            .iter()
            .map(|g| {
                let on = enabled.map_or(
                    g.enabled_by_default && Group::NAMED.contains(&g.group),
                    |e| e.contains(&g.group),
                );
                let state = match check(folder, &g.files, verify) {
                    Ok(()) if on => GroupState::Ready,
                    Ok(()) => GroupState::Off,
                    Err(p) => GroupState::Unusable(p),
                };
                (g.group, state)
            })
            .collect();
        Ok(Self {
            folder: folder.to_path_buf(),
            manifest,
            router,
            groups,
        })
    }

    /// A file of this pack.
    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// The groups ready to use.
    pub fn ready(&self) -> Vec<Group> {
        self.groups
            .iter()
            .filter(|(_, s)| **s == GroupState::Ready)
            .map(|(g, _)| *g)
            .collect()
    }

    /// Groups the user wants that cannot be used, with why: what to tell the user, and what to
    /// offer to download again.
    pub fn problems(&self) -> Vec<(Group, Problem)> {
        self.groups
            .iter()
            .filter_map(|(g, s)| match s {
                GroupState::Unusable(p) if !matches!(p, Problem::NotInstalled) => {
                    Some((*g, p.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// Groups the manifest knows that are not installed.
    pub fn not_installed(&self) -> Vec<Group> {
        self.groups
            .iter()
            .filter(|(_, s)| **s == GroupState::Unusable(Problem::NotInstalled))
            .map(|(g, _)| *g)
            .collect()
    }

    /// The files to fetch to (re)install `group`, with where each is published.
    pub fn download_plan(&self, group: Group) -> Vec<(String, String, FileEntry)> {
        self.manifest.group(group).map_or_else(Vec::new, |g| {
            g.files
                .iter()
                .map(|(n, e)| (n.clone(), self.manifest.url(n), e.clone()))
                .collect()
        })
    }

    /// A one-line summary of what is installed, for logs and the CLI.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self
            .groups
            .iter()
            .map(|(g, s)| match s {
                GroupState::Ready => format!("{g}: ready"),
                GroupState::Off => format!("{g}: off"),
                GroupState::Unusable(p) => format!("{g}: {p}"),
            })
            .collect();
        format!(
            "{} ({}): {}",
            self.manifest.version,
            self.manifest.built,
            parts.join("; ")
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn entry(bytes: &[u8]) -> Value {
        let h = hex(&Sha256::digest(bytes));
        json!({"sha256": h, "bytes": bytes.len()})
    }

    #[test]
    fn reads_a_format_1_pack_as_birds_only() {
        let m = json!({
            "format": 1, "version": "models-v2", "built": "2026-12-18",
            "classifier": {"file": "enc.onnx", "input": "pixel_values", "size": 224,
                           "mean": [0,0,0], "std": [1,1,1], "logit_scale": 100.0},
            "text": {"species": "species.csv", "embeddings": "t.npy", "species_count": 2},
            "detector": {"file": "det.onnx", "input": "images", "size": 640, "layout": "e2e", "channels": "RGB"},
            "places": {"gazetteer": "places.csv", "country_lists": "c.json", "gbif_keys": "g.csv",
                       "country_names": {"in": "India"}},
            "files": {"enc.onnx": entry(b"e"), "species.csv": entry(b"s"), "t.npy": entry(b"t"),
                      "det.onnx": entry(b"d"), "places.csv": entry(b"p"), "c.json": entry(b"c"), "g.csv": entry(b"g")}
        });
        let m = Manifest::parse(&m.to_string()).unwrap();
        assert_eq!(m.pack_format, 1);
        assert!(m.router.is_none());
        assert_eq!(m.groups.len(), 1);
        assert_eq!(m.groups[0].files.len(), 4);
        assert_eq!(m.shared_files.len(), 3);
        assert_eq!(m.country_names["IN"], "India");
        assert_eq!(m.url("t.npy"), format!("{RELEASE_BASE}models-v2/t.npy"));
    }

    #[test]
    fn an_earlier_versions_models_do_not_come_before_the_programs() {
        let dir = tempfile::tempdir().unwrap();
        let pack = |name: &str, v3: bool, patches: bool, built: &str| {
            let d = dir.path().join(name);
            std::fs::create_dir(&d).unwrap();
            let mut encoder = json!({"file": "e.onnx", "input": "x", "size": 224, "mean": [0,0,0],
                                 "std": [1,1,1], "logit_scale": 100.0});
            if patches {
                encoder["patches"] = json!("patches");
            }
            let files = json!({"e.onnx": entry(b"e"), "s.csv": entry(b"s"), "t.npy": entry(b"t")});
            let m = if v3 {
                json!({"format": 1, "pack_format": 3, "version": "models-v3", "built": built, "packs": {
                    "shared": {"encoder": encoder, "files": {"e.onnx": entry(b"e")}},
                    "birds": {"species": "s.csv", "embeddings": "t.npy", "source": "x", "licence": "x",
                              "species_count": 1, "files": {"s.csv": entry(b"s"), "t.npy": entry(b"t")}}}})
            } else {
                json!({"format": 1, "version": "models-v2", "built": built, "classifier": encoder,
                       "text": {"species": "s.csv", "embeddings": "t.npy", "species_count": 1}, "files": files})
            };
            std::fs::write(d.join(MANIFEST), m.to_string()).unwrap();
            Manifest::parse(&m.to_string()).unwrap();
            d
        };
        let program = pack("program", true, true, "2026-12-26");
        assert!(!is_as_new(
            &pack("1.x", false, false, "2027-01-01"),
            &program
        ));
        assert!(!is_as_new(
            &pack("no head", true, false, "2027-01-01"),
            &program
        ));
        assert!(!is_as_new(
            &pack("older", true, true, "2026-12-24"),
            &program
        ));
        assert!(is_as_new(
            &pack("newer", true, true, "2027-01-02"),
            &program
        ));
        assert!(!is_as_new(&dir.path().join("none"), &program));
    }

    #[test]
    fn refuses_unsafe_names_and_unknown_formats() {
        for name in [
            "../x", "a/b", "a\\b", ".hidden", "C:x", "CON", "nul.txt", "com1.npy", "x.", "a*b",
        ] {
            let m = json!({"format": 1, "files": {name: entry(b"x")}});
            assert!(Manifest::parse(&m.to_string()).is_err(), "{name}");
        }
        assert!(Manifest::parse(r#"{"format": 2}"#).is_err());
        assert!(Manifest::parse(r#"{"format": 1, "version": "../../x", "files": {}}"#).is_err());
        assert!(is_release_tag("models-v3") && !is_release_tag("../x") && !is_release_tag("a/b"));
        assert!(Manifest::parse(r#"{"format": 1, "pack_format": 4}"#).is_err());
        assert!(Manifest::parse("not json").is_err());
    }
}
