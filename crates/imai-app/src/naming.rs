// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Naming the picks: after culling, the picks of each moment are named together by
//! [`imai_id::workflow`], offline, on a worker thread. A name is a suggestion until the user
//! confirms it. Photos are only read.
//!
//! What was suggested and what the user confirmed is kept per photo in Imai's settings folder
//! (`names/names-<hash>.json`, through [`crate::storage`]), so a folder opened again is not
//! named again and nothing the user typed is lost.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use imai_id::detector::Finder;
use imai_id::engine::{Engine, Identification, Status, Subject};
use imai_id::learned::{LOOKS_THE_SAME, Learned, Look, Reference};
use imai_id::locality::Locality;
use imai_id::onnx::Device;
use imai_id::pack::{Group, GroupState, Pack};
use imai_id::search::SearchModel;
use imai_id::second::Answer;
use imai_id::taxonomy::{Species, Taxonomy, normalise};
use imai_id::workflow::{self, Options, Step};
use serde::{Deserialize, Serialize};

use crate::learning::{Heard, from_text, to_text};

pub mod asking;
pub use asking::{About, Asking, Copied};

/// The group key of every animal that is neither bird nor mammal, and its name.
pub const OTHERS: (&str, &str) = ("others", "Others");

/// A name for a photo's subject.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    /// `birds`, `mammals`, `others`; empty for a name typed by the user that is in no list.
    #[serde(default)]
    pub group: String,
    /// The English name.
    pub common: String,
    /// The scientific name; empty for a typed name.
    #[serde(default)]
    pub scientific: String,
    /// Another species of the group has the same English name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared_name: bool,
}

impl Name {
    fn of(group: Group, s: &Species) -> Self {
        Self {
            group: group.key().into(),
            common: s.common.clone(),
            scientific: s.scientific.clone(),
            shared_name: s.shared_name,
        }
    }

    /// Neither bird nor mammal.
    pub fn others() -> Self {
        Self {
            group: OTHERS.0.into(),
            common: OTHERS.1.into(),
            ..Self::default()
        }
    }

    /// A name the user typed that is in no list. `None` if there is nothing in it.
    pub fn typed(text: &str) -> Option<Self> {
        let common = text.split_whitespace().collect::<Vec<_>>().join(" ");
        // "???" is no name, and no folder could be called that.
        workflow::safe_name(&common).map(|_| Self {
            common: common.chars().take(80).collect(),
            ..Self::default()
        })
    }

    /// The name to show: with the scientific name when the English one is not enough.
    pub fn text(&self) -> String {
        if self.shared_name && self.scientific != self.common {
            format!("{} ({})", self.common, self.scientific)
        } else {
            self.common.clone()
        }
    }
}

/// The folder of picks that still need a name, inside that of what they seem to be: a sorted
/// shoot has three folders, `Birds`, `Mammals` and `Others`, and no fourth.
pub const TO_NAME: &str = "To name";

impl Name {
    /// Its folder inside `Picks/`: "Birds/Indian Pitta", "Others", or "Others/Tree frog" when the
    /// user typed what it is.
    pub fn folder(&self) -> Option<String> {
        if self.group == OTHERS.0 {
            return Some(OTHERS.1.into());
        }
        Some(format!(
            "{}/{}",
            self.kind(),
            workflow::safe_name(&self.text())?
        ))
    }

    /// Which of the three folders it belongs in: "Birds", "Mammals" or "Others".
    pub fn kind(&self) -> &'static str {
        Group::from_key(&self.group)
            .filter(|g| Group::NAMED.contains(g))
            .map_or(OTHERS.1, Group::name)
    }
}

/// One guess with how likely it is, in per cent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guess {
    /// The name.
    pub name: Name,
    /// 0–100.
    pub percent: u8,
    /// Not from the models: the photo looks like one the user gave this name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yours: bool,
}

/// How a suggestion came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Sure enough to sort without asking.
    Sure,
    /// The user should look.
    Check,
    /// No animal was found.
    Nothing,
    /// The photos could not be read.
    Unreadable,
}

/// What is known about one photo's subject. Every pick of a moment has the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// How it came out.
    pub outcome: Outcome,
    /// Up to three guesses, best first.
    #[serde(default)]
    pub guesses: Vec<Guess>,
    /// Why it needs a look, in words.
    #[serde(default)]
    pub note: String,
    /// The name the user confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<Name>,
    /// Not what the other photos of its moment show, said the user, and not named yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apart: bool,
}

impl Entry {
    /// From the engine's result.
    pub fn of(m: &workflow::Moment) -> Self {
        let id = &m.id;
        if !m.photos.is_empty() && m.unreadable.len() == m.photos.len() {
            let why = m.unreadable.first().map_or("", |u| u.1.as_str());
            return Self {
                outcome: Outcome::Unreadable,
                guesses: Vec::new(),
                note: format!("could not be read: {why}"),
                confirmed: None,
                apart: false,
            };
        }
        Self {
            outcome: match id.status {
                Status::Identified => Outcome::Sure,
                Status::Check => Outcome::Check,
                Status::NoAnimal => Outcome::Nothing,
            },
            guesses: guesses(id),
            note: id.note.clone(),
            confirmed: None,
            apart: false,
        }
    }

    /// The name these photos go by: the confirmed one, else a sure suggestion.
    pub fn name(&self) -> Option<&Name> {
        self.confirmed.as_ref().or_else(|| {
            (self.outcome == Outcome::Sure)
                .then(|| self.guesses.first().map(|g| &g.name))
                .flatten()
        })
    }

    /// Its folder inside `Picks/`; those still to check share one in each of the three.
    pub fn folder(&self) -> String {
        self.name()
            .and_then(Name::folder)
            .unwrap_or_else(|| format!("{}/{TO_NAME}", self.kind()))
    }

