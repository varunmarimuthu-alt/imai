// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Naming the picks: after culling, the picks of each moment are named together by
//! [`imai_id::workflow`], offline, on a worker thread. A name is a suggestion until the user
//! confirms it. Photos are only read.
//!
//! What was suggested and what the user confirmed is kept per photo in Imai's settings folder
//! (`names/names-<hash>.json`, through [`crate::storage`]), so a folder opened again is not
//! named again and nothing the user typed is lost.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use imai_id::engine::{Engine, Identification, Status, Subject};
use imai_id::locality::Locality;
use imai_id::pack::{Group, GroupState, Pack};
use imai_id::taxonomy::{Species, Taxonomy, normalise};
use imai_id::workflow::{self, Options, Step};
use serde::{Deserialize, Serialize};

/// The group key of insects named to their order.
pub const INSECTS: &str = "insects";

/// A name for a photo's subject.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    /// `birds`, `mammals`…, `insects`; empty for a name typed by the user that is in no list.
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

    /// A name the user typed that is in no list. `None` if there is nothing in it.
    pub fn typed(text: &str) -> Option<Self> {
        let common = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!common.is_empty()).then(|| Self {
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

/// The folder of picks that still need a name.
pub const TO_NAME: &str = "To name";

impl Name {
    /// Its folder inside `Picks/`: "Birds/Indian Pitta", "Insects",
    /// "Other/Tree frog" for a name in no list.
    pub fn folder(&self) -> Option<String> {
        let group = match Group::from_key(&self.group) {
            Some(g) => g.name(),
            // Named to their order only, so they share one folder.
            None if self.group == INSECTS => return Some("Insects".into()),
            None => "Other",
        };
        Some(format!("{group}/{}", workflow::safe_name(&self.text())?))
    }
}

/// One guess with how likely it is, in per cent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guess {
    /// The name.
    pub name: Name,
    /// 0–100.
    pub percent: u8,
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

    /// Its folder inside `Picks/`; those still to check share one.
    pub fn folder(&self) -> String {
        self.name()
            .and_then(Name::folder)
            .unwrap_or_else(|| TO_NAME.to_owned())
    }

    /// The user should look at it.
    pub fn to_check(&self) -> bool {
        self.name().is_none()
    }

    /// For the Info panel: "Indian Pitta", "Indian Pitta? 72 %".
    pub fn info(&self) -> String {
        match (&self.confirmed, self.guesses.first()) {
            (Some(n), _) => n.text(),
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
            })
            .collect(),
        Subject::Insect {
            order,
            name,
            probability,
        } => vec![Guess {
            name: Name {
                group: INSECTS.into(),
                common: name.clone(),
                scientific: order.clone(),
                shared_name: false,
            },
            percent: percent(*probability),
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
        Self { names }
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
}

/// The models installed with Imai, or downloaded to its model folder.
#[derive(Debug, Clone, Copy, Default)]
pub struct Installed;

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
        // One processor stays free, so the window answers while the picks are named.
        let threads =
            std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1));
        let engine = Engine::load(
            &pack,
            &imai_id::onnx::OnnxLoader {
                threads,
                ..Default::default()
            },
            imai_id::EngineConfig::default(),
        )
        .map_err(|e| format!("The species models could not be started: {e}"))?;
        let places =
            Locality::load(&pack).map_err(|e| format!("The place lists could not be read: {e}"))?;
        Ok((engine, places))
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
}

/// The models to use, as an option of the app.
#[derive(Clone)]
pub struct ModelsFrom(pub Arc<dyn Models>);

