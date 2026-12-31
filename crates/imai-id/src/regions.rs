// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What has been recorded where. `regions.csv` holds, for regions of 5 by 10 degrees, the species
//! people and cameras recorded there in the field, and roughly how often (from GBIF's counts,
//! `tools/build_regions.py`). A country may be large: Eld's Deer lives in India, but only in
//! Manipur, two thousand kilometres from where a Blackbuck is photographed.

use std::collections::HashMap;

const ALL: &str = include_str!("regions.csv");
/// The size of a region, in degrees.
const HIGH: f64 = 5.0;
const WIDE: f64 = 10.0;
/// A place this near a region's edge belongs to the next one too, in degrees.
const EDGE: f64 = 1.5;

/// What was recorded around a place in one group.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Around {
    /// All records.
    pub all: f64,
    /// Records of each species, roughly, by its GBIF key.
    pub of: HashMap<u64, f64>,
}

/// What was recorded around a place in the group with this key ("mammals").
pub fn around(group: &str, lat: f64, lon: f64) -> Around {
    around_in(ALL, group, lat, lon)
}

fn around_in(text: &str, group: &str, lat: f64, lon: f64) -> Around {
    let mut out = Around::default();
    if !lat.is_finite() || !lon.is_finite() {
        return out;
    }
    let edge = |v: f64, step: f64| (v / step).floor() * step;
    let mut places = Vec::new();
    for a in [lat - EDGE, lat + EDGE] {
        for o in [lon - EDGE, lon + EDGE] {
            // Around the back of the world.
            let o = (o + 180.0).rem_euclid(360.0) - 180.0;
            let start = format!("{},{},{group},", edge(a, HIGH), edge(o, WIDE));
            if !places.contains(&start) {
                places.push(start);
            }
        }
    }
    let lines = text
        .lines()
        .filter_map(|l| places.iter().find_map(|p| l.strip_prefix(p.as_str())));
    for line in lines {
        let Some((all, species)) = line.split_once(',') else {
            continue;
        };
        out.all += all.parse::<f64>().unwrap_or(0.0);
        let mut key = 0u64;
        for s in species.split(' ') {
            let Some((step, often)) = s.split_at_checked(s.len().saturating_sub(1)) else {
                break;
            };
            let (Ok(step), Some(often)) = (
                u64::from_str_radix(step, 36),
                often.chars().next().and_then(|c| c.to_digit(36)),
            ) else {
                break;
            };
            key += step;
            // From 2 to the power of `often` to just under twice that.
            let n = f64::from(often).exp2();
            *out.of.entry(key).or_default() += if often == 0 { 1.0 } else { n * 1.5 };
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // exact values
mod tests {
    use super::*;

    const SOME: &str = "south,west,group,records,species\n10,70,birds,900,1jq9\n\
        10,70,mammals,1034,50 103 9za\n15,70,mammals,2,50 9z0\n-5,170,mammals,3,50\n-5,-180,mammals,4,71\n";

    #[test]
    fn the_list_knows_where_the_blackbuck_lives() {
        const BLACKBUCK: u64 = 2_441_065;
        for (lat, lon, there) in [(22.0, 72.0, true), (10.3, 77.0, true), (52.0, 5.0, false)] {
            let a = around("mammals", lat, lon);
            assert!(a.all > 1000.0, "{lat} {lon}: {}", a.all);
            assert_eq!(a.of.contains_key(&BLACKBUCK), there, "{lat} {lon}");
        }
        assert!(around("birds", 10.3, 77.0).of.len() > 400);
    }

    #[test]
    fn species_and_how_often_they_were_recorded_come_back() {
        let a = around_in(SOME, "mammals", 12.0, 75.0);
        assert_eq!(a.all, 1034.0);
        assert_eq!((a.of[&5], a.of[&41], a.of[&400]), (1.0, 12.0, 1536.0));
        assert_eq!(a.of.len(), 3);
        // Near the edge the next region counts too.
        let b = around_in(SOME, "mammals", 14.0, 75.0);
        assert_eq!((b.all, b.of[&5], b.of[&364]), (1036.0, 2.0, 1.0));
        // Around the back of the world.
        let c = around_in(SOME, "mammals", -2.0, 179.5);
        assert_eq!((c.all, c.of.len()), (7.0, 2));
        assert_eq!(around_in(SOME, "mammals", 50.0, 0.0), Around::default());
        assert_eq!(around_in(SOME, "mammals", f64::NAN, 0.0), Around::default());
    }
}