    /// "Birds", "Mammals" or "Others": by its name, or by what it is most likely to be.
    pub fn kind(&self) -> &'static str {
        self.name()
            .or_else(|| self.guesses.first().map(|g| &g.name))
            .map_or(OTHERS.1, Name::kind)
    }

    /// Puts a name the user has given a photo like this one first.
    fn put_first(&mut self, r: &Reference) {
        let name = Name {
            group: r.group.clone(),
            common: r.common.clone(),
            scientific: r.scientific.clone(),
            shared_name: self
                .guesses
                .iter()
                .any(|g| g.name.shared_name && g.name.scientific == r.scientific),
        };
        let at = |g: &Guess| g.name.group == name.group && g.name.common == name.common;
        let first = match self.guesses.iter().position(at) {
            Some(0) => return,
            Some(i) => self.guesses.remove(i),
            None => Guess {
                name,
                percent: 0,
                yours: true,
            },
        };
        self.guesses.insert(0, first);
        self.guesses.truncate(3);
        self.outcome = Outcome::Check;
        self.note = format!("looks like the {} you confirmed", r.common);
    }

    /// The user should look at it.
    pub fn to_check(&self) -> bool {
        self.name().is_none()
    }

    /// For the Info panel: "Indian Pitta", "Indian Pitta? 72 %".
    pub fn info(&self) -> String {
        match (&self.confirmed, self.guesses.first()) {
            (Some(n), _) => n.text(),
            (None, Some(g)) if g.yours => format!("{}?", g.name.text()),
            (None, Some(g)) => format!("{}? {} %", g.name.text(), g.percent),
            (None, None) => "not named".into(),
        }
    }
}

fn percent(p: f32) -> u8 {
    // Clamped to 0–100, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (p.clamp(0.0, 1.0) * 100.0).round() as u8;
    n
}

fn guesses(id: &Identification) -> Vec<Guess> {
    match &id.subject {
        Subject::Species(g) => id
            .guesses
            .iter()
            .take(3)
            .map(|x| Guess {
                name: Name::of(*g, &x.species),
                percent: percent(x.probability),
                yours: false,
            })
            .collect(),
        Subject::OtherAnimal => vec![Guess {
            name: Name::others(),
            percent: percent(id.others()),
            yours: false,
        }],
        _ => Vec::new(),
    }
}

/// Every species the user can choose from, ready to search as they type.
#[derive(Debug, Default)]
pub struct SpeciesList {
    names: Vec<(String, Name)>,
}

impl SpeciesList {
    /// From species by group.
    pub fn new(groups: Vec<(Group, Vec<Species>)>) -> Self {
        let mut names = Vec::new();
        for (g, species) in groups {
            for s in species {
                let hay = normalise(&format!(
                    "{} {} {}",
                    s.common,
                    s.scientific,
                    s.aliases.join(" ")
                ));
                names.push((hay, Name::of(g, &s)));
            }
        }
        if !names.is_empty() {
            // Found by what it is, too; after the species with such a word in their name.
            let hay =
                "others insect butterfly moth spider reptile snake lizard frog amphibian fish";
            names.push((hay.into(), Name::others()));
        }
        Self { names }
    }

    /// The species an AI named, by either of its names.
    pub fn named(&self, common: &str, scientific: &str) -> Option<&Name> {
        let species = || self.names.iter().filter(|(_, n)| n.group != OTHERS.0);
        // A subspecies is its species here.
        let two: Vec<&str> = scientific.split_whitespace().take(2).collect();
        let two = two.join(" ");
        species()
            .find(|(_, n)| !two.is_empty() && n.scientific.eq_ignore_ascii_case(&two))
            .or_else(|| species().find(|(_, n)| n.common.eq_ignore_ascii_case(common.trim())))
            .map(|(_, n)| n)
            .or_else(|| {
                // Another English name of it, if only one species has it.
                let hits = self.search(common, 2);
                (common.split_whitespace().count() > 1 && hits.len() == 1).then(|| hits[0])
            })
    }

    /// The species named in a longer text, such as an AI's answer: up to three, in the order
    /// they come. Scientific names count before English ones, which may be ordinary words.
    pub fn mentioned(&self, text: &str) -> Vec<&Name> {
        let text = format!(" {} ", normalise(text));
        let find = |name: &str| {
            let name = normalise(name);
            (!name.is_empty())
                .then(|| {
                    text.find(&format!(" {name} "))
                        .map(|at| (at, at + name.len()))
                })
                .flatten()
        };
        let all = |of: &dyn Fn(&Name) -> &str| -> Vec<((usize, usize), &Name)> {
            self.names
                .iter()
                .filter(|(_, n)| n.group != OTHERS.0)
                .filter_map(|(_, n)| Some((find(of(n))?, n)))
                .collect()
        };
        let mut hits = all(&|n| &n.scientific);
        if hits.is_empty() {
            hits = all(&|n| &n.common);
        }
        // "Kingfisher" inside "Pied Kingfisher" is not another species.
        let spans: Vec<(usize, usize)> = hits.iter().map(|h| h.0).collect();
        hits.retain(|(s, _)| !spans.iter().any(|o| o != s && o.0 <= s.0 && s.1 <= o.1));
        hits.sort_by_key(|h| h.0.0);
        hits.into_iter().take(3).map(|h| h.1).collect()
    }

    /// Nothing to search.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Names holding every word typed: those starting with the text first, then the shortest.
    pub fn search(&self, text: &str, limit: usize) -> Vec<&Name> {
        let text = normalise(text);
        let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(bool, usize, &str, &Name)> = self
            .names
            .iter()
            .filter(|(hay, _)| words.iter().all(|w| hay.contains(w)))
            .map(|(hay, n)| {
                (
                    !hay.starts_with(text.as_str()),
                    n.common.len(),
                    n.common.as_str(),
                    n,
                )
            })
            .collect();
        hits.sort_unstable_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
        hits.into_iter().take(limit).map(|h| h.3).collect()
    }
}

/// Where the engine and the lists come from: the installed models, or fakes in tests. Called on
/// worker threads only.
pub trait Models: Send + Sync {
    /// Loads the models and the place lists.
    ///
    /// # Errors
    /// Why it cannot, in words for the user.
    fn engine(&self) -> Result<(Engine, Locality), String>;

    /// Every species of the installed groups.
    ///
    /// # Errors
    /// Why it cannot, in words for the user.
    fn species(&self) -> Result<SpeciesList, String>;

