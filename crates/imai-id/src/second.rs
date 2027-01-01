// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A second opinion for photos the offline engine is unsure of. Whoever gives it (an AI the
//! user chose, behind the `online` feature, or a test) only answers; this module decides what the
//! answer is worth. The name must be a species of an installed list, and it counts as
//! *identified* only when it agrees with one of the offline guesses, or is given with great
//! confidence, and is not unusual for the place. Everything else stays *check*, with the
//! suggestion shown first. A model on the user's own computer never settles a photo: those tried
//! were at least 95% sure of nearly every wrong name.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;

use crate::engine::{Engine, Guess, Identification, Status, Subject};
use crate::pack::Group;

/// Confidence needed when the answer is one of the offline guesses.
pub const AGREEING: f32 = 0.60;
/// Confidence needed when it is not. Language models are often surer than they are right.
pub const ALONE: f32 = 0.90;

/// What is asked about one photo.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Question {
    /// The subject, cropped, as a small JPEG without any metadata.
    pub jpeg: Vec<u8>,
    /// Region and country, never the coordinates or the town.
    pub place: Option<String>,
    /// Month of the photo, 1 to 12.
    pub month: Option<u32>,
    /// The offline guesses: "Shikra (Tachyspiza badia)".
    pub hints: Vec<String>,
}

/// One species named by the second opinion.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Named {
    /// English name.
    pub common: String,
    /// Scientific name.
    pub scientific: String,
    /// 0 to 1.
    pub confidence: f32,
}

/// An answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Answer {
    /// "bird", "mammal", "reptile", "amphibian", "butterfly", "insect", "other animal" or
    /// "no animal".
    pub kind: String,
    /// For insects, the order ("Odonata").
    pub order: String,
    /// The species, then up to two others, best first.
    pub species: Vec<Named>,
    /// Who said so, when it was not simply the one asked ([`InTurn`]).
    pub by: Option<String>,
}

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoAnswer {
    /// The key or the model was refused: asking again is pointless.
    #[error("the key or the model was refused: {0}")]
    Refused(String),
    /// Today's quota is used up: asking again today is pointless.
    #[error("today's quota is used up")]
    QuotaUsedUp,
    /// This photo got no answer; others may.
    #[error("no answer: {0}")]
    Failed(String),
}

impl NoAnswer {
    /// Whether the rest of the photos should not be asked about either.
    pub fn is_final(&self) -> bool {
        !matches!(self, Self::Failed(_))
    }
}

/// Someone to ask. Called from several threads at once.
pub trait SecondOpinion: Sync {
    /// One photo's answer. Once `stop` is set, waiting to ask again ends.
    ///
    /// # Errors
    /// [`NoAnswer`] when there is none.
    fn ask(&self, question: &Question, stop: &AtomicBool) -> Result<Answer, NoAnswer>;

    /// Who it is, for the user: "Google Gemini".
    fn name(&self) -> &str;

    /// Whether its answer may settle a photo. If not, it only adds a suggestion.
    fn settles(&self) -> bool {
        true
    }
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}

fn named(v: &Value) -> Option<Named> {
    #[allow(clippy::cast_possible_truncation)] // 0 to 1
    let confidence = v
        .get("confidence")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 1.0) as f32;
    let n = Named {
        common: text(v, "common_name"),
        scientific: text(v, "scientific_name"),
        confidence,
    };
    (!n.common.is_empty() || !n.scientific.is_empty()).then_some(n)
}

/// Reads the JSON object asked for, wherever it sits in the reply.
pub fn parse(reply: &str) -> Option<Answer> {
    let (a, b) = (reply.find('{')?, reply.rfind('}')?);
    let v: Value = serde_json::from_str(reply.get(a..=b)?).ok()?;
    let mut species: Vec<Named> = named(&v).into_iter().collect();
    species.extend(
        v.get("alternatives")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(named)
            .take(2),
    );
    Some(Answer {
        kind: text(&v, "kind").to_lowercase(),
        order: text(&v, "order"),
        species,
        by: None,
    })
}

/// Failures in a row before the next one is asked first.
const TURNED_AWAY: usize = 3;

/// Several to ask, in the user's order: the next one is asked about a photo only when the one
/// before gave no answer. One that refuses, has used up its quota or fails again and again is
/// not asked any more.
pub struct InTurn<T> {
    all: Vec<T>,
    /// The one asked first now.
    at: AtomicUsize,
    failed: AtomicUsize,
}

impl<T: SecondOpinion> std::fmt::Debug for InTurn<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.all.iter().map(SecondOpinion::name))
            .finish()
    }
}

