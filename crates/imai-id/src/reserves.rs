// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The world's parks, sanctuaries and reserves by name, for photographers who know the reserve
//! rather than the nearest town. Two lists: the places wildlife photographers go to most, by the
//! names they use (`wild_places.csv`), and every protected area `GeoNames` knows
//! (`protected_places.csv`, made by `tools/build_protected_places.py`).

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::places::Place;
use crate::taxonomy::normalise;

/// By the names people use. The position is that of the row's first name: near enough to say
/// which country and state it is, which is what it is for.
const KNOWN: &str = include_str!("wild_places.csv");
/// `GeoNames` (CC BY 4.0), national parks first.
const ALL: &str = include_str!("protected_places.csv");

/// What such a place is, before or after its name: "Gir National Park" is "Gir".
const KINDS: [&str; 45] = [
    "national park of canada",
    "wildlife management area",
    "wildlife area",
    "conservation park",
    "provincial park",
    "state park",
    "reserved forest",
    "protected forest",
    "state forest",
    "forests",
    "forest",
    "wildlife sanctuary and national park",
    "national park and wildlife sanctuary",
    "national park and preserve",
    "national park",
    "national reserve",
    "tiger reserve",
    "wildlife sanctuary",
    "bird sanctuary",
    "wildlife reserve",
    "wildlife refuge",
    "national wildlife refuge",
    "biosphere reserve",
    "game reserve",
    "game sanctuary",
    "nature reserve",
    "forest reserve",
    "conservation reserve",
    "conservation area",
    "conservancy",
    "sanctuary",
    "refuge",
    "reserve",
    "park",
    "wls",
    "np",
    "tr",
    "parque nacional",
    "parque natural",
    "parc national",
    "parco nazionale",
    "nationalpark",
    "reserva natural",
    "reserva nacional",
    "taman nasional",
];

/// One of them.
#[derive(Debug)]
pub struct Reserve {
    /// As it is written, the usual name first.
    names: Vec<String>,
    /// Normalised, each with and without what kind of place it is.
    keys: Vec<String>,
    admin1: String,
    country: String,
    lat: f64,
    lon: f64,
}

impl Reserve {
    /// As a place, by the name that was meant.
    pub fn place(&self, key: &str) -> Place {
        let name = self
            .names
            .iter()
            .find(|n| {
                let n = normalise(n);
                n == key || bare(&n) == bare(key)
            })
            .or(self.names.first());
        Place {
            name: name.cloned().unwrap_or_default(),
            admin1: self.admin1.clone(),
            country: self.country.clone(),
            lat: self.lat,
            lon: self.lon,
            population: 0,
        }
    }
}

/// Its name without what kind of place it is; unchanged if nothing would be left.
pub fn bare(name: &str) -> &str {
    if KINDS.contains(&name) {
        return name;
    }
    KINDS
        .iter()
        .find_map(|k| {
            let end = name.strip_suffix(k).filter(|r| r.ends_with(' '));
            let start = name.strip_prefix(k).filter(|r| r.starts_with(' '));
            end.or(start).map(str::trim).filter(|r| !r.is_empty())
        })
        .unwrap_or(name)
}

/// Whether a name says that it is such a place.
pub fn says_so(name: &str) -> bool {
    bare(name) != name
}

/// Words that say what a place is and not which: somewhere there is a town, or a district, of
/// each of them ("Forest" is one in Guernsey).
pub fn is_general(name: &str) -> bool {
    const WORDS: [&str; 24] = [
        "lake",
        "river",
        "hills",
        "hill",
        "island",
        "beach",
        "valley",
        "wetland",
        "wetlands",
        "grassland",
        "grasslands",
        "backwaters",
        "zone",
        "range",
        "buffer",
        "core",
        "safari",
        "national",
        "wildlife",
        "tiger",
        "bird",
        "nature",
        "near",
        "central",
    ];
    let mut words = name.split(' ');
    KINDS.contains(&name) || words.all(|w| WORDS.contains(&w) || KINDS.contains(&w))
}

/// All of them, and where each name is.
struct Reserves {
    all: Vec<Reserve>,
    by_key: HashMap<String, Vec<usize>>,
    known: usize,
}

fn read(text: &str, all: &mut Vec<Reserve>) {
    let (header, rows) = crate::csv::records(text);
    let col = |c: &str| header.iter().position(|h| h == c);
    let get = |r: &[String], i: Option<usize>| {
        i.and_then(|i| r.get(i)).map_or(String::new(), Clone::clone)
    };
    for r in &rows {
        let at = |c: &str| get(r, col(c)).parse::<f64>();
        let (Ok(lat), Ok(lon)) = (at("lat"), at("lon")) else {
            continue;
        };
        let names: Vec<String> = get(r, col("names"))
            .split('|')
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect();
        let mut keys: Vec<String> = Vec::new();
        for n in &names {
            let full = normalise(n);
            let short = bare(&full).to_owned();
            for k in [full, short] {
                if !k.is_empty() && !keys.contains(&k) {
                    keys.push(k);
                }
            }
        }
        all.push(Reserve {
            names,
            keys,
            admin1: get(r, col("admin1")),
            country: get(r, col("country")),
            lat,
            lon,
        });
    }
}

fn reserves() -> &'static Reserves {
    static READ: OnceLock<Reserves> = OnceLock::new();
    READ.get_or_init(|| {
        let mut all = Vec::new();
        read(KNOWN, &mut all);
        let known = all.len();
        read(ALL, &mut all);
        let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, r) in all.iter().enumerate() {
            for k in &r.keys {
                by_key.entry(k.clone()).or_default().push(i);
            }
        }
        Reserves { all, by_key, known }
    })
}