    /// Loads only what finds the animal, for Field Notes.
    ///
    /// # Errors
    /// Why it cannot, in words for the user.
    fn finder(&self) -> Result<Finder, String>;

    /// Loads the lists that say where a photo was taken.
    ///
    /// # Errors
    /// Why it cannot, in words for the user.
    fn places(&self) -> Result<Locality, String>;

    /// Loads the model that tells what an animal does and, `with_text`, searches photos by words.
    ///
    /// # Errors
    /// Why it cannot, in words for the user.
    fn search(&self, _with_text: bool) -> Result<SearchModel, String> {
        Err("Searching by words is not installed.".into())
    }

    /// Whether models may run on the graphics card, from the next time they are loaded.
    fn use_graphics_card(&self, _on: bool) {}
}

/// The models installed with Imai, or downloaded to its model folder.
#[derive(Debug, Default)]
pub struct Installed {
    processor_only: AtomicBool,
}

impl Installed {
    fn device(&self) -> Device {
        if self.processor_only.load(Ordering::Relaxed) {
            Device::Cpu
        } else {
            Device::Auto
        }
    }
}

fn installed_pack() -> Result<Pack, String> {
    let dir = imai_id::pack::installed_models_dir()
        .filter(|d| d.join(imai_id::pack::MANIFEST).is_file())
        .ok_or(
            "The species models are not installed. They come with the full Imai package, in the \
             models folder beside the program.",
        )?;
    Pack::open(&dir, false, None)
        .map_err(|e| format!("The species models could not be opened: {e}"))
}

impl Models for Installed {
    fn engine(&self) -> Result<(Engine, Locality), String> {
        let pack = installed_pack()?;
        let threads = spare_threads();
        let engine = Engine::load(
            &pack,
            &imai_id::onnx::OnnxLoader {
                threads,
                device: self.device(),
            },
            imai_id::EngineConfig::default(),
        )
        .map_err(|e| format!("The species models could not be started: {e}"))?;
        let places =
            Locality::load(&pack).map_err(|e| format!("The place lists could not be read: {e}"))?;
        Ok((engine, places))
    }

    fn places(&self) -> Result<Locality, String> {
        Locality::load(&installed_pack()?)
            .map_err(|e| format!("The place lists could not be read: {e}"))
    }

    fn species(&self) -> Result<SpeciesList, String> {
        let pack = installed_pack()?;
        let mut out = Vec::new();
        for spec in &pack.manifest.groups {
            if !matches!(pack.groups.get(&spec.group), Some(GroupState::Ready)) {
                continue;
            }
            let read = || -> Result<Taxonomy, imai_id::IdError> {
                Taxonomy::from_csv(
                    &std::fs::read_to_string(pack.path(&spec.species))?,
                    &spec.species,
                )
            };
            let t = read().map_err(|e| format!("The species lists could not be read: {e}"))?;
            out.push((spec.group, t.species));
        }
        Ok(SpeciesList::new(out))
    }

    fn finder(&self) -> Result<Finder, String> {
        Finder::load(
            &installed_pack()?,
            &imai_id::onnx::OnnxLoader {
                // Runs while the user culls: half of the processor stays free for that.
                threads: spare_threads().div_ceil(2),
                device: self.device(),
            },
        )
        .map_err(|e| format!("The model that finds animals could not be started: {e}"))
    }

    fn search(&self, with_text: bool) -> Result<SearchModel, String> {
        let models = imai_id::pack::installed_models_dir()
            .into_iter()
            .chain(imai_id::pack::bundled_models_dir())
            .find(|d| SearchModel::is_installed(d))
            .ok_or("Searching by words needs the complete Imai package.")?;
        SearchModel::load(
            &models,
            &imai_id::onnx::OnnxLoader {
                // Beside culling and scoring: a quarter of the processor.
                threads: spare_threads().div_ceil(4),
                device: Device::Cpu,
            },
            with_text,
        )
        .map_err(|e| format!("The search model could not be started: {e}"))
    }

    fn use_graphics_card(&self, on: bool) {
        self.processor_only.store(!on, Ordering::Relaxed);
    }
}

/// One processor stays free, so the window answers while the models work.
fn spare_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1))
}

/// The models to use, as an option of the app.
#[derive(Clone)]
pub struct ModelsFrom(pub Arc<dyn Models>);

impl Default for ModelsFrom {
    fn default() -> Self {
        Self(Arc::new(Installed::default()))
    }
}

impl std::fmt::Debug for ModelsFrom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ModelsFrom")
    }
}

/// One moment to name: its photos' ids and paths, sharpest first.
#[derive(Debug, Clone, Default)]
pub struct Task {
    /// The photos' ids ([`crate::session::photo_id`]).
    pub ids: Vec<String>,
    /// Their files.
    pub paths: Vec<PathBuf>,
}

/// What a run may use besides the models.
#[derive(Default)]
pub struct Knowing {
    /// A town typed by the user; empty for each photo's GPS.
    pub place: String,
    /// The AI asked about what stays unsure, if the user turned it on.
    pub second: Option<crate::ai::Second>,
    /// What the user has confirmed before, unless learning is off.
    pub learned: Option<Arc<Learned>>,
}

enum Msg {
    Ready {
        place_unknown: bool,
        /// The image encoder that makes the looks.
        model: String,
    },
    /// A moment's result, and what it looks like.
    One(usize, Entry, Option<Look>),
    /// Weighed again with the second opinion; the last two: how many are done, of how many.
    Second(usize, Entry, usize, usize),
    Done(Result<(), String>),
}

/// What a named moment looks like, so its name can be learned from later.
#[derive(Clone, Serialize, Deserialize)]
struct Seen {
    ids: Vec<String>,
    model: String,
    look: String,
}

struct Running {
    model: String,
    rx: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    ids: Vec<Vec<String>>,
    done: usize,
    started: bool,
    second: Option<(usize, usize)>,
    /// Only to learn what photos named by the user look like: nothing the user waits for.
    quiet: bool,
}