impl<T: SecondOpinion> InTurn<T> {
    /// In this order. At least one.
    pub fn new(first: T, others: impl IntoIterator<Item = T>) -> Self {
        let mut all = vec![first];
        all.extend(others);
        Self {
            all,
            at: AtomicUsize::new(0),
            failed: AtomicUsize::new(0),
        }
    }
}

impl<T: SecondOpinion> SecondOpinion for InTurn<T> {
    fn ask(&self, question: &Question, stop: &AtomicBool) -> Result<Answer, NoAnswer> {
        let from = self.at.load(Ordering::Relaxed);
        let mut why: Option<NoAnswer> = None;
        for (i, who) in self.all.iter().enumerate().skip(from) {
            let e = match who.ask(question, stop) {
                Ok(mut a) => {
                    if i == from {
                        self.failed.store(0, Ordering::Relaxed);
                    }
                    a.by = Some(who.name().to_owned());
                    return Ok(a);
                }
                Err(e) => e,
            };
            if stop.load(Ordering::Relaxed) {
                return Err(e);
            }
            if i == from && i + 1 < self.all.len() {
                let often = self.failed.fetch_add(1, Ordering::Relaxed) + 1 >= TURNED_AWAY;
                if e.is_final() || often {
                    // Whoever of the threads comes first moves on, once.
                    let to = i + 1;
                    let _ =
                        self.at
                            .compare_exchange(from, to, Ordering::Relaxed, Ordering::Relaxed);
                    self.failed.store(0, Ordering::Relaxed);
                }
            }
            // Final for the rest of the photos only if it is for everyone asked.
            why = Some(match why {
                None => e,
                Some(first) => {
                    let both = format!("{first}; {}: {e}", who.name());
                    if first.is_final() && e.is_final() {
                        NoAnswer::Refused(both)
                    } else {
                        NoAnswer::Failed(both)
                    }
                }
            });
        }
        Err(why.unwrap_or_else(|| NoAnswer::Failed("nobody was asked".into())))
    }

    fn name(&self) -> &str {
        let at = self.at.load(Ordering::Relaxed).min(self.all.len() - 1);
        self.all[at].name()
    }

    fn settles(&self) -> bool {
        self.all.iter().all(SecondOpinion::settles)
    }
}