/// Those called exactly so (normalised), the best known first; also without what kind of place
/// it is on either side.
pub fn called(name: &str) -> Vec<&'static Reserve> {
    let r = reserves();
    let of = |n: &str| r.by_key.get(n).cloned().unwrap_or_default();
    // Just that name before one that only shares it without its kind; of each the well-known
    // ones first, as they stand in the lists.
    let mut at = of(name);
    at.extend(of(bare(name)));
    let mut seen = std::collections::HashSet::new();
    at.retain(|i| seen.insert(*i));
    at.into_iter().map(|i| &r.all[i]).collect()
}

/// Whether one of the places photographers know best is called so.
pub fn is_known(name: &str) -> bool {
    let r = reserves();
    let known = |n: &str| {
        r.by_key
            .get(n)
            .is_some_and(|v| v.iter().any(|i| *i < r.known))
    };
    known(name) || known(bare(name))
}

/// Those whose name is nearly this one, the nearest first, with how many letters are off and
/// the name (normalised).
pub fn nearly(name: &str, limit: usize) -> Vec<(usize, &'static str, &'static Reserve)> {
    let name = bare(name);
    let most = slips(name);
    if most == 0 {
        return Vec::new();
    }
    let r = reserves();
    let mut hits: Vec<(usize, bool, usize, &'static str)> = Vec::new();
    for (i, x) in r.all.iter().enumerate() {
        let best = x
            .keys
            .iter()
            .filter_map(|k| off_by(name, k, most).map(|d| (d, k.as_str())))
            .min();
        if let Some((d, k)) = best {
            hits.push((d, i >= r.known, i, k));
        }
    }
    hits.sort_unstable();
    hits.truncate(limit);
    hits.into_iter()
        .map(|(d, _, i, k)| (d, k, &r.all[i]))
        .collect()
}

/// Those whose name begins with this, the best known first; with `whole_word` only where a word
/// ends there.
pub fn beginning(
    name: &str,
    whole_word: bool,
    limit: usize,
) -> Vec<(&'static str, &'static Reserve)> {
    reserves()
        .all
        .iter()
        .filter_map(|r| {
            // "Goa" begins "Goa Forest", not "Goat Island"; "Kanh" has yet to be finished.
            let is = |k: &&String| {
                let rest = k.strip_prefix(name);
                rest.is_some_and(|r| !whole_word || r.is_empty() || r.starts_with(' '))
            };
            let k = r.keys.iter().find(is)?;
            Some((k.as_str(), r))
        })
        .take(limit)
        .collect()
}

/// How many letters may be wrong, or misheard, in a name of that length.
pub fn slips(name: &str) -> usize {
    match name.chars().count() {
        0..=4 => 0,
        5..=7 => 1,
        8..=13 => 2,
        _ => 3,
    }
}

/// How many letters differ between two normalised (ASCII) names: added, left out, another, or
/// two the other way round. `None` if more than `most`.
pub fn off_by(a: &str, b: &str, most: usize) -> Option<usize> {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut before = vec![0usize; b.len() + 1];
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut row = vec![i + 1; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            let same = last[j] + usize::from(x != y);
            let mut best = same.min(last[j + 1] + 1).min(row[j] + 1);
            if i > 0 && j > 0 && *x == b[j - 1] && a[i - 1] == *y {
                best = best.min(before[j - 1] + 1);
            }
            row[j + 1] = best;
        }
        if row.iter().min().is_none_or(|m| *m > most) {
            return None;
        }
        before = std::mem::replace(&mut last, row);
    }
    last.last().copied().filter(|d| *d <= most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_with_and_without_what_they_are() {
        for (typed, country) in [
            ("masai mara", "KE"),
            ("maasai mara national reserve", "KE"),
            ("wild ass sanctuary", "IN"),
            ("gir national park", "IN"),
            ("amboseli", "KE"),
        ] {
            let found = called(typed);
            assert_eq!(found[0].country, country, "{typed}");
            assert!(is_known(typed));
        }
        assert!(called("no such place").is_empty());
        assert_eq!(bare("national park"), "national park");
        assert!(says_so("gir np") && !says_so("gir"));
        assert!(is_general("forest") && is_general("national park") && is_general("tiger reserve"));
        assert!(!is_general("sathyamangalam forest") && !is_general("gir"));
    }

    #[test]
    fn a_slip_of_the_finger_or_the_ear_is_forgiven() {
        // As they were dictated.
        for (typed, meant) in [
            ("ambosali", "Amboseli"),
            ("little run of kutch", "Little Rann of Kutch"),
            ("kazirnaga", "Kaziranga"),
        ] {
            let (_, key, r) = nearly(typed, 1)[0];
            assert_eq!(r.place(key).name, meant);
        }
        assert!(nearly("gir", 1).is_empty(), "too short to be nearly");
        assert_eq!(off_by("abcdef", "abdcef", 2), Some(1), "two turned round");
        assert_eq!(off_by("abc", "xyz", 2), None);
        assert_eq!(off_by("", "", 0), Some(0));
    }

    #[test]
    fn every_place_is_somewhere_and_the_known_ones_are_named_once() {
        let r = reserves();
        assert!(r.known > 200 && r.all.len() > 39_000);
        let mut seen = std::collections::BTreeSet::new();
        for (i, x) in r.all.iter().enumerate() {
            assert!((-90.0..=90.0).contains(&x.lat) && (-180.0..=180.0).contains(&x.lon));
            assert_eq!(x.country.len(), 2, "{:?}", x.names);
            assert_ne!(x.names.len(), 0);
            if i < r.known {
                for n in &x.names {
                    assert!(seen.insert(normalise(n)), "{n} twice");
                }
            }
        }
    }
}
