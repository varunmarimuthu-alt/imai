// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What to expect at a place. Lists are soft: species on the list keep their odds, the rest are
//! made 20× less likely, never impossible, because rarities and vagrants are the photos people
//! care about most. An unusual best guess always goes to "check".
//!
//! Sources, best first: species with GBIF records within 100 km (online, opt-in, cached for
//! 180 days per 0.1° square), then the country's list shipped in each group's pack (offline).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::IdError;

/// A species off the list counts as this many times as likely (as a log prior).
pub const UNUSUAL_WEIGHT: f32 = 0.05;
/// For one not recorded in the country but in one around it: birds on the move do not stop at
/// borders. Still left to the user to check.
pub const NEAR_WEIGHT: f32 = 0.19;
/// For a bird that is elsewhere at this time of the year ([`crate::seasons`]). Some stay behind or
/// come early, so it is left to the user to check.
pub const AWAY_WEIGHT: f32 = 0.15;
/// Below this a species is unusual at a place: a best guess that is goes to the user.
pub const EXPECTED: f32 = 0.2;
/// For one that nobody has recorded in the field anywhere around, where many others were.
pub const NOWHERE_WEIGHT: f32 = 0.02;
/// Field records of a group around a place before they say anything ([`crate::regions`]).
pub const RECORDS: f64 = 300.0;
/// A species with this share of its group's records is as likely as any; a rarer one less, by the
/// power [`RARER`], but never less than [`RAREST`]: rarities are what people care about.
const USUAL_SHARE: f64 = 0.003;
const RARER: f32 = 0.75;
const RAREST: f32 = 0.1;
/// The opt-in GBIF occurrence search.
pub const GBIF_SEARCH: &str = "https://api.gbif.org/v1/occurrence/search";

/// A list of species expected at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeciesList {
    /// "Recorded in India (GBIF)".
    pub name: String,
    /// Indices into the group's species list.
    pub species: BTreeSet<usize>,
    /// Where it came from.
    pub source: ListSource,
}

/// Where a list came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListSource {
    /// The country's list in the pack.
    Country,
    /// GBIF records nearby (online).
    Nearby,
}

/// Log weights: 0 for listed species, `ln(NEAR_WEIGHT)` for those of the countries around
/// (`near`), `ln(UNUSUAL_WEIGHT)` for the rest. `None` without a usable list.
pub fn place_prior(
    n_species: usize,
    list: Option<&SpeciesList>,
    near: &BTreeSet<usize>,
) -> Option<Vec<f32>> {
    let list = list.filter(|l| !l.species.is_empty())?;
    let mut prior = vec![UNUSUAL_WEIGHT.ln(); n_species];
    for &i in near {
        if let Some(p) = prior.get_mut(i) {
            *p = NEAR_WEIGHT.ln();
        }
    }
    for &i in &list.species {
        if let Some(p) = prior.get_mut(i) {
            *p = 0.0;
        }
    }
    Some(prior)
}

/// Weighs every species by how often it was recorded in the field around the place, in place of
/// whether its country has it: a country is large, and its list has every stray and every animal
/// in a zoo. On 636 field photos from India and Africa, half of them not used to choose the
/// numbers, the first guess was right for 87 % of the mammals instead of 79 %, and for 91 % of
/// the birds instead of 86 %, with fewer wrong ones filed without asking. `keys`: GBIF species key
/// to indices.
#[allow(clippy::implicit_hasher)] // maps made by this module with the standard hasher
pub fn by_records(
    prior: &mut [f32],
    around: &crate::regions::Around,
    keys: &HashMap<u64, Vec<usize>>,
) {
    if around.all < RECORDS {
        return;
    }
    let mut records = vec![0.0f64; prior.len()];
    for (k, n) in &around.of {
        for &i in keys.get(k).into_iter().flatten() {
            if let Some(r) = records.get_mut(i) {
                *r += n;
            }
        }
    }
    for (p, n) in prior.iter_mut().zip(records) {
        #[allow(clippy::cast_possible_truncation)] // a share
        let share = (n / around.all / USUAL_SHARE) as f32;
        *p = if n > 0.0 {
            (RARER * share.ln()).clamp(RAREST.ln(), 0.0)
        } else {
            NOWHERE_WEIGHT.ln()
        };
    }
}

