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

/// The towns.
#[derive(Debug, Clone)]
pub struct Gazetteer {
    places: Vec<Place>,
    keys: Vec<String>,
    alts: Vec<Vec<String>>,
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
        Ok(Self { places, keys, alts })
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
}