/// A folder's names, and the run in progress.
#[derive(Default)]
pub struct Names {
    root: String,
    photos: BTreeMap<String, Entry>,
    looks: Vec<Seen>,
    /// Photos whose name the user has looked over once sorted.
    reviewed: BTreeSet<String>,
    /// The keepers when sorting last came to its end: any other is a new pick. Empty before that.
    settled: BTreeSet<String>,
    /// Those that came with the last sorting of new picks.
    fresh: BTreeSet<String>,
    /// Moments (by their first photo) looked at again to learn from, in this run of Imai.
    tried: BTreeSet<String>,
    /// What the user confirmed or took back, not yet learned from.
    heard: Vec<Heard>,
    /// Changed since the record was last written.
    pub dirty: bool,
    /// Counts every change, to work the rows out again.
    pub generation: u64,
    running: Option<Running>,
    /// Why the last run stopped short or could not start, in words for the user.
    pub problem: Option<String>,
    /// The species to choose from, once read.
    pub list: Option<Arc<SpeciesList>>,
    list_rx: Option<Receiver<Result<SpeciesList, String>>>,
    /// A question about one moment, being asked or copied.
    pub asking: Option<Asking>,
    /// The last one that failed: the moment and why.
    pub ask_problem: Option<(Vec<String>, String)>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    root: String,
    photos: BTreeMap<String, Entry>,
    #[serde(default)]
    looks: Vec<Seen>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    reviewed: BTreeSet<String>,
    /// Missing in records from before there were new picks.
    #[serde(default)]
    settled: Option<BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    fresh: BTreeSet<String>,
}

impl Names {
    /// The record's file name for a folder.
    pub fn record_name(root: &Path) -> String {
        crate::session::record_name(root).replacen("session-", "names-", 1)
    }

    /// A folder's names from its saved record; one that cannot be read, or is for another
    /// folder, is ignored.
    pub fn new(root: &Path, saved: Option<&[u8]>) -> Self {
        let root = root.to_string_lossy().into_owned();
        let Some(r) = saved
            .and_then(|b| serde_json::from_slice::<Record>(b).ok())
            .filter(|r| r.root == root)
        else {
            return Self {
                root,
                ..Self::default()
            };
        };
        // An older record: what it names was sorted.
        let settled = r
            .settled
            .unwrap_or_else(|| r.photos.keys().cloned().collect());
        Self {
            root,
            photos: r.photos,
            looks: r.looks,
            reviewed: r.reviewed,
            settled,
            fresh: r.fresh,
            ..Self::default()
        }
    }

    /// Another card is in than the last time: its keepers are no new picks of that one.
    pub fn another_card(&mut self) {
        self.settled.clear();
        self.fresh.clear();
    }

    /// The record to save.
    pub fn json(&self) -> Vec<u8> {
        serde_json::to_vec(&Record {
            root: self.root.clone(),
            photos: self.photos.clone(),
            looks: self.looks.clone(),
            reviewed: self.reviewed.clone(),
            settled: Some(self.settled.clone()),
            fresh: self.fresh.clone(),
        })
        .unwrap_or_default()
    }