/// Whether a species with this log weight is usual at the place.
pub fn expected(prior: f32) -> bool {
    prior >= EXPECTED.ln()
}

/// Makes those that are `away` at this time of the year less likely. What is unusual anyway stays
/// as it is.
pub fn without_away(prior: &mut [f32], away: impl IntoIterator<Item = usize>) {
    for i in away {
        if let Some(p) = prior.get_mut(i) {
            *p = p.min(AWAY_WEIGHT.ln());
        }
    }
}

/// Why a species with this log weight is not expected, in words. `None` if it is.
pub fn why_not(prior: f32) -> Option<&'static str> {
    if expected(prior) {
        None
    } else if (prior - AWAY_WEIGHT.ln()).abs() < 1e-6 {
        Some("not usually here at this time of the year")
    } else {
        Some("not usually seen here")
    }
}

/// Country code → species indices, from the pack's JSON.
///
/// # Errors
/// [`IdError::Pack`] if it is not a JSON object of integer lists.
pub fn load_country_lists(text: &str) -> Result<HashMap<String, Vec<usize>>, IdError> {
    let v: BTreeMap<String, Vec<usize>> =
        serde_json::from_str(text).map_err(|e| IdError::Pack(format!("country lists: {e}")))?;
    Ok(v.into_iter().map(|(k, v)| (k.to_uppercase(), v)).collect())
}

/// The country's list, named for the user.
#[allow(clippy::implicit_hasher)] // maps made by this module with the standard hasher
pub fn country_list(
    lists: &HashMap<String, Vec<usize>>,
    country: &str,
    country_name: Option<&str>,
) -> Option<SpeciesList> {
    let sp = lists
        .get(&country.to_uppercase())
        .filter(|v| !v.is_empty())?;
    Some(SpeciesList {
        name: format!(
            "Recorded in {} (GBIF)",
            country_name.unwrap_or(&country.to_uppercase())
        ),
        species: sp.iter().copied().collect(),
        source: ListSource::Country,
    })
}

/// GBIF species key → species indices (one GBIF species can be several after a split).
pub fn load_gbif_keys(text: &str) -> HashMap<u64, Vec<usize>> {
    let mut out: HashMap<u64, Vec<usize>> = HashMap::new();
    for line in text.lines().skip(1) {
        if let Some((k, i)) = line.trim().split_once(',')
            && let (Ok(k), Ok(i)) = (k.parse(), i.parse())
        {
            out.entry(k).or_default().push(i);
        }
    }
    out
}

/// The opt-in GBIF query: species facets for the group's taxa within `radius_km` of a point
/// rounded to 0.1°. Only the rounded point and the taxa are sent.
pub fn nearby_url(taxon_keys: &[u64], lat: f64, lon: f64, radius_km: u32) -> String {
    let taxa: Vec<String> = taxon_keys.iter().map(|k| format!("taxonKey={k}")).collect();
    format!(
        "{GBIF_SEARCH}?{}&geoDistance={:.3}%2C{:.3}%2C{radius_km}km&facet=speciesKey&facetLimit=2000&limit=0&occurrenceStatus=PRESENT&hasGeospatialIssue=false",
        taxa.join("&"),
        round1(lat),
        round1(lon)
    )
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round_ties_even() / 10.0
}

