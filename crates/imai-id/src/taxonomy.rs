// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! A group's species list: one row per species, in the same order as its text embeddings.

use std::collections::HashMap;

use crate::IdError;

/// One species.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Species {
    /// A stable code: the eBird code for birds (where there is one), the GBIF key for other groups.
    pub code: String,
    /// The English name, or the scientific name where GBIF has no English name.
    pub common: String,
    /// The scientific name.
    pub scientific: String,
    /// Order, e.g. "Passeriformes".
    pub order: String,
    /// Family, e.g. "Pittidae".
    pub family: String,
    /// Other English names in use ("Bank Myna" lists differ on spellings and names).
    pub aliases: Vec<String>,
    /// Another species of the group has the same English name (set by [`Taxonomy::new`]).
    pub shared_name: bool,
}

/// Lower case, accents and punctuation gone, single spaces:
/// "Oriental Magpie-Robin" → "oriental magpie robin".
pub fn normalise(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut space = true;
    let mut buf = [0u8; 4];
    for c in name.chars() {
        let plain = if c.is_ascii() {
            &*c.encode_utf8(&mut buf)
        } else {
            fold(c)
        };
        for p in plain.chars() {
            if p.is_ascii_alphanumeric() {
                out.push(p.to_ascii_lowercase());
                space = false;
            } else if !space {
                out.push(' ');
                space = true;
            }
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// A Latin letter without its accent (as NFKD then dropping non-ASCII does); other non-ASCII
/// characters are dropped, as in Imai 1.x.
fn fold(c: char) -> &'static str {
    match c {
        'À'..='Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
        'Ç' | 'Ć' | 'Č' => "C",
        'ç' | 'ć' | 'č' => "c",
        'È'..='Ë' | 'Ē' | 'Ė' | 'Ę' | 'Ě' => "E",
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
        'Ì'..='Ï' | 'Ī' | 'İ' => "I",
        'ì'..='ï' | 'ī' => "i",
        'Ñ' | 'Ń' | 'Ň' => "N",
        'ñ' | 'ń' | 'ň' => "n",
        'Ò'..='Ö' | 'Ō' | 'Ő' => "O",
        'ò'..='ö' | 'ō' | 'ő' => "o",
        'Ù'..='Ü' | 'Ū' | 'Ů' | 'Ű' => "U",
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => "u",
        'Ý' | 'Ÿ' => "Y",
        'ý' | 'ÿ' => "y",
        'Š' | 'Ś' | 'Ş' => "S",
        'š' | 'ś' | 'ş' => "s",
        'Ž' | 'Ź' | 'Ż' => "Z",
        'ž' | 'ź' | 'ż' => "z",
        'Ř' => "R",
        'ř' => "r",
        'Ť' | 'Ţ' => "T",
        'ť' | 'ţ' => "t",
        'Ď' => "D",
        'ď' => "d",
        'Ğ' => "G",
        'ğ' => "g",
        _ => "",
    }
}

/// Names the lists give wrongly or by an older book, for animals people photograph: the wild Gaur
/// is called "Domestic Gaur" there. By the scientific name listed: the right one, and the
/// English name.
fn better_names() -> HashMap<&'static str, (&'static str, &'static str)> {
    include_str!("better_names.csv")
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.splitn(3, ',');
            Some((f.next()?, (f.next()?, f.next()?)))
        })
        .collect()
}

impl Species {
    /// The same species by a better name; it is still found by the old ones.
    fn renamed(mut self, scientific: &str, common: &str) -> Self {
        let old = [
            std::mem::replace(&mut self.common, common.to_owned()),
            std::mem::replace(&mut self.scientific, scientific.to_owned()),
        ];
        let known = [self.common.clone(), self.scientific.clone()];
        self.aliases
            .extend(old.into_iter().filter(|o| !known.contains(o)));
        self
    }
}

fn squash(name: &str) -> String {
    normalise(name).replace(' ', "")
}

/// The species of one group.
#[derive(Debug, Clone)]
pub struct Taxonomy {
    /// In embedding order.
    pub species: Vec<Species>,
    index: HashMap<String, usize>,
    other_names: HashMap<String, usize>,
}

impl Taxonomy {
    /// A list from its species.
    ///
    /// # Errors
    /// [`IdError::Pack`] if it is empty.
    pub fn new(mut species: Vec<Species>) -> Result<Self, IdError> {
        if species.is_empty() {
            return Err(IdError::Pack("species list is empty".into()));
        }
        let mut names: HashMap<String, usize> = HashMap::new();
        for s in &species {
            *names.entry(squash(&s.common)).or_default() += 1;
        }
        for s in &mut species {
            s.shared_name = names.get(&squash(&s.common)).is_some_and(|n| *n > 1);
        }
        let mut index = HashMap::new();
        for (i, s) in species.iter().enumerate() {
            for key in [
                s.code.to_lowercase(),
                squash(&s.common),
                squash(&s.scientific),
            ] {
                if !key.is_empty() {
                    index.entry(key).or_insert(i);
                }
            }
        }
        // Other names apart, so none of them hides another species' own name, here or in another
        // group.
        let mut other_names = HashMap::new();
        for (i, s) in species.iter().enumerate() {
            for key in s
                .aliases
                .iter()
                .map(|a| squash(a))
                .filter(|k| !k.is_empty())
            {
                other_names.entry(key).or_insert(i);
            }
        }
        Ok(Self {
            species,
            index,
            other_names,
        })
    }