    /// What is known about a photo.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.photos.get(id)
    }

    /// What is known about a moment: a confirmed name of any of its photos, else any
    /// suggestion. A pick added to a moment already named shares its name.
    pub fn of_moment<'a>(&'a self, ids: &[String]) -> Option<&'a Entry> {
        let known = || ids.iter().filter_map(|i| self.photos.get(i));
        known()
            .find(|e| e.confirmed.is_some())
            .or_else(|| known().next())
    }

    /// Gives every photo of a moment the name the user chose; `None` takes the choice back.
    pub fn confirm(&mut self, ids: &[String], name: Option<Name>) {
        let mut e = self.of_moment(ids).cloned().unwrap_or(Entry {
            outcome: Outcome::Check,
            guesses: Vec::new(),
            note: String::new(),
            confirmed: None,
            apart: false,
        });
        let sure_of = (e.outcome == Outcome::Sure)
            .then(|| e.guesses.first().map(|g| g.name.scientific.clone()))
            .flatten();
        for s in self
            .looks
            .iter()
            .filter(|s| s.ids.iter().any(|i| ids.contains(i)))
        {
            let Some(first) = s.ids.first() else { continue };
            let key = format!("{} {first}", Self::record_name(Path::new(&self.root)));
            self.heard.push(match (&name, from_text(&s.look)) {
                (Some(n), Some(look)) => Heard::Confirmed(Reference {
                    key,
                    model: s.model.clone(),
                    group: n.group.clone(),
                    scientific: n.scientific.clone(),
                    common: n.common.clone(),
                    look,
                    sure_of: sure_of.clone(),
                }),
                _ => Heard::TakenBack(key),
            });
        }
        e.confirmed = name;
        e.apart = false;
        for id in ids {
            self.photos.insert(id.clone(), e.clone());
            self.reviewed.remove(id);
        }
        self.changed();
    }

    /// Gives some photos of a moment another name than the rest (which must have theirs by now),
    /// or with `None` leaves them to be named. What the moment looked like was one of its
    /// photos, nobody knows whose: that is forgotten, and both parts are looked at again
    /// ([`Self::unlearned`]).
    pub fn set_apart(&mut self, ids: &[String], name: Option<Name>) {
        let root = Self::record_name(Path::new(&self.root));
        let (heard, tried) = (&mut self.heard, &mut self.tried);
        self.looks.retain(|s| {
            let some = s.ids.iter().any(|i| ids.contains(i));
            let all = s.ids.iter().all(|i| ids.contains(i));
            if some
                && (!all || name.is_none())
                && let Some(first) = s.ids.first()
            {
                heard.push(Heard::TakenBack(format!("{root} {first}")));
                tried.remove(first);
                return false;
            }
            true
        });
        if name.is_some() {
            self.confirm(ids, name);
            return;
        }
        for id in ids {
            if let Some(e) = self.photos.get_mut(id) {
                e.confirmed = None;
                e.apart = true;
                if e.outcome == Outcome::Sure {
                    e.outcome = Outcome::Check;
                    e.note = "you said this name is wrong".into();
                }
            }
            self.reviewed.remove(id);
        }
        self.changed();
    }

    /// The user has looked these photos over: their names are right.
    pub fn review(&mut self, ids: &[String]) {
        self.reviewed.extend(ids.iter().cloned());
        self.changed();
    }

    /// Whether the user has looked a photo over once it was sorted.
    pub fn is_reviewed(&self, id: &str) -> bool {
        self.reviewed.contains(id)
    }

    /// Sorting has come to its end with these keepers. Those it had not seen before are the new
    /// ones from now on, until there are others.
    pub fn settle(&mut self, keepers: BTreeSet<String>) {
        if self.settled == keepers {
            return;
        }
        if !self.settled.is_empty() {
            let fresh: BTreeSet<_> = keepers.difference(&self.settled).cloned().collect();
            if !fresh.is_empty() {
                self.fresh = fresh;
            }
        }
        self.settled = keepers;
        self.changed();
    }

    /// Sorting has come to its end before, and this keeper was not among them.
    pub fn is_unsettled(&self, id: &str) -> bool {
        !self.settled.is_empty() && !self.settled.contains(id)
    }

    /// Whether a keeper is one of the new ones: picked since the shoot was sorted, or sorted with
    /// the last of those.
    pub fn is_new(&self, id: &str) -> bool {
        self.fresh.contains(id) || self.is_unsettled(id)
    }

    /// A moment the user named of which nothing is known to learn from.
    pub fn unlearned(&self, ids: &[String]) -> bool {
        let named = self.of_moment(ids).is_some_and(|e| e.confirmed.is_some());
        named
            && ids.first().is_some_and(|f| !self.tried.contains(f))
            && !self
                .looks
                .iter()
                .any(|s| s.ids.iter().any(|i| ids.contains(i)))
    }

    /// Looks at moments the user has named again, only to learn what they look like.
    pub fn learn_looks(
        &mut self,
        models: &ModelsFrom,
        tasks: Vec<Task>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.is_running() || tasks.is_empty() {
            return;
        }
        let firsts = tasks.iter().filter_map(|t| t.ids.first().cloned());
        self.tried.extend(firsts);
        let problem = self.problem.take();
        self.start(models, tasks, Knowing::default(), repaint);
        self.problem = problem;
        if let Some(r) = &mut self.running {
            r.quiet = true;
        }
    }

    /// What was confirmed or taken back since the last call.
    pub fn take_heard(&mut self) -> Vec<Heard> {
        std::mem::take(&mut self.heard)
    }

    /// The user has just confirmed a moment: those like it that still need a look get its name
    /// first.
    pub fn liken(&mut self, r: &Reference) {
        let mut changed = false;
        for s in &self.looks {
            let alike = s.model == r.model
                && s.ids
                    .iter()
                    .any(|id| self.photos.get(id).is_some_and(Entry::to_check))
                && from_text(&s.look).is_some_and(|l| l.likeness(&r.look) >= LOOKS_THE_SAME);
            if !alike {
                continue;
            }
            for id in &s.ids {
                if let Some(e) = self.photos.get_mut(id).filter(|e| e.to_check()) {
                    e.put_first(r);
                    changed = true;
                }
            }
        }
        if changed {
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.generation += 1;
    }

    /// A run is in progress.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Names are being found, for the user to see.
    pub fn is_naming(&self) -> bool {
        self.progress().is_some()
    }

    /// Moments done and how many there are; `None` when nothing runs. The third part is false
    /// while the models load.
    pub fn progress(&self) -> Option<(usize, usize, bool)> {
        self.running
            .as_ref()
            .filter(|r| !r.quiet)
            .map(|r| (r.done, r.ids.len(), r.started))
    }

    /// Reads the species list on a worker, once.
    pub fn load_list(&mut self, models: &ModelsFrom, repaint: Arc<dyn Fn() + Send + Sync>) {
        if self.list.is_some() || self.list_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let m = Arc::clone(&models.0);
        let spawned = std::thread::Builder::new()
            .name("imai-species".into())
            .spawn(move || {
                let _ = tx.send(m.species());
                repaint();
            });
        if spawned.is_ok() {
            self.list_rx = Some(rx);
        }
    }

    /// Names `tasks` on a worker thread.
    pub fn start(
        &mut self,
        models: &ModelsFrom,
        tasks: Vec<Task>,
        knowing: Knowing,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.is_naming() || tasks.is_empty() {
            return;
        }
        // The user does not wait for what is only looked at to learn from: later.
        if let Some(quiet) = self.running.take() {
            for first in quiet.ids.iter().filter_map(|i| i.first()) {
                self.tried.remove(first);
            }
        }
        self.problem = None;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (s, m) = (Arc::clone(&stop), Arc::clone(&models.0));
        let (ids, moments): (Vec<_>, Vec<_>) = tasks.into_iter().map(|t| (t.ids, t.paths)).unzip();
        let spawned = std::thread::Builder::new()
            .name("imai-naming".into())
            .spawn(move || {
                let result = name_all(m.as_ref(), &moments, &knowing, &s, &tx, repaint.as_ref());
                let _ = tx.send(Msg::Done(result));
                repaint();
            });
        match spawned {
            Ok(_) => {
                tracing::info!(op = "naming", moments = ids.len(), "naming started");
                self.running = Some(Running {
                    model: String::new(),
                    rx,
                    stop,
                    ids,
                    done: 0,
                    started: false,
                    second: None,
                    quiet: false,
                });
            }
            Err(e) => self.problem = Some(format!("Naming could not start: {e}")),
        }
    }

    /// Stops the run after the moment in hand; what is done is kept.
    pub fn stop(&self) {
        if let Some(r) = &self.running {
            r.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Asks an AI about one moment, or has its picture and question copied.
    pub fn ask(
        &mut self,
        models: &ModelsFrom,
        ids: &[String],
        question: About,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.asking.is_some() {
            return;
        }
        self.ask_problem = None;
        match asking::start(models, ids, question, repaint) {
            Ok(a) => self.asking = Some(a),
            Err(e) => self.ask_problem = Some((ids.to_vec(), e)),
        }
    }

    /// Takes in the answer to [`Self::ask`]. What was copied is returned, for the clipboard.
    pub fn poll_asking(&mut self) -> Option<Copied> {
        // The answer's names are looked up in it.
        self.list.as_ref()?;
        let done = self.asking.as_ref()?.done()?;
        let ids = std::mem::take(&mut self.asking.as_mut()?.ids);
        self.asking = None;
        match done {
            Ok(asking::Done::Copied(c)) => return Some(c),
            Ok(asking::Done::Answered(who, a)) => self.answered(&ids, &who, &a),
            Err(why) => self.ask_problem = Some((ids, why)),
        }
        None
    }

    /// Puts an AI's species first among a moment's guesses. The user chooses.
    fn answered(&mut self, ids: &[String], who: &str, a: &Answer) {
        let list = self.list.clone().unwrap_or_default();
        let mut e = self.of_moment(ids).cloned().unwrap_or(Entry {
            outcome: Outcome::Check,
            guesses: Vec::new(),
            note: String::new(),
            confirmed: None,
            apart: false,
        });
        let group = match a.kind.as_str() {
            "bird" => Some(Group::Birds),
            "mammal" => Some(Group::Mammals),
            _ => None,
        };
        let mut new: Vec<Guess> = Vec::new();
        let add = |new: &mut Vec<Guess>, g: Guess| {
            if new.len() < 3 && new.iter().all(|n| n.name.text() != g.name.text()) {
                new.push(g);
            }
        };
        if group.is_none()
            && [
                "reptile",
                "amphibian",
                "butterfly",
                "insect",
                "other animal",
            ]
            .contains(&a.kind.as_str())
        {
            let sure = a.species.first().map_or(1.0, |s| s.confidence);
            add(
                &mut new,
                Guess {
                    name: Name::others(),
                    percent: percent(sure),
                    yours: false,
                },
            );
        }
        for s in &a.species {
            let name = list.named(&s.common, &s.scientific).cloned().or_else(|| {
                // In no list of Imai's: as it was written.
                let common = if s.common.is_empty() {
                    &s.scientific
                } else {
                    &s.common
                };
                let mut n = Name::typed(common)?;
                if let Some(g) = group {
                    n.group = g.key().into();
                    n.scientific = s.scientific.chars().take(80).collect();
                }
                Some(n)
            });
            if let Some(name) = name {
                add(
                    &mut new,
                    Guess {
                        name,
                        percent: percent(s.confidence),
                        yours: false,
                    },
                );
            }
        }
        if new.is_empty() {
            self.ask_problem = Some((
                ids.to_vec(),
                if a.kind == "no animal" {
                    format!("{who} sees no animal in it.")
                } else {
                    format!("{who} could not name it.")
                },
            ));
            return;
        }
        e.note = format!("{who} suggests {}", new[0].name.text());
        for g in std::mem::take(&mut e.guesses) {
            add(&mut new, g);
        }
        e.guesses = new;
        e.outcome = Outcome::Check;
        for id in ids {
            self.photos.insert(id.clone(), e.clone());
        }
        self.changed();
    }

    /// Takes in what the workers have done.
    pub fn poll(&mut self) {
        if let Some(rx) = &self.list_rx {
            match rx.try_recv() {
                Ok(Ok(l)) => {
                    self.list = Some(Arc::new(l));
                    self.list_rx = None;
                }
                Ok(Err(e)) => {
                    // Shown, and not tried again until the window is opened anew.
                    self.list = Some(Arc::default());
                    self.list_rx = None;
                    self.problem.get_or_insert(e);
                }
                Err(TryRecvError::Disconnected) => self.list_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        loop {
            let Some(r) = &mut self.running else { return };
            let msg = match r.rx.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Msg::Done(Err(
                    "Naming stopped unexpectedly. The names found so far are kept.".into(),
                )),
            };
            self.take(msg);
        }
    }

    fn take(&mut self, msg: Msg) {
        let Some(r) = &mut self.running else { return };
        match msg {
            Msg::Ready {
                place_unknown,
                model,
            } => {
                r.started = true;
                r.model = model;
                if place_unknown && !r.quiet {
                    self.problem = Some(
                        "That place was not found, so names were not checked against the species \
                         seen there. Add the state or country to it."
                            .into(),
                    );
                }
            }
            Msg::One(i, entry, look) => {
                r.done += 1;
                if let Some(ids) = r.ids.get(i) {
                    self.looks
                        .retain(|s| !s.ids.iter().any(|id| ids.contains(id)));
                    if let Some(l) = look {
                        self.looks.push(Seen {
                            ids: ids.clone(),
                            model: r.model.clone(),
                            look: to_text(&l),
                        });
                        // Named by the user before Imai had looked: learned from now.
                        let name = ids
                            .iter()
                            .find_map(|i| self.photos.get(i)?.confirmed.as_ref());
                        if let (Some(n), Some(first)) = (name, ids.first()) {
                            let root = Self::record_name(Path::new(&self.root));
                            self.heard.push(Heard::Confirmed(Reference {
                                key: format!("{root} {first}"),
                                model: r.model.clone(),
                                group: n.group.clone(),
                                scientific: n.scientific.clone(),
                                common: n.common.clone(),
                                look: l,
                                sure_of: None,
                            }));
                        }
                    }
                }
                self.found(i, &entry);
            }
            Msg::Second(i, entry, done, total) => {
                r.second = Some((done, total));
                self.found(i, &entry);
            }
            Msg::Done(result) => {
                tracing::info!(
                    op = "naming",
                    done = r.done,
                    ok = result.is_ok(),
                    quiet = r.quiet,
                    "naming ended"
                );
                let quiet = r.quiet;
                self.running = None;
                self.generation += 1;
                if let Err(e) = result
                    && !quiet
                {
                    self.problem = Some(e);
                }
            }
        }
    }

    /// Takes in one moment's result.
    fn found(&mut self, i: usize, entry: &Entry) {
        // Only looked at to learn from, without the place: what was found before is better.
        let Some(r) = self.running.as_ref().filter(|r| !r.quiet) else {
            return;
        };
        // A photo the user took out of a species does not go back to it, or anywhere, unasked.
        let unasked = entry.outcome == Outcome::Sure;
        for id in r.ids.get(i).into_iter().flatten() {
            // A name confirmed while this ran is never replaced.
            let known = self.photos.get(id);
            let entry = Entry {
                confirmed: known.and_then(|e| e.confirmed.clone()),
                apart: known.is_some_and(|e| e.apart),
                outcome: if unasked && known.is_some_and(|e| e.apart) {
                    Outcome::Check
                } else {
                    entry.outcome
                },
                ..entry.clone()
            };
            self.photos.insert(id.clone(), entry);
        }
        self.changed();
    }

    /// Second opinions had and how many are asked for, once a run is that far.
    pub fn second_progress(&self) -> Option<(usize, usize)> {
        self.running.as_ref()?.second
    }

    /// Stops the run and waits for the photo in hand (on exit), so the models are let go
    /// before Imai closes; a stuck driver is not waited for longer than `most`.
    pub fn finish(&mut self, most: Duration) {
        self.stop();
        let end = std::time::Instant::now() + most;
        while self.is_running() && std::time::Instant::now() < end {
            self.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

// A folder closed in the middle of a run: the worker stops by itself.
impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The worker's body.
fn name_all(
    models: &dyn Models,
    moments: &[Vec<PathBuf>],
    knowing: &Knowing,
    stop: &AtomicBool,
    tx: &mpsc::Sender<Msg>,
    repaint: &(dyn Fn() + Send + Sync),
) -> Result<(), String> {
    let (mut engine, places) = models.engine()?;
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let typed = Some(knowing.place.trim()).filter(|p| !p.is_empty());
    let learned = knowing.learned.as_deref();
    let place_unknown = typed.is_some() && places.place(None, typed).is_none();
    let model = engine.encoder_id.clone();
    let _ = tx.send(Msg::Ready {
        place_unknown,
        model: model.clone(),
    });
    repaint();
    // An AI that cannot be asked costs nothing but its opinion.
    let (ai, no_ai) = match knowing.second.as_ref().map(crate::ai::Second::connect) {
        None => (None, None),
        Some(Ok(ai)) => (Some(ai), None),
        Some(Err(e)) => (None, Some(e)),
    };
    let picture = |p: &imai_id::photo::Photo, id: &Identification| {
        imai_id::ai::subject_jpeg(&p.pixels, id.bbox)
    };
    let options = Options {
        typed_place: typed,
        learned,
        second: ai
            .as_ref()
            .map(|a| (a as &dyn imai_id::second::SecondOpinion, &picture as _)),
        ..Options::default()
    };
    workflow::run(&mut engine, &places, moments, &options, &mut |step| {
        let _ = tx.send(match step {
            Step::Offline { index, moment, .. } => {
                let mut entry = Entry::of(moment);
                let look = Look::new(&moment.id.embedding);
                // Names in no list cannot be weighed by the engine: a frog, or a typed name.
                if entry.outcome != Outcome::Sure
                    && let Some(r) = learned
                        .zip(look.as_ref())
                        .and_then(|(l, look)| l.same_as(&model, look))
                    && Group::from_key(&r.group).is_none()
                {
                    entry.put_first(r);
                }
                Msg::One(index, entry, look)
            }
            Step::Second {
                index,
                moment,
                done,
                total,
            } => Msg::Second(index, Entry::of(moment), done, total),
        });
        repaint();
        !stop.load(Ordering::Relaxed)
    })
    .map_err(|e| format!("Naming stopped: {e}"))
    .and_then(|r| {
        // Everything is named as far as it goes; the user should know why no one was asked.
        no_ai.or(r.second_problem).map_or(Ok(()), |e| {
            Err(format!("No second opinion for some picks. {e}"))
        })
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    fn name(common: &str) -> Name {
        Name {
            group: "birds".into(),
            common: common.into(),
            scientific: "Genus species".into(),
            shared_name: false,
        }
    }

    fn entry(outcome: Outcome, common: &str) -> Entry {
        Entry {
            outcome,
            guesses: vec![Guess {
                name: name(common),
                percent: 72,
                yours: false,
            }],
            note: String::new(),
            confirmed: None,
            apart: false,
        }
    }

    #[test]
    fn a_new_pick_of_a_named_moment_shares_its_name_and_a_choice_can_be_taken_back() {
        let mut n = Names::new(Path::new("/photos"), None);
        n.photos.insert("a".into(), entry(Outcome::Sure, "Pitta"));
        let ids = ["a".to_owned(), "b".to_owned()];
        assert_eq!(n.of_moment(&ids).unwrap().name(), Some(&name("Pitta")));
        n.confirm(&ids, Some(name("Robin")));
        assert_eq!(n.get("b").unwrap().name(), Some(&name("Robin")));
        n.confirm(&ids, None);
        assert_eq!(n.get("b").unwrap().name(), Some(&name("Pitta")));
    }

    #[test]
    fn the_record_comes_back_and_another_folders_is_ignored() {
        let mut n = Names::new(Path::new("/photos"), None);
        n.confirm(&["a".to_owned()], Some(name("Robin")));
        let saved = n.json();
        let again = Names::new(Path::new("/photos"), Some(&saved));
        assert_eq!(again.get("a").unwrap().info(), "Robin");
        assert!(
            Names::new(Path::new("/other"), Some(&saved))
                .get("a")
                .is_none()
        );
        assert!(
            Names::new(Path::new("/photos"), Some(b"{oops"))
                .get("a")
                .is_none()
        );
        assert!(Names::record_name(Path::new("/photos")).starts_with("names-"));
    }

    #[test]
    fn only_sure_or_confirmed_names_count_as_named() {
        assert!(!entry(Outcome::Sure, "Pitta").to_check());
        assert!(entry(Outcome::Check, "Pitta").to_check());
        assert_eq!(entry(Outcome::Check, "Pitta").info(), "Pitta? 72 %");
    }

    #[test]
    fn folders_follow_the_name_and_are_safe() {
        assert_eq!(name("Indian Pitta").folder().unwrap(), "Birds/Indian Pitta");
        let shared = Name {
            shared_name: true,
            ..name("Slate Flash")
        };
        assert_eq!(
            shared.folder().unwrap(),
            "Birds/Slate Flash (Genus species)"
        );
        let typed = |t: &str| Name::typed(t).unwrap().folder();
        assert_eq!(Name::others().folder().unwrap(), "Others");
        // From before only birds and mammals were named.
        let older = Name {
            group: "reptiles".into(),
            ..name("Mugger")
        };
        assert_eq!(older.folder().unwrap(), "Others/Mugger");
        assert_eq!(typed("Tree frog").unwrap(), "Others/Tree frog");
        assert_eq!(typed("../../etc: x").unwrap(), "Others/etc x");
        assert_eq!(Name::typed("???"), None);
        assert_eq!(entry(Outcome::Check, "Pitta").folder(), "Birds/To name");
        assert_eq!(entry(Outcome::Sure, "Pitta").folder(), "Birds/Pitta");
    }

    fn some_species() -> SpeciesList {
        let s = |common: &str, scientific: &str, alias: &str| Species {
            code: String::new(),
            common: common.into(),
            scientific: scientific.into(),
            order: String::new(),
            family: String::new(),
            aliases: vec![alias.into()],
            shared_name: false,
        };
        SpeciesList::new(vec![
            (
                Group::Birds,
                vec![
                    s("Shikra", "Tachyspiza badia", "Little Banded Goshawk"),
                    s("Besra", "Tachyspiza virgata", ""),
                    s("Pied Kingfisher", "Ceryle rudis", ""),
                    s("Kingfisher", "Testus testus", ""),
                ],
            ),
            (
                Group::Mammals,
                vec![s("Gaur", "Bos gaurus", "Indian Bison")],
            ),
        ])
    }

    #[test]
    fn species_are_found_in_what_an_ai_says() {
        let l = some_species();
        let of = |c, s| l.named(c, s).map(|n| n.common.clone());
        assert_eq!(
            of("Indian Shikra", "Tachyspiza badia dussumieri").unwrap(),
            "Shikra"
        );
        assert_eq!(of("besra", "").unwrap(), "Besra");
        assert_eq!(of("Indian Bison", "Bos frontalis").unwrap(), "Gaur");
        assert_eq!(of("Goshawk", ""), None, "too little to go by");
        assert_eq!(of("", ""), None);

        let said =
            |t: &str| -> Vec<String> { l.mentioned(t).iter().map(|n| n.common.clone()).collect() };
        assert_eq!(
            said(
                "1. **Besra** (*Tachyspiza virgata*), 60 %: thick gular stripe.\n2. Shikra \
                  (Tachyspiza badia) 35 %. Not as heavy as a gaur!"
            ),
            ["Besra", "Shikra"]
        );
        assert_eq!(
            said("It is a Pied Kingfisher, surely."),
            ["Pied Kingfisher"]
        );
        assert_eq!(
            said("I cannot tell. The others are insects."),
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_ais_answer_goes_first_and_the_user_chooses() {
        let mut n = Names::new(Path::new("/photos"), None);
        n.list = Some(Arc::new(some_species()));
        n.photos.insert("a".into(), entry(Outcome::Sure, "Robin"));
        let ids = ["a".to_owned(), "b".to_owned()];
        let species = |common: &str, scientific: &str, confidence| imai_id::second::Named {
            common: common.into(),
            scientific: scientific.into(),
            confidence,
        };
        let answer = |kind: &str, species| Answer {
            by: None,
            kind: kind.into(),
            order: String::new(),
            species,
        };
        n.answered(
            &ids,
            "Claude",
            &answer(
                "bird",
                vec![
                    species("Shikra", "", 0.98),
                    species("Crested Test", "Novus novus", 0.1),
                ],
            ),
        );
        let e = n.get("b").unwrap().clone();
        assert!(e.to_check(), "however sure it is");
        let of = |e: &Entry| -> Vec<(String, u8)> {
            e.guesses
                .iter()
                .map(|g| (g.name.common.clone(), g.percent))
                .collect()
        };
        assert_eq!(
            of(&e),
            [
                ("Shikra".into(), 98),
                ("Crested Test".into(), 10),
                ("Robin".into(), 72)
            ]
        );
        assert_eq!(e.guesses[1].name.folder().unwrap(), "Birds/Crested Test");

        // A name already confirmed stays.
        n.confirm(&ids, Some(name("Robin")));
        n.answered(
            &ids,
            "Claude",
            &answer("reptile", vec![species("Mugger", "", 0.8)]),
        );
        let e = n.get("a").unwrap();
        assert_eq!(e.name(), Some(&name("Robin")));
        assert_eq!(e.guesses[0].name, Name::others());
        assert_eq!(e.guesses[1].name.folder().unwrap(), "Others/Mugger");

        n.answered(&ids, "Claude", &answer("no animal", vec![]));
        assert!(n.ask_problem.as_ref().unwrap().1.contains("sees no animal"));
    }

    #[test]
    fn typed_names_are_tidied() {
        assert_eq!(
            Name::typed("  Common   Frog ").unwrap().text(),
            "Common Frog"
        );
        assert_eq!(Name::typed("   "), None);
        assert_eq!(Name::typed("???"), None, "no folder can be called that");
    }

    #[test]
    fn search_finds_other_names_and_puts_the_closest_first() {
        let s = |common: &str, scientific: &str, alias: &str| Species {
            code: String::new(),
            common: common.into(),
            scientific: scientific.into(),
            order: String::new(),
            family: String::new(),
            aliases: vec![alias.into()],
            shared_name: false,
        };
        let l = SpeciesList::new(vec![(
            Group::Birds,
            vec![
                s("White-throated Kingfisher", "Halcyon smyrnensis", ""),
                s("Common Kingfisher", "Alcedo atthis", "River Kingfisher"),
                s("Kingfisher Test", "X y", ""),
            ],
        )]);
        let found =
            |t: &str| -> Vec<String> { l.search(t, 9).iter().map(|n| n.common.clone()).collect() };
        assert_eq!(found("kingfisher")[0], "Kingfisher Test");
        assert_eq!(found("river king"), ["Common Kingfisher"]);
        assert_eq!(found("white throated"), ["White-throated Kingfisher"]);
        assert_eq!(found(" "), Vec::<String>::new());
    }
}
