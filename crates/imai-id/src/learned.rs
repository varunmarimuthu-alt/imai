// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Learning from the names the user confirms. The models never change: each confirmed moment is
//! remembered as its embedding (a few hundred numbers, not a picture) with its name, and a new
//! photo is compared with them as well as with the species lists.
//!
//! For each species with references, the likeness `c` (cosine) of the closest one adds
//! `BOOST · exp(-FALL · (1 - c))` to the species' score, the form published as Tip-Adapter. On 45
//! labelled photos of 26 species, with one other photo of the species confirmed, the right name
//! came first for 43 instead of 31.
//!
//! Learning reorders the guesses freely but is careful about sorting without asking: a species
//! that looks like one the user has confirmed would be drawn to its name. So a name learning put
//! first, against the models, is always left to check, and learning makes an unsure name sure
//! only when every species in the running has references of its own to compare with.

use std::collections::BTreeMap;

use crate::engine::{Engine, FoundBy, Guess, Identification, Status, Subject};
use crate::npy::normalise;
use crate::pack::Group;

const BOOST: f32 = 10.0;
const FALL: f32 = 5.0;
/// References of one species kept: the newest.
pub const PER_SPECIES: usize = 30;
/// This many moments of a species before learning may make it sure.
const ENOUGH: usize = 3;
/// A species the models give at least this much is in the running.
const IN_THE_RUNNING: f32 = 0.05;
/// As alike as two photos of one species (median 0.94); photos of different groups reached 0.86.
pub const LOOKS_THE_SAME: f32 = 0.90;

/// An embedding in one byte a number: a kilobyte instead of three.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look(Vec<i8>);

impl Look {
    /// From an embedding; `None` if it holds nothing.
    pub fn new(embedding: &[f32]) -> Option<Self> {
        let most = embedding.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        (most.is_finite() && most > 0.0).then(|| {
            Self(
                embedding
                    .iter()
                    // Within ±127, so the cast is exact.
                    .map(|v| {
                        #[allow(clippy::cast_possible_truncation)]
                        let b = (v / most * 127.0).round() as i8;
                        b
                    })
                    .collect(),
            )
        })
    }

    /// From stored bytes; `None` for an impossible size or nothing in it.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        (b.len() <= 4096 && b.iter().any(|v| *v != 0))
            .then(|| Self(b.iter().map(|v| v.cast_signed()).collect()))
    }

    /// The bytes to store.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().map(|v| v.cast_unsigned()).collect()
    }

    /// How alike two are, -1 to 1; 0 when they are not comparable.
    #[allow(clippy::cast_precision_loss)] // sums far below 2^24 lose nothing that matters
    pub fn likeness(&self, other: &Self) -> f32 {
        if self.0.len() != other.0.len() {
            return 0.0;
        }
        let sum = |a: &[i8], b: &[i8]| -> i32 {
            a.iter()
                .zip(b)
                .map(|(x, y)| i32::from(*x) * i32::from(*y))
                .sum()
        };
        let n = (sum(&self.0, &self.0) as f32).sqrt() * (sum(&other.0, &other.0) as f32).sqrt();
        if n > 0.0 {
            sum(&self.0, &other.0) as f32 / n
        } else {
            0.0
        }
    }
}

/// One confirmed moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// Which moment, so changing or taking back its name changes or removes this.
    pub key: String,
    /// The image encoder that made `look`: another one's cannot be compared.
    pub model: String,
    /// The group's key; empty for a name in no list.
    pub group: String,
    /// The scientific name; empty for a name in no list.
    pub scientific: String,
    /// The name shown.
    pub common: String,
    /// What it looks like.
    pub look: Look,
    /// The scientific name Imai was sure of before the user answered, right or wrong.
    pub sure_of: Option<String>,
}

impl Reference {
    fn same_name(&self, o: &Self) -> bool {
        self.group == o.group && self.scientific == o.scientific && self.common == o.common
    }
}

/// Everything learned so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Learned {
    /// Oldest first.
    refs: Vec<Reference>,
}

impl Learned {
    /// From stored references.
    pub fn new(refs: Vec<Reference>) -> Self {
        let mut l = Self::default();
        for r in refs {
            l.learn(r);
        }
        l
    }

    /// Every reference, oldest first.
    pub fn references(&self) -> &[Reference] {
        &self.refs
    }