/// Species with at least `min_records` records in a GBIF facet response.
#[allow(clippy::implicit_hasher)] // maps made by this module with the standard hasher
pub fn parse_facets(
    payload: &serde_json::Value,
    keys: &HashMap<u64, Vec<usize>>,
    min_records: u64,
) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let facets = payload.get("facets").and_then(serde_json::Value::as_array);
    for facet in facets.into_iter().flatten() {
        for c in facet
            .get("counts")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let key = c.get("name").and_then(|n| {
                n.as_str()
                    .and_then(|s| s.parse().ok())
                    .or_else(|| n.as_u64())
            });
            let count = c.get("count").and_then(serde_json::Value::as_u64);
            if let (Some(k), Some(n)) = (key, count)
                && n >= min_records
                && let Some(idx) = keys.get(&k)
            {
                out.extend(idx);
            }
        }
    }
    out
}

/// Fetches a URL (the caller decides whether the network may be used at all).
pub trait Fetch {
    /// The body.
    ///
    /// # Errors
    /// [`IdError::Network`] if it fails.
    fn get(&self, url: &str) -> Result<Vec<u8>, IdError>;
}

/// How long a cached nearby list is used.
pub const NEARBY_MAX_AGE: Duration = Duration::from_hours(180 * 24);

/// Where and how to look for nearby records of one group.
#[derive(Debug, Clone, Copy)]
pub struct NearbySource<'a> {
    /// The group's key, for the cache file's name.
    pub group_key: &'a str,
    /// The group's GBIF taxa.
    pub taxon_keys: &'a [u64],
    /// GBIF species key → species indices.
    pub gbif_keys: &'a HashMap<u64, Vec<usize>>,
    /// Imai's own cache folder.
    pub cache_dir: &'a Path,
    /// Radius in km.
    pub radius_km: u32,
}

