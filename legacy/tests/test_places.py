# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Places (typed or GPS) and soft species lists."""
import json
import math
import os

import numpy as np
import pytest
from test_birdid import engine, fake_detector, letterboxed, photo

from imai.birdid import lists
from imai.birdid.places import Gazetteer, Place, km_between, parse_coordinates

PLACES = [Place("Valparai", "Tamil Nadu", "IN", 10.3270, 76.9550, 70000),
          Place("Coimbatore", "Tamil Nadu", "IN", 11.0168, 76.9558, 1600000),
          Place("Bengaluru", "Karnataka", "IN", 12.9716, 77.5946, 8400000),
          Place("Kandy", "Central", "LK", 7.2906, 80.6337, 125000),
          Place("Valpara", "Somewhere", "XX", 0.0, 0.0, 10)]
ALTS = [[], ["Kovai"], ["Bangalore"], [], []]


def gaz():
    return Gazetteer(PLACES, ALTS)


def test_coordinates():
    assert parse_coordinates("10.32, 76.95") == (10.32, 76.95)
    assert parse_coordinates("-33.9 151.2") == (-33.9, 151.2)
    assert parse_coordinates("95, 10") is None and parse_coordinates("Valparai") is None
    assert km_between(11.0168, 76.9558, 10.3270, 76.9550) == pytest.approx(76.7, abs=1)


def test_search_ranks_and_qualifies():
    g = gaz()
    assert [p.name for p in g.search("valparai")] == ["Valparai"]
    assert [p.name for p in g.search("Valpar")] == ["Valparai", "Valpara"]          # bigger town first
    assert [p.name for p in g.search("valpar, tamil")] == ["Valparai"]               # state qualifier
    assert [p.name for p in g.search("Bangalore")] == ["Bengaluru"]                  # alternate name
    assert [p.name for p in g.search("kandy lk")] == ["Kandy"]                        # country code
    assert g.search("kandy, IN") == []
    hit = g.search("10.33, 76.96")[0]
    assert hit.country == "IN" and hit.admin1 == "Tamil Nadu" and hit.lat == 10.33
    assert g.search("   ") == []


def test_nearest():
    place, km = gaz().nearest(10.35, 76.90)
    assert place.name == "Valparai" and km < 10


def test_place_prior_is_soft():
    sl = lists.SpeciesList("test", frozenset({0, 2}), "country")
    prior = lists.place_prior(4, sl)
    assert prior[0] == 0 and prior[2] == 0 and prior[1] == pytest.approx(math.log(0.05))
    assert lists.place_prior(4, None) is None
    with pytest.raises(ValueError):
        lists.place_prior(4, sl, unusual_weight=0)


def test_prior_changes_ranking_and_flags_unusual():
    img = photo(colour=(150, 150, 20))                       # as red as green: the place decides
    e = engine(fake_detector(letterboxed((150, 100, 250, 200), 400, 300)))
    green_here = lists.place_prior(4, lists.SpeciesList("x", frozenset({1}), "nearby"))
    red_here = lists.place_prior(4, lists.SpeciesList("x", frozenset({0}), "nearby"))
    assert e.identify(img, prior=green_here).best.species.code == "grebir1"
    assert e.identify(img, prior=red_here).best.species.code == "redbir1"

    strong_red = photo(colour=(230, 10, 10))
    r = e.identify(strong_red, prior=green_here)               # clear red bird where only green is expected
    assert r.best.species.code == "redbir1" and r.expected_here is False and r.status == "check"
    assert r.note == "not usually seen here"
    again = e.score(r.embedding)                                # re-scored for the whole world: sure again
    assert again.status == "identified" and again.expected_here is None


def test_country_lists_and_keys(tmp_path):
    p = tmp_path / "c.json"
    p.write_text(json.dumps({"in": [0, 2], "LK": [1]}), encoding="utf-8")
    cl = lists.load_country_lists(str(p))
    assert cl == {"IN": [0, 2], "LK": [1]}
    sl = lists.country_list(cl, "in", "India")
    assert sl.name == "Birds recorded in India (GBIF)" and sl.species == {0, 2}
    assert lists.country_list(cl, "FR") is None
    k = tmp_path / "k.csv"
    k.write_text("gbif_key,index\n2480528,0\n2480529,3\n2480529,4\n", encoding="utf-8")
    assert lists.load_gbif_keys(str(k)) == {2480528: [0], 2480529: [3, 4]}


def test_nearby_list_fetches_caches_and_falls_back(tmp_path):
    keys = {1000 + i: [i] for i in range(40)}
    payload = {"facets": [{"field": "SPECIES_KEY", "counts": [{"name": str(1000 + i), "count": 5} for i in range(30)]
                           + [{"name": "1035", "count": 1}, {"name": "999999", "count": 50}]}]}
    calls = []

    def fetch(url):
        calls.append(url)
        assert "geoDistance=10.300%2C77.000%2C100km" in url and "classKey=212" in url
        return json.dumps(payload).encode()

    cache = str(tmp_path / "cache")
    sl = lists.nearby_list(10.327, 76.955, keys, cache, fetch=fetch)
    assert sl is not None and sl.species == frozenset(range(30)) and sl.source == "nearby"   # 1035: one record only
    assert lists.nearby_list(10.31, 76.97, keys, cache, fetch=fetch).species == sl.species
    assert len(calls) == 1                                                                  # second time from cache
    assert os.listdir(cache) == ["gbif_+10.3_+77.0_100.json"]

    def offline(url):
        raise OSError("no network")
    assert lists.nearby_list(20.0, 70.0, keys, cache, fetch=offline) is None
    assert lists.nearby_list(30.0, 70.0, keys, cache, fetch=lambda u: b'{"facets": []}') is None   # too few
    assert lists.parse_facets("nonsense", keys) == set()
    with pytest.raises(ValueError):
        lists._fetch("https://example.com/x")


def test_gazetteer_csv(tmp_path):
    p = tmp_path / "places.csv"
    p.write_text("name,admin1,country,lat,lon,population,alternates\n"
                 "Bengaluru,Karnataka,IN,12.97,77.59,8400000,Bangalore|Bengalooru\n", encoding="utf-8")
    g = Gazetteer.from_csv(str(p))
    assert g.search("bengalooru")[0].label == "Bengaluru, Karnataka, IN"
    assert np.isfinite(g.nearest(0, 0)[1])
