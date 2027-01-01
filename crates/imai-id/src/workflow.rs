// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A culled list in, names out. The photos are the picks, grouped into moments, sharpest first;
//! being picks, they are in focus, so a moment is settled by its best frame when that frame is
//! very sure, and by up to three frames together when it is not. Everything runs offline first.
//! Then, only if the user turned it on, the moments still unsure go to the second opinion, a few
//! at a time, and each answer is weighed ([`crate::second::hear`]). A service that is down, out of
//! quota or refuses the key costs nothing but the second opinion: the offline answers stand.
//!
//! Meant for a worker thread: progress goes to a callback, which can also stop the run.
//! Photos are only read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use crate::IdError;
use crate::engine::{Engine, Identification, Status, Subject};
use crate::learned::Learned;
use crate::lists::Fetch;
use crate::locality::{Locality, PlacePriors};
use crate::pack::Group;
use crate::photo::{self, Photo};
use crate::places::Place;
use crate::second::{Question, SecondOpinion, hear};
use crate::taxonomy::Species;

/// A first frame this sure needs no other frame.
const SETTLED: f32 = 0.90;
/// Failures in a row before the second opinion is given up.
pub const GIVE_UP: usize = 6;

/// Makes the picture sent for a second opinion from the photo and the subject's box.
pub type MakeJpeg<'a> = &'a (dyn Fn(&Photo, &Identification) -> Option<Vec<u8>> + Sync);

/// How to run.
#[derive(Clone, Copy)]
pub struct Options<'a> {
    /// A town typed by the user, for photos without GPS.
    pub typed_place: Option<&'a str>,
    /// Opt-in GBIF records near the place, with their cache folder.
    pub nearby: Option<(&'a dyn Fetch, &'a Path)>,
    /// Opt-in second opinion, and how its picture is made.
    pub second: Option<(&'a dyn SecondOpinion, MakeJpeg<'a>)>,
    /// What the user has confirmed before.
    pub learned: Option<&'a Learned>,
    /// Most moments sent for a second opinion in one run (0: no limit).
    pub second_limit: usize,
    /// Most frames of a moment looked at.
    pub frames: usize,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            typed_place: None,
            nearby: None,
            second: None,
            learned: None,
            second_limit: 0,
            frames: 3,
        }
    }
}

/// Who settled a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// The engine on this computer.
    Offline,
    /// The second opinion changed or confirmed it.
    Second,
}

/// One moment's result.
#[derive(Debug, Clone)]
pub struct Moment {
    /// Its photos, as given.
    pub photos: Vec<PathBuf>,
    /// The suggestion, shared by all its photos.
    pub id: Identification,
    /// Who settled it.
    pub by: By,
    /// Where it was taken, when known.
    pub place: Option<Place>,
    /// Photos of it that could not be read, by position in `photos`, and why.
    pub unreadable: Vec<(usize, String)>,
}

/// What the callback is told.
#[derive(Debug)]
pub enum Step<'a> {
    /// Moment `index` is done offline (`done` of `total`).
    Offline {
        /// Which moment.
        index: usize,
        /// How many are done.
        done: usize,
        /// How many there are.
        total: usize,
        /// Its result so far.
        moment: &'a Moment,
    },
    /// Moment `index` has been weighed again with a second opinion (`done` of `total`).
    Second {
        /// Which moment.
        index: usize,
        /// How many are done.
        done: usize,
        /// How many were asked about.
        total: usize,
        /// Its result.
        moment: &'a Moment,
    },
}

/// A finished run.
#[derive(Debug, Default)]
pub struct Report {
    /// Every moment that was reached, in the order given.
    pub moments: Vec<Moment>,
    /// Moments asked about.
    pub asked: usize,
    /// Of those, settled by the second opinion.
    pub settled: usize,
    /// Why the second opinion was missing for some or all, in words for the user.
    pub second_problem: Option<String>,
    /// The callback stopped the run.
    pub stopped: bool,
}

struct Waiting {
    index: usize,
    question: Question,
    priors: usize,
}