    /// From the pack's CSV (`code,common,scientific,order,family`).
    ///
    /// # Errors
    /// [`IdError::Pack`] if a required column is missing or the list is empty.
    pub fn from_csv(text: &str, name: &str) -> Result<Self, IdError> {
        let (header, rows) = crate::csv::records(text);
        let col = |c: &str| header.iter().position(|h| h == c);
        let (Some(code), Some(common), Some(sci)) = (col("code"), col("common"), col("scientific"))
        else {
            return Err(IdError::Pack(format!("{name}: missing columns")));
        };
        let (order, family, aliases) = (col("order"), col("family"), col("aliases"));
        let get = |r: &[String], i: Option<usize>| {
            i.and_then(|i| r.get(i))
                .map_or(String::new(), |v| v.trim().to_owned())
        };
        let better = better_names();
        let species = rows
            .iter()
            .map(|r| Species {
                code: get(r, Some(code)),
                common: get(r, Some(common)),
                scientific: get(r, Some(sci)),
                order: get(r, order),
                family: get(r, family),
                aliases: get(r, aliases)
                    .split(';')
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(str::to_owned)
                    .collect(),
                shared_name: false,
            })
            .map(|s| match better.get(s.scientific.as_str()) {
                Some((scientific, common)) => s.renamed(scientific, common),
                None => s,
            })
            .collect();
        Self::new(species)
    }

    /// How many species.
    pub fn len(&self) -> usize {
        self.species.len()
    }

    /// Never true (a list is never empty), for clippy.
    pub fn is_empty(&self) -> bool {
        self.species.is_empty()
    }

    /// A species by code, English name or scientific name, tolerant of spelling and punctuation
    /// ("Magpie Robin", "magpie-robin").
    pub fn find(&self, name: &str) -> Option<usize> {
        self.find_own(name)
            .or_else(|| self.other_names.get(&squash(name)).copied())
    }

    /// The same without the species' other English names. To look through several groups, ask
    /// each for this first.
    pub fn find_own(&self, name: &str) -> Option<usize> {
        let key = name.trim().to_lowercase();
        self.index
            .get(&key)
            .or_else(|| self.index.get(&squash(name)))
            .copied()
    }

    /// Species whose names hold every word typed, best (shortest, starting with the first word)
    /// first.
    pub fn search(&self, text: &str, limit: usize) -> Vec<usize> {
        let words: Vec<String> = normalise(text)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(bool, usize, usize)> = self
            .species
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let hay = normalise(&format!("{} {} {}", s.common, s.scientific, s.code));
                words.iter().all(|w| hay.contains(w.as_str())).then(|| {
                    (
                        !normalise(&s.common).starts_with(words[0].as_str()),
                        s.common.len(),
                        i,
                    )
                })
            })
            .collect();
        hits.sort_unstable();
        hits.into_iter().take(limit).map(|h| h.2).collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn names_normalise_like_imai_1() {
        assert_eq!(normalise("Oriental Magpie-Robin"), "oriental magpie robin");
        assert_eq!(normalise("  Réunion  Harrier! "), "reunion harrier");
        assert_eq!(normalise("Šumava, Česko"), "sumava cesko");
    }

    #[test]
    fn a_wild_gaur_is_not_called_domestic() {
        let t = Taxonomy::from_csv(
            "code,common,scientific,order,family,aliases\n1,Domestic Gaur,Bos frontalis,A,B,Mithan\n",
            "t",
        )
        .unwrap();
        assert_eq!(t.species[0].common, "Gaur");
        assert_eq!(t.species[0].scientific, "Bos gaurus");
        for n in [
            "gaur",
            "Bos gaurus",
            "Domestic Gaur",
            "Bos frontalis",
            "Mithan",
        ] {
            assert_eq!(t.find(n), Some(0), "{n}");
        }
    }

    #[test]
    fn finds_and_searches() {
        let t = Taxonomy::from_csv(
            "code,common,scientific,order,family\nmagrob,Oriental Magpie-Robin,Copsychus saularis,P,M\nindpit1,Indian Pitta,Pitta brachyura,P,Pittidae\n",
            "t",
        )
        .unwrap();
        assert_eq!(t.find("Oriental Magpie Robin"), Some(0));
        assert_eq!(t.find("INDPIT1"), Some(1));
        assert_eq!(t.find("pitta brachyura"), Some(1));
        assert_eq!(t.search("pitta", 5), vec![1]);
        assert_eq!(t.search("robin magpie", 5), vec![0]);
        assert!(Taxonomy::from_csv("code,common\n", "t").is_err());
    }
}