/// "Corvus splendens protegatus" is Corvus splendens to every list.
fn binomial(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

fn find(eng: &Engine, n: &Named) -> Option<(Group, usize)> {
    // The scientific name first: English names are shared more often.
    [binomial(&n.scientific), n.common.clone()]
        .iter()
        .filter(|name| !name.is_empty())
        .find_map(|name| eng.find(name))
}

/// The offline result with `opinion`'s answer taken into account, for what it is worth.
pub fn hear(
    eng: &Engine,
    opinion: &dyn SecondOpinion,
    local: &Identification,
    answer: &Answer,
    priors: &BTreeMap<Group, Vec<f32>>,
) -> Identification {
    let who = answer.by.as_deref().unwrap_or_else(|| opinion.name());
    let weighed = weigh(eng, local, answer, priors, who);
    if opinion.settles() {
        return weighed;
    }
    // Only a suggestion: Imai's own first guess stays first, the suggestion comes after it.
    let mut r = if local.best().is_some() {
        local.clone()
    } else {
        weighed.clone()
    };
    r.status = Status::Check;
    let first = answer.species.first();
    let suggested = first.and_then(|n| find(eng, n)).and_then(|(group, index)| {
        let guesses = (weighed.subject == Subject::Species(group)).then_some(&weighed.guesses)?;
        guesses.iter().find(|g| g.index == index).cloned()
    });
    let Some(s) = suggested else {
        r.note = weighed.note;
        return r;
    };
    r.note = format!("{who} suggests {}", s.species.common);
    if r.subject == weighed.subject && r.guesses.first().is_some_and(|g| g.index != s.index) {
        r.guesses.retain(|g| g.index != s.index);
        r.guesses.insert(1, s);
        r.guesses.truncate(eng.config.top_k);
    }
    r
}

/// The offline result with the second opinion taken into account.
pub fn weigh(
    eng: &Engine,
    local: &Identification,
    answer: &Answer,
    priors: &BTreeMap<Group, Vec<f32>>,
    who: &str,
) -> Identification {
    let mut r = local.clone();
    if eng.config.others
        && [
            "reptile",
            "amphibian",
            "butterfly",
            "insect",
            "other animal",
        ]
        .contains(&answer.kind.as_str())
    {
        // Not named for now, so whether it is one of them is the whole question.
        let agrees = r.subject == Subject::OtherAnimal;
        r.subject = Subject::OtherAnimal;
        r.guesses.clear();
        r.expected_here = None;
        r.status = if agrees {
            Status::Identified
        } else {
            Status::Check
        };
        r.note = if agrees {
            String::new()
        } else {
            format!("{who} disagrees with the offline guess")
        };
        return r;
    }
    let Some(first) = answer.species.first() else {
        return weigh_without_species(eng, r, answer, who);
    };
    let Some((group, index)) = find(eng, first) else {
        let name = if first.common.is_empty() {
            &first.scientific
        } else {
            &first.common
        };
        r.status = Status::Check;
        r.note = format!("{who} suggests {name}, which is not in the installed lists");
        return r;
    };
    let agrees =
        local.subject == Subject::Species(group) && local.guesses.iter().any(|g| g.index == index);
    let expected = priors
        .get(&group)
        .and_then(|p| p.get(index))
        .map(|w| crate::lists::expected(*w));
    let guess = |i: usize, probability: f32| {
        eng.group(group)
            .and_then(|m| m.taxonomy.species.get(i))
            .map(|s| Guess {
                species: s.clone(),
                index: i,
                probability,
            })
    };
    // Its species first, then its other names and the offline guesses of the same group.
    let mut guesses: Vec<Guess> = guess(index, first.confidence).into_iter().collect();
    let mut others: Vec<Guess> = answer.species[1..]
        .iter()
        .filter_map(|n| {
            find(eng, n)
                .filter(|f| f.0 == group)
                .map(|f| (f.1, n.confidence))
        })
        .filter_map(|(i, c)| guess(i, c.min(first.confidence)))
        .collect();
    if local.subject == Subject::Species(group) {
        others.extend(local.guesses.iter().cloned());
    }
    for g in others {
        if guesses.len() < eng.config.top_k && guesses.iter().all(|k| k.index != g.index) {
            guesses.push(g);
        }
    }
    let enough = first.confidence >= if agrees { AGREEING } else { ALONE };
    r.subject = Subject::Species(group);
    r.guesses = guesses;
    r.expected_here = expected;
    r.status = if enough && expected != Some(false) {
        Status::Identified
    } else {
        Status::Check
    };
    r.note = match r.status {
        Status::Identified => String::new(),
        _ if enough => format!("{who} is sure, but it is not usually seen here"),
        _ if agrees => format!("{who} is not sure either"),
        _ => format!("{who} disagrees with the offline guess"),
    };
    r
}

fn weigh_without_species(
    eng: &Engine,
    mut r: Identification,
    answer: &Answer,
    who: &str,
) -> Identification {
    if answer.kind == "insect"
        && let Some(name) = eng.insect_order_name(&answer.order)
    {
        // Insects stop at their order; agreeing on it settles the photo.
        let agrees = matches!(&r.subject, Subject::Insect { order, .. } if order.eq_ignore_ascii_case(&answer.order));
        let probability = match &r.subject {
            Subject::Insect { probability, .. } if agrees => *probability,
            _ => 0.0,
        };
        r.guesses.clear();
        r.subject = Subject::Insect {
            order: name.0,
            name: name.1,
            probability,
        };
        r.status = if agrees {
            Status::Identified
        } else {
            Status::Check
        };
        r.note = if agrees {
            String::new()
        } else {
            format!("{who} disagrees with the offline guess")
        };
        return r;
    }
    r.status = Status::Check;
    r.note = if answer.kind == "no animal" {
        format!("{who} sees no animal")
    } else {
        format!("{who} could not name the species")
    };
    r
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)] // tests; exact values
mod tests {
    use super::*;

    #[test]
    fn replies_are_read_wherever_the_json_sits() {
        let a = parse("```json\n{\"kind\": \"Bird\", \"common_name\": \" Indian  Pitta \", \"scientific_name\": \"Pitta brachyura\", \"confidence\": 1.7, \"alternatives\": [{\"common_name\": \"Fairy Pitta\", \"confidence\": \"high\"}, {}, 3]}\n```").unwrap();
        assert_eq!(a.kind, "bird");
        assert_eq!(a.species.len(), 2);
        assert_eq!(a.species[0].common, "Indian Pitta");
        assert_eq!(a.species[0].confidence, 1.0);
        assert_eq!(a.species[1].confidence, 0.0);
        for bad in ["", "no", "}{", "{oops}"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        assert_eq!(parse("{\"kind\": \"no animal\"}").unwrap().species.len(), 0);
    }

    #[test]
    fn subspecies_are_cut_to_the_species() {
        assert_eq!(binomial("Corvus splendens protegatus"), "Corvus splendens");
        assert_eq!(binomial(""), "");
    }
}