/// A tenth of a degree each way, and the country.
type Cell = (i64, i64, String);

/// Priors are the same for a whole outing, so they are worked out once per place and month.
#[derive(Default)]
struct Places {
    /// The place typed, once it was looked up.
    typed: std::cell::OnceCell<Option<Place>>,
    known: Vec<(Option<Cell>, Option<u32>, PlacePriors)>,
}

impl Places {
    fn at(
        &mut self,
        loc: &Locality,
        gps: Option<(f64, f64)>,
        month: Option<u32>,
        o: &Options<'_>,
    ) -> usize {
        // What was typed is looked up once, not for every moment.
        let place = match gps {
            Some(_) => loc.place(gps, None),
            None => self
                .typed
                .get_or_init(|| loc.place(None, o.typed_place))
                .clone(),
        };
        #[allow(clippy::cast_possible_truncation)] // tenths of a degree
        let key = place.as_ref().map(|p| {
            (
                (p.lat * 10.0).round() as i64,
                (p.lon * 10.0).round() as i64,
                p.country.clone(),
            )
        });
        if let Some(i) = self.known.iter().position(|k| k.0 == key && k.1 == month) {
            return i;
        }
        let priors = place.map_or_else(PlacePriors::default, |p| loc.priors(&p, month, o.nearby));
        self.known.push((key, month, priors));
        self.known.len() - 1
    }

    fn priors(&self, i: usize) -> &BTreeMap<Group, Vec<f32>> {
        &self.known[i].2.priors
    }
}

/// Region and country only: enough for a naturalist, too little to find the spot.
pub fn wide_place(loc: &Locality, p: &Place) -> String {
    let country = loc.country_name(&p.country).unwrap_or(&p.country);
    if p.admin1.is_empty() {
        country.to_owned()
    } else {
        format!("{}, {country}", p.admin1)
    }
}

/// Worth asking about: an animal the offline engine did not settle. A photo with nothing in it
/// is not sent, nor one that may show a person.
pub fn worth_asking(id: &Identification) -> bool {
    id.status == Status::Check && !id.perhaps_person
}

