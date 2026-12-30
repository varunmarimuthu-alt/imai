// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where a photo was taken: typed place names and GPS, matched offline against the gazetteer of
//! towns (`GeoNames` cities1000) in the shared pack.

use crate::IdError;
use crate::taxonomy::normalise;

const EARTH_KM: f64 = 6371.0;

/// A town.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Its name.
    pub name: String,
    /// State or province.
    pub admin1: String,
    /// ISO 3166-1 alpha-2, e.g. "IN".
    pub country: String,
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
    /// Population, for ranking.
    pub population: u64,
}

impl Place {
    /// "Valparai, Tamil Nadu, IN".
    pub fn label(&self) -> String {
        [&self.name, &self.admin1, &self.country]
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// "10.32, 76.95" or "10.32 76.95" → (lat, lon).
pub fn parse_coordinates(text: &str) -> Option<(f64, f64)> {
    let mut parts = text
        .trim()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty());
    let (first, second) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let number = |s: &str, int_digits: usize| -> Option<f64> {
        let body = s.strip_prefix('-').unwrap_or(s);
        let (whole, frac) = body.split_once('.').unwrap_or((body, "0"));
        let ok = (1..=int_digits).contains(&whole.len())
            && whole.bytes().all(|c| c.is_ascii_digit())
            && !frac.is_empty()
            && frac.bytes().all(|c| c.is_ascii_digit());
        ok.then(|| s.parse().ok()).flatten()
    };
    let (lat, lon) = (number(first, 2)?, number(second, 3)?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

/// Great-circle distance in km.
pub fn km_between(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let (dp, dl) = (p2 - p1, (lon2 - lon1).to_radians());
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * EARTH_KM * a.sqrt().min(1.0).asin()
}

/// Column `i` of a row, or "".
fn get(row: &[String], i: Option<usize>) -> &str {
    i.and_then(|i| row.get(i)).map_or("", String::as_str)
}

/// Parks, reserves and other places photographers go to that are no towns, by the names they are
/// known by. They say in which country (in India also which state) a photo was taken; the
/// position is that of the first name of the row, near enough for that.
const WILD: &str = include_str!("wild_places.csv");
/// A place smaller than this is not taken for what was typed when something else fits.
const HAMLET: u64 = 1;
/// A town named within a longer text has at least so many people: many a word is a hamlet.
const TOWN: u64 = 10_000;
/// Countries by the letters people use.
const SHORT: [(&str, &str); 4] = [
    ("usa", "US"),
    ("uk", "GB"),
    ("uae", "AE"),
    ("england", "GB"),
];
/// The most groups of words looked at in a longer text.
const MOST_RUNS: usize = 40;
/// Left out when such a place is looked up: "Gir National Park" is "Gir".
const KINDS: [&str; 12] = [
    "national park",
    "tiger reserve",
    "wildlife sanctuary",
    "bird sanctuary",
    "wildlife reserve",
    "biosphere reserve",
    "game reserve",
    "nature reserve",
    "sanctuary",
    "reserve",
    "wls",
    "np",
];

/// A park or reserve by one of its names.
fn wild(name: &str) -> Option<Place> {
    let bare = KINDS
        .iter()
        .find_map(|k| name.strip_suffix(k).map(str::trim))
        .filter(|n| !n.is_empty());
    let (header, rows) = crate::csv::records(WILD);
    let col = |c: &str| header.iter().position(|h| h == c);
    let named = |r: &Vec<String>, want: &str| {
        get(r, col("names"))
            .split('|')
            .find(|n| normalise(n) == want)
            .map(str::to_owned)
    };
    // The full name first: "Kali Tiger Reserve" is one of the names.
    [Some(name), bare].into_iter().flatten().find_map(|want| {
        rows.iter().find_map(|r| {
            Some(Place {
                name: named(r, want)?,
                admin1: get(r, col("admin1")).to_owned(),
                country: get(r, col("country")).to_owned(),
                lat: get(r, col("lat")).parse().ok()?,
                lon: get(r, col("lon")).parse().ok()?,
                population: 0,
            })
        })
    })
}

/// The towns.
#[derive(Debug, Clone)]
pub struct Gazetteer {
    places: Vec<Place>,
    keys: Vec<String>,
    alts: Vec<Vec<String>>,
    /// Every state's name once, and which one each place is in.
    states: Vec<String>,
    state_of: Vec<usize>,
}

impl Gazetteer {
    /// From the pack's `places.csv` (`name,admin1,country,lat,lon,population,alternates`).
    ///
    /// # Errors
    /// [`IdError::Pack`] if it has no usable rows.
    pub fn from_csv(text: &str) -> Result<Self, IdError> {
        let (header, rows) = crate::csv::records(text);
        let col = |c: &str| header.iter().position(|h| h == c);
        let (Some(name), Some(country), Some(lat), Some(lon)) =
            (col("name"), col("country"), col("lat"), col("lon"))
        else {
            return Err(IdError::Pack("gazetteer: missing columns".into()));
        };
        let (admin1, pop, alt) = (col("admin1"), col("population"), col("alternates"));
        let mut places = Vec::new();
        let mut alts = Vec::new();
        for r in &rows {
            let (Ok(la), Ok(lo)) = (get(r, Some(lat)).parse(), get(r, Some(lon)).parse()) else {
                continue;
            };
            places.push(Place {
                name: get(r, Some(name)).to_owned(),
                admin1: get(r, admin1).to_owned(),
                country: get(r, Some(country)).to_owned(),
                lat: la,
                lon: lo,
                population: get(r, pop).parse().unwrap_or(0),
            });
            alts.push(
                get(r, alt)
                    .split('|')
                    .filter(|a| !a.is_empty())
                    .map(normalise)
                    .collect(),
            );
        }
        if places.is_empty() {
            return Err(IdError::Pack("gazetteer is empty".into()));
        }
        let keys = places.iter().map(|p| normalise(&p.name)).collect();
        let mut index = std::collections::HashMap::new();
        let mut states = Vec::new();
        let state_of = places
            .iter()
            .map(|p| {
                let state = normalise(&p.admin1);
                *index.entry(state.clone()).or_insert_with(|| {
                    states.push(state);
                    states.len() - 1
                })
            })
            .collect();
        Ok(Self {
            places,
            keys,
            alts,
            states,
            state_of,
        })
    }

    /// The nearest town and its distance in km.
    pub fn nearest(&self, lat: f64, lon: f64) -> (&Place, f64) {
        let (la, lo) = (lat.to_radians(), lon.to_radians());
        let cl = la.cos();
        let hav = |p: &Place| {
            let (pl, pn) = (p.lat.to_radians(), p.lon.to_radians());
            ((pl - la) / 2.0).sin().powi(2) + cl * pl.cos() * ((pn - lo) / 2.0).sin().powi(2)
        };
        let mut best = (0, f64::INFINITY);
        for (i, p) in self.places.iter().enumerate() {
            let a = hav(p);
            if a < best.1 {
                best = (i, a);
            }
        }
        (
            &self.places[best.0],
            2.0 * EARTH_KM * best.1.min(1.0).sqrt().asin(),
        )
    }

    /// The place meant by typed text, or `None` if nothing fits. In this order: a position; a
    /// park, reserve or old city name; a country or state; a town of just that name; any of
    /// these named at the end of the text or within it ("some lake, Gujarat"); a town whose name
    /// has the text in it. `countries`: code and name.
    pub fn meant(
        &self,
        text: &str,
        countries: &std::collections::BTreeMap<String, String>,
    ) -> Option<Place> {
        let found = self.search(text, 1).into_iter().next();
        if parse_coordinates(text).is_some() {
            return found;
        }
        let parts: Vec<String> = text.split(',').map(normalise).collect();
        let first = parts.first().filter(|p| !p.is_empty())?;
        // "Pench, Madhya Pradesh" is the park; "Panna, Italy" is not.
        let fits = |p: &Place| {
            let state = normalise(&p.admin1);
            let country = countries.get(&p.country).map(|c| normalise(c));
            parts[1..].iter().filter(|q| !q.is_empty()).all(|q| {
                p.admin1.is_empty()
                    || *q == state
                    || Some(q) == country.as_ref()
                    || *q == p.country.to_lowercase()
                    || self.region(q, countries).is_none()
            })
        };
        let as_typed = |p: Place| Place {
            name: text.trim().to_owned(),
            ..p
        };
        let whole = normalise(text);
        let words: Vec<&str> = whole.split(' ').collect();
        // Every run of words, those at the end first, the longest first: "near Rapar Gujarat".
        let runs = || {
            (0..words.len()).rev().flat_map(|end| {
                let words = &words;
                (0..=end).map(move |from| words[from..=end].join(" "))
            })
        };
        wild(first)
            .filter(fits)
            .or_else(|| self.region(&whole, countries).map(as_typed))
            .or_else(|| {
                found
                    .clone()
                    .filter(|p| self.is_called(p, first) && p.population >= HAMLET)
            })
            .or_else(|| {
                let named = |r: &str| {
                    // Short words are more often words than places.
                    let long = r.len() >= 4;
                    self.region(r, countries)
                        .or_else(|| wild(r).filter(|_| long))
                        .or_else(|| {
                            let town = self.search(r, 1).into_iter().next();
                            town.filter(|p| long && p.population >= TOWN && self.is_called(p, r))
                        })
                };
                (words.len() > 1)
                    .then(|| runs().take(MOST_RUNS).find_map(|r| named(&r)))
                    .flatten()
                    .map(as_typed)
            })
            .or(found)
    }

    /// Whether that is a town's name, or another name of it.
    fn is_called(&self, p: &Place, name: &str) -> bool {
        let i = self.places.iter().position(|q| q == p);
        i.is_some_and(|i| self.keys[i] == name || self.alts[i].iter().any(|a| a == name))
    }

    /// A country or a state by its full name, at its largest town.
    fn region(
        &self,
        name: &str,
        countries: &std::collections::BTreeMap<String, String>,
    ) -> Option<Place> {
        // "Tamilnadu" is Tamil Nadu.
        let close = |a: &str| a.replace(' ', "") == name.replace(' ', "");
        let short = SHORT.iter().find(|(s, _)| *s == name).map(|s| s.1);
        let code = countries
            .iter()
            .find(|(c, n)| close(&normalise(n)) || short == Some(c.as_str()));
        let largest = |of: &dyn Fn(usize) -> bool| {
            let all = (0..self.places.len()).filter(|i| of(*i));
            let best = all.max_by_key(|i| self.places[*i].population)?;
            self.places.get(best).cloned()
        };
        if let Some((code, _)) = code {
            return largest(&|i| self.places[i].country == *code).map(|p| Place {
                admin1: String::new(),
                ..p
            });
        }
        // Two countries can have a state of one name: the larger town's.
        let state = self.states.iter().position(|s| close(s))?;
        largest(&|i| self.state_of[i] == state)
    }

    /// Places for typed text: "Valparai", "valparai, tamil nadu", "Kandy LK" or "10.32, 76.95".
    /// Exact names first, then names starting with the text, then containing it (4 letters or
    /// more); bigger towns first within each.
    pub fn search(&self, text: &str, limit: usize) -> Vec<Place> {
        if let Some((lat, lon)) = parse_coordinates(text) {
            let (near, _) = self.nearest(lat, lon);
            return vec![Place {
                name: format!("{lat:.4}, {lon:.4}"),
                admin1: near.admin1.clone(),
                country: near.country.clone(),
                lat,
                lon,
                population: 0,
            }];
        }
        let (head, qual) = text.split_once(',').unwrap_or((text, ""));
        let mut name = normalise(head);
        let mut qualifier = normalise(qual);
        if name.is_empty() {
            return Vec::new();
        }
        let words: Vec<&str> = name.split(' ').collect();
        if qualifier.is_empty() && words.len() > 1 && words[words.len() - 1].len() == 2 {
            words[words.len() - 1].clone_into(&mut qualifier);
            name = words[..words.len() - 1].join(" ");
        }
        let mut hits: Vec<(u8, std::cmp::Reverse<u64>, usize)> = Vec::new();
        for (i, (key, alts)) in self.keys.iter().zip(&self.alts).enumerate() {
            let names = std::iter::once(key).chain(alts);
            let rank = if key == &name || alts.contains(&name) {
                0
            } else if names.clone().any(|n| n.starts_with(name.as_str())) {
                1
            } else if name.len() >= 4 && names.clone().any(|n| n.contains(name.as_str())) {
                2
            } else {
                continue;
            };
            let p = &self.places[i];
            let admin = normalise(&p.admin1);
            if !qualifier.is_empty()
                && qualifier != admin
                && qualifier != p.country.to_lowercase()
                && !admin.starts_with(qualifier.as_str())
            {
                continue;
            }
            hits.push((rank, std::cmp::Reverse(p.population), i));
        }
        hits.sort_unstable();
        hits.into_iter()
            .take(limit)
            .map(|h| self.places[h.2].clone())
            .collect()
    }

    /// How many towns.
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Never true.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    const CSV: &str = "name,admin1,country,lat,lon,population,alternates\n\
        Valparai,Tamil Nadu,IN,10.3270,76.9550,70000,\n\
        Kandy,Central,LK,7.2906,80.6337,125000,Mahanuwara\n\
        Kandy Town,Somewhere,US,40.0,-80.0,10,\n\
        Pollachi,Tamil Nadu,IN,10.6587,77.0085,90000,Polachi\n";

    #[test]
    fn coordinates() {
        assert_eq!(parse_coordinates("10.32, 76.95"), Some((10.32, 76.95)));
        assert_eq!(parse_coordinates("-10.32 -176.9"), Some((-10.32, -176.9)));
        assert_eq!(parse_coordinates("100, 5"), None);
        assert_eq!(parse_coordinates("Kandy"), None);
    }

    #[test]
    fn search_and_nearest() {
        let g = Gazetteer::from_csv(CSV).unwrap();
        assert_eq!(g.search("Kandy LK", 5)[0].country, "LK");
        assert_eq!(g.search("kandy", 5).len(), 2);
        assert_eq!(g.search("valparai, tamil", 5)[0].name, "Valparai");
        assert_eq!(g.search("Polachi", 5)[0].name, "Pollachi");
        assert_eq!(g.search("10.33, 76.95", 5)[0].country, "IN");
        let (p, km) = g.nearest(10.33, 76.96);
        assert_eq!(p.name, "Valparai");
        assert!(km < 1.0);
        assert!((km_between(0.0, 0.0, 0.0, 1.0) - 111.19).abs() < 0.01);
    }

    #[test]
    fn a_reserve_a_state_or_a_country_is_a_place_too() {
        let more = format!(
            "{CSV}Ahmedabad,Gujarat,IN,23.02,72.57,3719710,\nKutchan,Hokkaido,JP,42.9,140.74,15816,\n\
             Genoa,Liguria,IT,44.4,8.9,580097,Goa\nPanaji,Goa,IN,15.5,73.8,65000,\n\
             Pannano,Lazio,IT,42.0,12.0,300,\n"
        );
        let g = Gazetteer::from_csv(&more).unwrap();
        let names = [
            ("IN", "India"),
            ("JP", "Japan"),
            ("IT", "Italy"),
            ("LK", "Sri Lanka"),
        ];
        let names = names.map(|(a, b)| (a.to_owned(), b.to_owned())).into();
        let at = |t: &str| {
            let p = g.meant(t, &names);
            p.map(|p| (p.admin1, p.country)).unwrap_or_default()
        };
        let of = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        // As the owner typed it: names were checked against the birds of the whole world.
        assert_eq!(at("little rann of kutch"), of("Gujarat", "IN"));
        assert_eq!(g.meant("LRK", &names).unwrap().name, "LRK");
        assert_eq!(at("Kutch"), of("Gujarat", "IN"), "not Kutchan in Japan");
        assert_eq!(at("Kanha National Park"), of("Madhya Pradesh", "IN"));
        assert_eq!(at("Pench, Maharashtra"), of("Madhya Pradesh", "IN"));
        assert_eq!(at("a lake near Rapar, Gujarat"), of("Gujarat", "IN"));
        assert_eq!(at("somewhere in Sri Lanka"), of("", "LK"));
        assert_eq!(at("India"), of("", "IN"));
        assert_eq!(at("Valparai"), of("Tamil Nadu", "IN"));
        assert_eq!(at("Panna, Italy"), of("", "IT"));
        assert_eq!(at("nowhere at all"), of("", ""));
        // A state before a town that is called so somewhere: Genoa is "Goa" to some.
        assert_eq!(at("Goa"), of("Goa", "IN"));
        assert_eq!(at("Kochi"), of("Kerala", "IN"));
        assert_eq!(at("Tamilnadu"), of("Tamil Nadu", "IN"));
        assert_eq!(at("Mysore"), of("Karnataka", "IN"));
        assert_eq!(at("Bharatpur"), of("Rajasthan", "IN"));
        assert_eq!(at("a lake at Pollachi"), of("Tamil Nadu", "IN"));
        assert_eq!(at("kabini backwaters"), of("Karnataka", "IN"));
        assert_eq!(at("10.33, 76.95").1, "IN");
    }

    #[test]
    fn every_reserve_is_somewhere_and_named_once() {
        let (_, rows) = crate::csv::records(WILD);
        let mut seen = std::collections::BTreeSet::new();
        for r in &rows {
            assert_eq!(r.len(), 5, "{r:?}");
            for n in r[0].split('|') {
                assert!(seen.insert(normalise(n)), "{n} twice");
                let p = wild(&normalise(n)).unwrap();
                assert!(parse_coordinates(&format!("{}, {}", p.lat, p.lon)).is_some());
                assert_eq!(p.country.len(), 2);
            }
        }
        assert!(rows.len() > 100);
    }
}