impl Default for ModelsFrom {
    fn default() -> Self {
        Self(Arc::new(Installed))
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

enum Msg {
    Ready {
        place_unknown: bool,
    },
    One(usize, Entry),
    /// Weighed again with the second opinion; the last two: how many are done, of how many.
    Second(usize, Entry, usize, usize),
    Done(Result<(), String>),
}

struct Running {
    rx: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    ids: Vec<Vec<String>>,
    done: usize,
    started: bool,
    second: Option<(usize, usize)>,
}

/// A folder's names, and the run in progress.
#[derive(Default)]
pub struct Names {
    root: String,
    photos: BTreeMap<String, Entry>,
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
}

#[derive(Serialize, Deserialize)]
struct Record {
    root: String,
    photos: BTreeMap<String, Entry>,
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
        let photos = saved
            .and_then(|b| serde_json::from_slice::<Record>(b).ok())
            .filter(|r| r.root == root)
            .map(|r| r.photos)
            .unwrap_or_default();
        Self {
            root,
            photos,
            ..Self::default()
        }
    }

    /// The record to save.
    pub fn json(&self) -> Vec<u8> {
        serde_json::to_vec(&Record {
            root: self.root.clone(),
            photos: self.photos.clone(),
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
        });
        e.confirmed = name;
        for id in ids {
            self.photos.insert(id.clone(), e.clone());
        }
        self.changed();
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.generation += 1;
    }

    /// A run is in progress.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Moments done and how many there are; `None` when nothing runs. The third part is false
    /// while the models load.
    pub fn progress(&self) -> Option<(usize, usize, bool)> {
        self.running
            .as_ref()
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

    /// Names `tasks` on a worker thread. `place`: a town typed by the user, else each photo's
    /// GPS is used. `second`: the AI asked about what stays unsure, if the user turned it on.
    pub fn start(
        &mut self,
        models: &ModelsFrom,
        tasks: Vec<Task>,
        place: &str,
        second: Option<crate::ai::Second>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.is_running() || tasks.is_empty() {
            return;
        }
        self.problem = None;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (s, m) = (Arc::clone(&stop), Arc::clone(&models.0));
        let place = place.trim().to_owned();
        let (ids, moments): (Vec<_>, Vec<_>) = tasks.into_iter().map(|t| (t.ids, t.paths)).unzip();
        let spawned = std::thread::Builder::new()
            .name("imai-naming".into())
            .spawn(move || {
                let result = name_all(
                    m.as_ref(),
                    &moments,
                    &place,
                    second.as_ref(),
                    &s,
                    &tx,
                    repaint.as_ref(),
                );
                let _ = tx.send(Msg::Done(result));
                repaint();
            });
        match spawned {
            Ok(_) => {
                tracing::info!(op = "naming", moments = ids.len(), "naming started");
                self.running = Some(Running {
                    rx,
                    stop,
                    ids,
                    done: 0,
                    started: false,
                    second: None,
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
            Msg::Ready { place_unknown } => {
                r.started = true;
                if place_unknown {
                    self.problem = Some(
                        "That place was not found, so names were not checked against the species \
                         seen there. Try the nearest larger town."
                            .into(),
                    );
                }
            }
            Msg::One(i, entry) => {
                r.done += 1;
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
                    "naming ended"
                );
                self.running = None;
                self.generation += 1;
                if let Err(e) = result {
                    self.problem = Some(e);
                }
            }
        }
    }

    /// Takes in one moment's result.
    fn found(&mut self, i: usize, entry: &Entry) {
        let Some(r) = &self.running else { return };
        for id in r.ids.get(i).into_iter().flatten() {
            // A name confirmed while this ran is never replaced.
            let confirmed = self.photos.get(id).and_then(|e| e.confirmed.clone());
            let entry = Entry {
                confirmed,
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
    place: &str,
    second: Option<&crate::ai::Second>,
    stop: &AtomicBool,
    tx: &mpsc::Sender<Msg>,
    repaint: &(dyn Fn() + Send + Sync),
) -> Result<(), String> {
    let (mut engine, places) = models.engine()?;
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let typed = (!place.is_empty()).then_some(place);
    let place_unknown = typed.is_some() && places.place(None, typed).is_none();
    let _ = tx.send(Msg::Ready { place_unknown });
    repaint();
    // An AI that cannot be asked costs nothing but its opinion.
    let (ai, no_ai) = match second.map(crate::ai::Second::connect) {
        None => (None, None),
        Some(Ok(ai)) => (Some(ai), None),
        Some(Err(e)) => (None, Some(e)),
    };
    let picture = |p: &imai_id::photo::Photo, id: &Identification| {
        imai_id::ai::subject_jpeg(&p.pixels, id.bbox)
    };
    let options = Options {
        typed_place: typed,
        second: ai
            .as_ref()
            .map(|a| (a as &dyn imai_id::second::SecondOpinion, &picture as _)),
        ..Options::default()
    };
    workflow::run(&mut engine, &places, moments, &options, &mut |step| {
        let _ = tx.send(match step {
            Step::Offline { index, moment, .. } => Msg::One(index, Entry::of(moment)),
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
            }],
            note: String::new(),
            confirmed: None,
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
        assert_eq!(typed("Tree frog").unwrap(), "Other/Tree frog");
        assert_eq!(typed("../../etc: x").unwrap(), "Other/etc x");
        assert_eq!(typed("???"), None);
        assert_eq!(entry(Outcome::Check, "Pitta").folder(), TO_NAME);
        assert_eq!(entry(Outcome::Sure, "Pitta").folder(), "Birds/Pitta");
    }

    #[test]
    fn typed_names_are_tidied() {
        assert_eq!(
            Name::typed("  Common   Frog ").unwrap().text(),
            "Common Frog"
        );
        assert_eq!(Name::typed("   "), None);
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