/// Identifies `moments` (each its photos, best first).
///
/// # Errors
/// If a model fails. Unreadable photos and a failing second opinion are reported, not errors.
pub fn run(
    eng: &mut Engine,
    loc: &Locality,
    moments: &[Vec<PathBuf>],
    o: &Options<'_>,
    progress: &mut dyn FnMut(Step<'_>) -> bool,
) -> Result<Report, IdError> {
    let mut report = Report::default();
    let mut places = Places::default();
    let mut waiting: Vec<Waiting> = Vec::new();
    let firsts: Vec<Option<&PathBuf>> = moments.iter().map(|m| m.first()).collect();
    std::thread::scope(|scope| -> Result<(), IdError> {
        // The next photos are decoded while the models work on this one.
        let (tx, rx) = mpsc::sync_channel::<Option<Result<Photo, IdError>>>(2);
        scope.spawn(move || {
            for f in firsts {
                if tx.send(f.map(|p| photo::load(p))).is_err() {
                    return; // stopped
                }
            }
        });
        for (index, photos) in moments.iter().enumerate() {
            let Ok(first) = rx.recv() else { break };
            let (moment, wait) = one_moment(eng, loc, &mut places, photos, first, o)?;
            if let Some((question, priors)) = wait {
                waiting.push(Waiting {
                    index,
                    question,
                    priors,
                });
            }
            report.moments.push(moment);
            let go_on = progress(Step::Offline {
                index,
                done: index + 1,
                total: moments.len(),
                moment: &report.moments[index],
            });
            if !go_on {
                report.stopped = true;
                break;
            }
        }
        Ok(())
    })?;
    if report.stopped {
        return Ok(report);
    }
    if let Some((who, _)) = o.second {
        // The likeliest to be settled first, in case the quota or the limit ends it early.
        waiting.sort_by(|a, b| {
            let p = |w: &Waiting| {
                report.moments[w.index]
                    .id
                    .best()
                    .map_or(0.0, |g| g.probability)
            };
            p(b).total_cmp(&p(a)).then(a.index.cmp(&b.index))
        });
        if o.second_limit > 0 {
            waiting.truncate(o.second_limit);
        }
        ask(eng, &places, &waiting, who, &mut report, progress);
    }
    Ok(report)
}

type Looked = (Moment, Option<(Question, usize)>);

fn one_moment(
    eng: &mut Engine,
    loc: &Locality,
    places: &mut Places,
    photos: &[PathBuf],
    first: Option<Result<Photo, IdError>>,
    o: &Options<'_>,
) -> Result<Looked, IdError> {
    let mut unreadable = Vec::new();
    let mut looks: Vec<Identification> = Vec::new();
    let mut best: Option<(Photo, Identification)> = None;
    let mut at = None;
    let mut first = first;
    for (i, path) in photos.iter().enumerate() {
        if looks.len() >= o.frames.max(1) {
            break;
        }
        let loaded = first.take().unwrap_or_else(|| photo::load(path));
        let photo = match loaded {
            Ok(p) => p,
            Err(e) => {
                unreadable.push((i, e.to_string()));
                continue;
            }
        };
        let pi = *at.get_or_insert_with(|| places.at(loc, photo.gps, photo.month, o));
        let id = eng.identify(&photo.pixels, photo.focus, places.priors(pi))?;
        let settled =
            id.status == Status::Identified && id.best().is_none_or(|g| g.probability >= SETTLED);
        let better = best
            .as_ref()
            .is_none_or(|(_, b)| b.status == Status::NoAnimal && id.status != Status::NoAnimal);
        looks.push(id.clone());
        if better {
            best = Some((photo, id));
        }
        if settled {
            break;
        }
    }
    let pi = at.unwrap_or_else(|| places.at(loc, None, None, o));
    let id = eng
        .together(&looks, places.priors(pi))
        .unwrap_or_else(|| Identification::nothing("the photo could not be read"));
    let id = match o.learned {
        Some(l) => l.apply(eng, &id, places.priors(pi)),
        None => id,
    };
    let place = places.known[pi].2.place.clone();
    let question = match (&o.second, &best) {
        (Some((_, make)), Some((photo, shown))) if worth_asking(&id) => {
            make(photo, shown).map(|jpeg| {
                let q = Question {
                    jpeg,
                    place: place.as_ref().map(|p| wide_place(loc, p)),
                    month: photo.month,
                    hints: hints(&id),
                };
                (q, pi)
            })
        }
        _ => None,
    };
    Ok((
        Moment {
            photos: photos.to_vec(),
            id,
            by: By::Offline,
            place,
            unreadable,
        },
        question,
    ))
}

/// The offline guesses in words, for the question.
pub fn hints(id: &Identification) -> Vec<String> {
    match &id.subject {
        Subject::Insect { order, name, .. } => vec![format!("{name} ({order})")],
        _ => id
            .guesses
            .iter()
            .map(|g| format!("{} ({})", g.species.common, g.species.scientific))
            .collect(),
    }
}

fn ask(
    eng: &Engine,
    places: &Places,
    waiting: &[Waiting],
    who: &dyn SecondOpinion,
    report: &mut Report,
    progress: &mut dyn FnMut(Step<'_>) -> bool,
) {
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let failures = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..4.min(waiting.len()) {
            let (tx, next, stop) = (tx.clone(), &next, &stop);
            let failures = &failures;
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(w) = waiting.get(i) else { return };
                    let reply = who.ask(&w.question, stop);
                    // Decided here, not where the answers are read, so no thread asks on.
                    match &reply {
                        Ok(_) => {
                            failures.store(0, Ordering::Relaxed);
                        }
                        Err(e) => {
                            let failed = failures.fetch_add(1, Ordering::Relaxed) + 1;
                            let hopeless = failed >= GIVE_UP;
                            if e.is_final() || hopeless {
                                stop.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    if tx.send((i, reply)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(tx);
        let (mut answered, mut why) = (0usize, String::new());
        let mut done = 0;
        for (i, reply) in rx {
            let w = &waiting[i];
            done += 1;
            match reply {
                Ok(a) => {
                    answered += 1;
                    let m = &mut report.moments[w.index];
                    m.id = hear(eng, who, &m.id, &a, places.priors(w.priors));
                    m.by = By::Second;
                    report.settled += usize::from(m.id.status == Status::Identified);
                }
                Err(e) => {
                    if why.is_empty() || e.is_final() {
                        why = e.to_string();
                    }
                }
            }
            let go_on = progress(Step::Second {
                index: w.index,
                done,
                total: waiting.len(),
                moment: &report.moments[w.index],
            });
            if !go_on {
                report.stopped = true;
                stop.store(true, Ordering::Relaxed);
            }
        }
        report.asked = done;
        let missing = waiting.len() - answered;
        if missing > 0 && !report.stopped {
            report.second_problem = Some(format!("{}: {why}; {missing} stay to check", who.name()));
        }
    });
}

/// The folder a result belongs in, group first ("Birds/Indian Pitta"), for the app to make
/// inside `Picks`. Names are safe on every system. `None` when there is nothing to sort by:
/// those photos stay for the user to name.
pub fn folder(id: &Identification) -> Option<String> {
    if id.status != Status::Identified {
        return None;
    }
    match &id.subject {
        Subject::Species(g) => Some(format!(
            "{}/{}",
            g.name(),
            species_folder(&id.best()?.species)?
        )),
        Subject::Insect { .. } => Some("Insects".into()),
        Subject::OtherAnimal => Some("Others".into()),
        _ => None,
    }
}

/// The English name; with the scientific one when another species has the same ("Slate Flash
/// (Rapala manea)"), so two species never share a folder.
fn species_folder(s: &Species) -> Option<String> {
    if s.shared_name && s.common != s.scientific {
        safe_name(&format!("{} ({})", s.common, s.scientific))
    } else {
        safe_name(&s.common)
    }
}

/// Letters, digits, spaces and `'()-` of a name; anything a file system may refuse is dropped.
/// The signs that belong to the letters of Indian and South-East Asian scripts stay, such as the
/// pulli in "காட்டுப்பூனை".
pub fn safe_name(name: &str) -> Option<String> {
    let kept: String = name
        .chars()
        .map(|c| if c == '/' || c == '\\' { ' ' } else { c })
        .filter(|c| {
            c.is_alphanumeric() || " '()-".contains(*c) || ('\u{900}'..='\u{fff}').contains(c)
        })
        .collect();
    let s = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    // Windows keeps these names for itself.
    let kept_back = ["con", "prn", "aux", "nul"].contains(&s.to_lowercase().as_str())
        || s.len() == 4
            && ["com", "lpt"].contains(&s.to_lowercase().get(..3).unwrap_or_default())
            && s.ends_with(|c: char| c.is_ascii_digit());
    match s {
        s if s.is_empty() => None,
        s if kept_back => Some(format!("{s} (name)")),
        s => Some(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_safe_everywhere() {
        assert_eq!(
            safe_name("Oriental Magpie-Robin").as_deref(),
            Some("Oriental Magpie-Robin")
        );
        assert_eq!(safe_name("a/b: c*?.").as_deref(), Some("a b c"));
        assert_eq!(safe_name("../.."), None);
        assert_eq!(safe_name("காட்டுப்பூனை").as_deref(), Some("காட்டுப்பூனை"));
        assert_eq!(safe_name("ಹುಲಿ ಮತ್ತು").as_deref(), Some("ಹುಲಿ ಮತ್ತು"));
        assert_eq!(safe_name("Con").as_deref(), Some("Con (name)"));
        assert_eq!(safe_name("LPT1").as_deref(), Some("LPT1 (name)"));
        assert_eq!(safe_name("Aux.").as_deref(), Some("Aux (name)"));
        assert_eq!(safe_name("Condor").as_deref(), Some("Condor"));
    }
}
