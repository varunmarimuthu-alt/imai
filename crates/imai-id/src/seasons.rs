// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! When birds are away. `seasons.csv` says, for regions of 5 by 10 degrees, in which months a bird
//! seen there in the rest of the year is hardly ever recorded (from GBIF's counts,
//! `tools/build_regions.py`): winter visitors in summer, summer visitors in winter. Nothing is
//! said about regions or birds with few records.

use std::collections::HashMap;

const ALL: &str = include_str!("seasons.csv");
/// The size of a region, in degrees.
const HIGH: f64 = 5.0;
const WIDE: f64 = 10.0;

/// The GBIF keys of birds that are away from a place in `month` (1 to 12).
pub fn away(lat: f64, lon: f64, month: u32) -> Vec<u64> {
    away_in(ALL, lat, lon, month)
}

fn away_in(text: &str, lat: f64, lon: f64, month: u32) -> Vec<u64> {
    if !(1..=12).contains(&month) || !lat.is_finite() || !lon.is_finite() {
        return Vec::new();
    }
    let edge = |v: f64, step: f64| (v / step).floor() * step;
    let region = format!("{},{},", edge(lat, HIGH), edge(lon, WIDE));
    let Some(birds) = text.lines().find_map(|l| l.strip_prefix(&region)) else {
        return Vec::new();
    };
    birds
        .split_whitespace()
        .filter_map(|b| {
            let (key, months) = b.split_once(':')?;
            let months = u16::from_str_radix(months, 16).ok()?;
            (months >> (month - 1) & 1 == 1).then(|| u64::from_str_radix(key, 36).ok())?
        })
        .collect()
}

/// How many birds are listed for each region, by its south and west edge.
pub fn regions() -> HashMap<(i32, i32), usize> {
    ALL.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.splitn(3, ',');
            let at = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            Some((at, f.next()?.split_whitespace().count()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOME: &str = "south,west,away\n10,70,1jq:1e0 zz:800\n-5,-80,2s:1\n";

    #[test]
    fn the_list_knows_when_the_pintail_is_in_the_south_of_india() {
        const PINTAIL: u64 = 2_498_112;
        assert!(regions().len() > 250, "the list is there");
        for (month, gone) in [(1, false), (7, true), (12, false)] {
            assert_eq!(
                away(10.66, 77.01, month).contains(&PINTAIL),
                gone,
                "{month}"
            );
        }
    }

    #[test]
    fn a_winter_visitor_is_away_in_summer_only_and_only_there() {
        let key = u64::from_str_radix("1jq", 36).unwrap_or_default();
        // Pollachi: 10.66 N, 77.01 E. Bits 5 to 8: June to September.
        for (month, gone) in [(1, false), (5, false), (6, true), (9, true), (10, false)] {
            let a = away_in(SOME, 10.66, 77.01, month);
            assert_eq!(a.contains(&key), gone, "{month}");
        }
        assert_eq!(away_in(SOME, 10.66, 77.01, 12).len(), 1);
        assert!(
            away_in(SOME, 51.5, 0.1, 6).is_empty(),
            "nothing is known there"
        );
        assert_eq!(away_in(SOME, -0.2, -78.5, 1).len(), 1, "south and west too");
        for bad in [0, 13, u32::MAX] {
            assert_eq!(away_in(SOME, 10.66, 77.01, bad), Vec::<u64>::new());
        }
        assert_eq!(away_in(SOME, f64::NAN, 77.01, 6), Vec::<u64>::new());
    }
}