    /// Nothing learned.
    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// Remembers a confirmed moment, in place of what was remembered for it.
    pub fn learn(&mut self, r: Reference) {
        self.forget(&r.key);
        self.refs.push(r);
        let Some(new) = self.refs.last() else { return };
        let same: Vec<usize> = (0..self.refs.len())
            .filter(|&i| self.refs[i].same_name(new))
            .collect();
        if same.len() > PER_SPECIES {
            self.refs.remove(same[0]);
        }
    }

    /// Forgets a moment. Returns whether there was one.
    pub fn forget(&mut self, key: &str) -> bool {
        let n = self.refs.len();
        self.refs.retain(|r| r.key != key);
        self.refs.len() != n
    }

    /// Forgets a name altogether.
    pub fn forget_name(&mut self, group: &str, common: &str) {
        self.refs.retain(|r| r.group != group || r.common != common);
    }

    /// The names learned and from how many moments, by name.
    pub fn names(&self) -> BTreeMap<(String, String), usize> {
        let mut n = BTreeMap::new();
        for r in &self.refs {
            *n.entry((r.common.clone(), r.group.clone())).or_default() += 1;
        }
        n
    }

    /// The reference most like `look`, if any is as alike as two photos of one species.
    pub fn same_as(&self, model: &str, look: &Look) -> Option<&Reference> {
        self.refs
            .iter()
            .filter(|r| r.model == model)
            .map(|r| (r.look.likeness(look), r))
            .filter(|(c, _)| *c >= LOOKS_THE_SAME)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, r)| r)
    }

    /// The user has turned this name down before, and not yet confirmed it three times as often.
    fn corrected_before(&self, model: &str, scientific: &str) -> bool {
        let of = || {
            self.refs
                .iter()
                .filter(|r| r.model == model && r.sure_of.as_deref() == Some(scientific))
        };
        let right = of().filter(|r| r.scientific == scientific).count();
        let wrong = of().count() - right;
        right < 3 * wrong
    }

    /// The suggestion with what was learned taken into account.
    pub fn apply(
        &self,
        eng: &Engine,
        id: &Identification,
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Identification {
        let mut r = self.compare(eng, id, priors).unwrap_or_else(|| id.clone());
        if r.status == Status::Identified
            && let Some(g) = r.best()
            && self.corrected_before(&eng.encoder_id, &g.species.scientific)
        {
            r.note = "you have corrected this name before".into();
            r.status = Status::Check;
        }
        r
    }

    fn compare(
        &self,
        eng: &Engine,
        id: &Identification,
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Option<Identification> {
        let look = Look::new(&id.embedding)?;
        let model = eng.encoder_id.as_str();
        // The group the models chose, unless a reference of another is as good as the same.
        let chosen = match id.subject {
            Subject::Species(g) => Some(g),
            _ => None,
        };
        let alike = self
            .same_as(model, &look)
            .and_then(|r| Group::from_key(&r.group))
            .filter(|g| eng.group(*g).is_some());
        let group = alike.or(chosen)?;
        let moved = chosen != Some(group);
        let gm = eng.group(group)?;
        let mut known: BTreeMap<usize, (f32, usize)> = BTreeMap::new();
        for r in &self.refs {
            if r.model == model
                && r.group == group.key()
                && let Some(i) = gm.taxonomy.find_own(&r.scientific)
            {
                let k = known.entry(i).or_insert((-1.0, 0));
                k.0 = k.0.max(r.look.likeness(&look));
                k.1 += 1;
            }
        }
        if known.is_empty() {
            return None;
        }
        let mut emb = id.embedding.clone();
        normalise(&mut emb);
        let prior = priors
            .get(&group)
            .filter(|p| p.len() == gm.taxonomy.len())
            .map(Vec::as_slice);
        let alone = gm.probabilities(&emb, eng.logit_scale(), prior);
        let mut p: Vec<f32> = alone
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let boost = known
                    .get(&i)
                    .map_or(0.0, |(c, _)| BOOST * (-FALL * (1.0 - c)).exp());
                p.max(1e-30).ln() + boost
            })
            .collect();
        p = crate::engine::softmax(&p);
        let order = crate::engine::top(&p, eng.config.top_k.max(2));
        let (&first, second) = (order.first()?, order.get(1).map_or(0.0, |&i| p[i]));
        let clear =
            p[first] >= eng.config.sure_probability && p[first] - second >= eng.config.sure_margin;
        let agree = !moved && crate::engine::top(&alone, 1).first() == Some(&first);
        let expected = prior.map(|w| crate::lists::expected(w[first]));
        let compared = known.get(&first).is_some_and(|k| k.1 >= ENOUGH)
            && alone
                .iter()
                .enumerate()
                .all(|(i, p)| *p < IN_THE_RUNNING || known.contains_key(&i));
        let may_be_sure = id.status == Status::Identified
            || (compared && id.found_by == FoundBy::Detector && expected != Some(false));
        let mut r = id.clone();
        r.subject = Subject::Species(group);
        r.expected_here = expected;
        r.guesses = order
            .iter()
            .take(eng.config.top_k)
            .map(|&i| Guess {
                species: gm.taxonomy.species[i].clone(),
                index: i,
                probability: p[i],
            })
            .collect();
        if clear && agree && may_be_sure {
            r.status = Status::Identified;
            r.note = String::new();
        } else {
            r.status = Status::Check;
            if !agree && known.contains_key(&first) {
                r.note = format!(
                    "looks like the {} you confirmed",
                    gm.taxonomy.species[first].common
                );
            } else if r.note.is_empty() {
                r.note = "not sure".into();
            }
        }
        Some(r)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    fn reference(key: &str, name: &str, look: &[f32]) -> Reference {
        Reference {
            key: key.into(),
            model: "m".into(),
            group: "birds".into(),
            scientific: name.into(),
            common: name.into(),
            look: Look::new(look).unwrap(),
            sure_of: None,
        }
    }

    #[test]
    fn a_look_survives_being_stored_and_compares_as_before() {
        let a = [0.3f32, -0.2, 0.05, 0.9];
        let b = [0.25f32, -0.1, 0.4, 0.7];
        let (la, lb) = (Look::new(&a).unwrap(), Look::new(&b).unwrap());
        assert_eq!(Look::from_bytes(&la.to_bytes()).unwrap(), la);
        let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>();
        let exact = dot(&a, &b) / (dot(&a, &a) * dot(&b, &b)).sqrt();
        assert!((la.likeness(&lb) - exact).abs() < 0.01);
        assert!((la.likeness(&la) - 1.0).abs() < 1e-6);
        assert!(la.likeness(&Look::new(&[1.0]).unwrap()).abs() < f32::EPSILON);
        assert_eq!(Look::new(&[0.0, 0.0]), None);
        assert_eq!(Look::new(&[f32::NAN, f32::INFINITY]), None);
        assert_eq!(Look::from_bytes(&[]), None);
        assert_eq!(Look::from_bytes(&[1; 5000]), None);
    }

    #[test]
    fn a_moment_is_remembered_once_and_a_species_by_its_newest() {
        let mut l = Learned::default();
        l.learn(reference("a", "Robin", &[1.0, 0.0]));
        l.learn(reference("a", "Drongo", &[1.0, 0.0]));
        assert_eq!(l.references().len(), 1);
        assert_eq!(l.references()[0].common, "Drongo");
        for i in 0..PER_SPECIES + 5 {
            l.learn(reference(&format!("r{i}"), "Robin", &[1.0, 0.0]));
        }
        assert_eq!(l.names()[&("Robin".into(), "birds".into())], PER_SPECIES);
        assert!(!l.references().iter().any(|r| r.key == "r0"));
        assert!(l.references().iter().any(|r| r.common == "Drongo"));
        l.forget_name("birds", "Robin");
        assert_eq!(l.references().len(), 1);
        assert!(l.forget("a") && l.is_empty());
    }

    #[test]
    fn only_the_same_encoders_looks_are_compared() {
        let l = Learned::new(vec![reference("a", "Robin", &[1.0, 0.1])]);
        let look = Look::new(&[1.0, 0.0]).unwrap();
        assert!(l.same_as("m", &look).is_some());
        assert!(l.same_as("another", &look).is_none());
        assert!(l.same_as("m", &Look::new(&[0.0, 1.0]).unwrap()).is_none());
    }

    #[test]
    fn a_name_turned_down_is_asked_about_until_it_has_been_right() {
        let of = |key: &str, name: &str| Reference {
            sure_of: Some("Robin".into()),
            ..reference(key, name, &[1.0, 0.0])
        };
        let mut l = Learned::new(vec![of("a", "Drongo")]);
        assert!(l.corrected_before("m", "Robin") && !l.corrected_before("m", "Drongo"));
        for k in ["b", "c", "d"] {
            l.learn(of(k, "Robin"));
        }
        assert!(!l.corrected_before("m", "Robin"));
    }
}
