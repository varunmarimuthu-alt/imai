// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! From a place to soft priors for every ready group: the gazetteer finds the town (from GPS or
//! typed text), each group's country list (or, opt-in, GBIF records within 100 km) gives what
//! is expected there.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::IdError;
use crate::lists::{self, Fetch, SpeciesList};
use crate::pack::{Group, GroupState, Pack};
use crate::places::{Gazetteer, Place};

/// Species of countries this near count for more than those of the rest of the world: migrants
/// and strays come from there.
const AROUND_KM: f64 = 800.0;
/// Radius for nearby records.
pub const NEARBY_KM: u32 = 100;

struct GroupLists {
    countries: HashMap<String, Vec<usize>>,
    gbif_keys: HashMap<u64, Vec<usize>>,
    taxa: Vec<u64>,
    species: usize,
}

/// The place data of an installed pack. The default knows no places.
#[derive(Default)]
pub struct Locality {
    gazetteer: Option<Gazetteer>,
    country_names: BTreeMap<String, String>,
    groups: BTreeMap<Group, GroupLists>,
}

/// The lists chosen for one place.
#[derive(Debug, Clone, Default)]
pub struct PlacePriors {
    /// The town, when known.
    pub place: Option<Place>,
    /// Log priors per group.
    pub priors: BTreeMap<Group, Vec<f32>>,
    /// The list used per group, for display ("Recorded in India (GBIF)").
    pub lists: BTreeMap<Group, String>,
}

impl Locality {
    /// Reads the gazetteer and every ready group's lists.
    ///
    /// # Errors
    /// If a listed file cannot be read.
    pub fn load(pack: &Pack) -> Result<Self, IdError> {
        let m = &pack.manifest;
        let text = |n: &str| -> Result<String, IdError> {
            String::from_utf8(std::fs::read(pack.path(n))?)
                .map_err(|_| IdError::Pack(format!("{n} is not UTF-8")))
        };
        let gazetteer = m
            .gazetteer
            .as_deref()
            .map(|g| Gazetteer::from_csv(&text(g)?))
            .transpose()?;
        let mut groups = BTreeMap::new();
        for spec in &m.groups {
            if pack.groups.get(&spec.group) != Some(&GroupState::Ready) {
                continue;
            }
            let countries = match &spec.country_lists {
                Some(c) => lists::load_country_lists(&text(c)?)?,
                None => HashMap::new(),
            };
            let gbif_keys = match &spec.gbif_keys {
                Some(k) => lists::load_gbif_keys(&text(k)?),
                None => HashMap::new(),
            };
            let species = crate::csv::records(&text(&spec.species)?).1.len();
            groups.insert(
                spec.group,
                GroupLists {
                    countries,
                    gbif_keys,
                    taxa: spec.gbif_taxon_keys.clone(),
                    species,
                },
            );
        }
        Ok(Self {
            gazetteer,
            country_names: m.country_names.clone(),
            groups,
        })
    }

    /// Whether places can be used at all.
    pub fn has_gazetteer(&self) -> bool {
        self.gazetteer.is_some()
    }

    /// A country's English name.
    pub fn country_name(&self, iso: &str) -> Option<&str> {
        self.country_names
            .get(&iso.to_uppercase())
            .map(String::as_str)
    }

    /// The town for GPS, or the place meant by typed text ([`Gazetteer::meant`]).
    pub fn place(&self, gps: Option<(f64, f64)>, typed: Option<&str>) -> Option<Place> {
        let g = self.gazetteer.as_ref()?;
        if let Some((lat, lon)) = gps {
            let (p, _) = g.nearest(lat, lon);
            return Some(Place {
                lat,
                lon,
                ..p.clone()
            });
        }
        g.meant(typed?, &self.country_names)
    }

    /// Other places the text may mean ([`Gazetteer::others`]).
    pub fn others(&self, typed: &str, but: Option<&Place>, limit: usize) -> Vec<Place> {
        let g = self.gazetteer.as_ref();
        g.map(|g| g.others(typed, but, &self.country_names, limit))
            .unwrap_or_default()
    }

    /// A place in words: "Little Rann of Kutch, Gujarat, India".
    pub fn in_words(&self, p: &Place) -> String {
        let country = self.country_name(&p.country).unwrap_or(&p.country);
        // What was typed may name them already.
        let has = |s: &str| p.name.to_lowercase().contains(&s.to_lowercase());
        let mut words = p.name.clone();
        for more in [p.admin1.as_str(), country] {
            if !more.is_empty() && !has(more) {
                words = format!("{words}, {more}");
            }
        }
        words
    }

    /// How often species `i` of a group was recorded in the field around `place`.
    pub fn records(&self, g: Group, place: Option<&Place>, i: usize) -> f64 {
        let (Some(p), Some(gl)) = (place, self.groups.get(&g)) else {
            return 0.0;
        };
        let around = crate::regions::around(g.key(), p.lat, p.lon);
        let keys = gl.gbif_keys.iter().filter(|(_, v)| v.contains(&i));
        keys.filter_map(|(k, _)| around.of.get(k)).sum()
    }

    /// How many field records a group has around `place`.
    pub fn records_of(&self, g: Group, place: Option<&Place>) -> f64 {
        place.map_or(0.0, |p| crate::regions::around(g.key(), p.lat, p.lon).all)
    }

    /// Priors for every ready group at `place`, in `month` if it is known. With `online`
    /// (opt-in), GBIF records within 100 km come first, cached in the given folder.
    pub fn priors(
        &self,
        place: &Place,
        month: Option<u32>,
        online: Option<(&dyn Fetch, &Path)>,
    ) -> PlacePriors {
        let away = month.map_or_else(Vec::new, |m| crate::seasons::away(place.lat, place.lon, m));
        let mut out = PlacePriors {
            place: Some(place.clone()),
            ..PlacePriors::default()
        };
        let cname = self
            .country_names
            .get(&place.country.to_uppercase())
            .map(String::as_str);
        let around = self
            .gazetteer
            .as_ref()
            .map(|g| g.countries_near(place, AROUND_KM))
            .unwrap_or_default();
        for (g, gl) in &self.groups {
            let nearby: Option<SpeciesList> = match online {
                Some((fetch, cache)) if !gl.gbif_keys.is_empty() && !gl.taxa.is_empty() => {
                    let src = lists::NearbySource {
                        group_key: g.key(),
                        taxon_keys: &gl.taxa,
                        gbif_keys: &gl.gbif_keys,
                        cache_dir: cache,
                        radius_km: NEARBY_KM,
                    };
                    lists::nearby_list(&src, place.lat, place.lon, Some(fetch))
                }
                _ => None,
            };
            let list = nearby.or_else(|| lists::country_list(&gl.countries, &place.country, cname));
            let near = around
                .iter()
                .filter_map(|c| gl.countries.get(c))
                .flatten()
                .copied()
                .collect();
            if let Some(mut p) = lists::place_prior(gl.species, list.as_ref(), &near) {
                let around = crate::regions::around(g.key(), place.lat, place.lon);
                lists::by_records(&mut p, &around, &gl.gbif_keys);
                if *g == Group::Birds {
                    let gone = away.iter().filter_map(|k| gl.gbif_keys.get(k)).flatten();
                    lists::without_away(&mut p, gone.copied());
                }
                out.priors.insert(*g, p);
            }
            if let Some(l) = list {
                out.lists.insert(*g, l.name);
            }
        }
        out
    }
}