/// Species with at least two GBIF records within the radius, for one group. Cached per 0.1°
/// square in the cache folder (Imai's own). `None` (and the country list takes over) when
/// offline, when GBIF fails, or when fewer than 20 species are recorded.
pub fn nearby_list(
    src: &NearbySource<'_>,
    lat: f64,
    lon: f64,
    fetch: Option<&dyn Fetch>,
) -> Option<SpeciesList> {
    let radius_km = src.radius_km;
    let cell = format!(
        "gbif_{}_{:+.1}_{:+.1}_{radius_km}.json",
        src.group_key,
        round1(lat),
        round1(lon)
    );
    let path = src.cache_dir.join(&cell);
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < NEARBY_MAX_AGE);
    let cached: Option<BTreeSet<usize>> = fresh
        .then(|| std::fs::read(&path).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| serde_json::from_value(v.get("species")?.clone()).ok());
    let species = if let Some(s) = cached {
        s
    } else {
        let body = fetch?
            .get(&nearby_url(src.taxon_keys, lat, lon, radius_km))
            .ok()?;
        let payload: serde_json::Value = serde_json::from_slice(&body).ok()?;
        let s = parse_facets(&payload, src.gbif_keys, 2);
        let doc = serde_json::json!({"species": s, "taxa": src.taxon_keys});
        if let Err(e) =
            crate::own_files::write_atomic(src.cache_dir, &cell, doc.to_string().as_bytes())
        {
            tracing::warn!("could not cache GBIF nearby list: {e}");
        }
        s
    };
    (species.len() >= 20).then(|| SpeciesList {
        name: format!("Recorded within {radius_km} km (GBIF)"),
        species,
        source: ListSource::Nearby,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)] // tests; exact values
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake<'a>(&'a Cell<u32>, String);
    impl Fetch for Fake<'_> {
        fn get(&self, url: &str) -> Result<Vec<u8>, IdError> {
            assert!(url.starts_with(GBIF_SEARCH));
            self.0.set(self.0.get() + 1);
            Ok(self.1.clone().into_bytes())
        }
    }

    #[test]
    fn priors_are_soft() {
        let l = SpeciesList {
            name: String::new(),
            species: [1, 9].into(),
            source: ListSource::Country,
        };
        let p = place_prior(3, Some(&l), &BTreeSet::new()).unwrap();
        assert_eq!(p[1], 0.0);
        assert!((p[0] - 0.05f32.ln()).abs() < 1e-6);
        assert!(place_prior(3, None, &BTreeSet::new()).is_none());
        // Away in this month: to be checked, and no less likely than a stranger.
        let mut away = p.clone();
        without_away(&mut away, [0, 1, 99]);
        assert_eq!(away[0], p[0]);
        assert_eq!(why_not(away[0]), Some("not usually seen here"));
        assert_eq!(
            why_not(away[1]),
            Some("not usually here at this time of the year")
        );
        assert_eq!(why_not(p[1]), None);
        // Of a country around: between the two. What the country itself has stays as it is.
        let near = place_prior(3, Some(&l), &BTreeSet::from([0, 1, 2])).unwrap();
        for i in 0..3 {
            assert!(if p[i] < 0.0 {
                near[i] > p[i] && near[i] < 0.0
            } else {
                near[i] == 0.0
            });
        }
    }

    #[test]
    fn what_is_recorded_around_counts_for_more_than_the_country() {
        let keys: HashMap<u64, Vec<usize>> = (0..5u64)
            .map(|k| (100 + k, vec![usize::try_from(k).unwrap()]))
            .collect();
        let of = [(100, 9000.0), (101, 20.0), (102, 1.0), (104, 5.0)];
        let mut around = crate::regions::Around {
            all: 10_000.0,
            of: of.into(),
        };
        // The country has 0 to 3; 4 is news to it.
        let country = [0.0, 0.0, 0.0, 0.0, UNUSUAL_WEIGHT.ln()];
        let mut p = country;
        by_records(&mut p, &around, &keys);
        assert_eq!(p[0], 0.0);
        assert!(p[1] < 0.0 && expected(p[1]), "less common: {p:?}");
        assert!(!expected(p[2]) && p[2] >= RAREST.ln() - 1e-6, "rare: {p:?}");
        assert!(p[3] < p[2], "nobody has seen it there: {p:?}");
        assert!(p[4] > country[4], "it is there after all: {p:?}");
        // Few records say nothing.
        around.all = 200.0;
        let mut q = country;
        by_records(&mut q, &around, &keys);
        assert_eq!(q, country);
    }

    #[test]
    fn nearby_is_fetched_once_then_cached() {
        let d = tempfile::tempdir().unwrap();
        let keys: HashMap<u64, Vec<usize>> = (0..30)
            .map(|k| (1000 + k, vec![usize::try_from(k).unwrap()]))
            .collect();
        let counts: Vec<String> = (0..30)
            .map(|k| {
                format!(
                    r#"{{"name":"{}","count":{}}}"#,
                    1000 + k,
                    if k == 0 { 1 } else { 5 }
                )
            })
            .collect();
        let body = format!(r#"{{"facets":[{{"counts":[{}]}}]}}"#, counts.join(","));
        let calls = Cell::new(0);
        let f = Fake(&calls, body);
        let src = NearbySource {
            group_key: "birds",
            taxon_keys: &[212],
            gbif_keys: &keys,
            cache_dir: d.path(),
            radius_km: 100,
        };
        let a = nearby_list(&src, 10.33, 76.95, Some(&f)).unwrap();
        assert_eq!(a.species.len(), 29, "one record is not enough");
        let b = nearby_list(&src, 10.31, 76.95, Some(&f)).unwrap();
        assert_eq!((a, calls.get()), (b, 1));
        assert!(nearby_list(&src, 50.0, 0.0, None).is_none(), "offline");
        assert!(nearby_url(&[212], 10.33, 76.95, 100).contains("geoDistance=10.300%2C"));
        assert!(nearby_url(&[212], 10.33, 76.95, 100).contains("taxonKey=212"));
    }

    #[test]
    fn country_lists_and_keys() {
        let l = load_country_lists(r#"{"in": [1, 2]}"#).unwrap();
        assert_eq!(
            country_list(&l, "IN", Some("India")).unwrap().name,
            "Recorded in India (GBIF)"
        );
        assert!(country_list(&l, "LK", None).is_none());
        let k = load_gbif_keys("gbif_key,index\n5,1\n5,2\nx,3\n");
        assert_eq!(k[&5], vec![1, 2]);
    }
}
