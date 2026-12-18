# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Which birds to expect at a place. Lists are soft: they make expected species likelier and flag unusual ones,
but never rule a bird out, because rarities and vagrants are exactly the photos people care about.

Sources, best first:
  * nearby records: species recorded by GBIF within a radius of the place (online, optional, cached)
  * the country's list: species recorded in that country, from GBIF, shipped in the model pack (offline)
"""
from __future__ import annotations

import json
import math
import os
import time
import urllib.parse
import urllib.request
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from typing import Any

import numpy as np
import numpy.typing as npt

UNUSUAL_WEIGHT = 0.05        # a species off the list is treated as 20x less likely, not impossible
GBIF_SEARCH = "https://api.gbif.org/v1/occurrence/search"
AVES_CLASS_KEY = 212


@dataclass(frozen=True)
class SpeciesList:
    name: str                 # e.g. "Birds recorded in India (GBIF)"
    species: frozenset[int]   # indices into the species list
    source: str               # "country", "nearby"


def place_prior(n_species: int, lst: SpeciesList | None, unusual_weight: float = UNUSUAL_WEIGHT) -> npt.NDArray[np.float32] | None:
    """Log-weights for Engine.identify: 0 for listed species, log(unusual_weight) for the rest. None without a list."""
    if lst is None or not lst.species:
        return None
    if not 0 < unusual_weight <= 1:
        raise ValueError("unusual_weight must be in (0, 1]")
    prior = np.full(n_species, math.log(unusual_weight), dtype=np.float32)
    idx = np.fromiter((i for i in lst.species if 0 <= i < n_species), dtype=np.int64)
    prior[idx] = 0.0
    return prior


def load_country_lists(path: str) -> dict[str, list[int]]:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    if not isinstance(data, dict):
        raise ValueError("country lists file is not a JSON object")
    return {str(k).upper(): [int(i) for i in v] for k, v in data.items()}


def country_list(lists: dict[str, list[int]], country: str, country_name: str = "") -> SpeciesList | None:
    sp = lists.get(country.upper())
    if not sp:
        return None
    return SpeciesList(f"Birds recorded in {country_name or country.upper()} (GBIF)", frozenset(sp), "country")


def load_gbif_keys(path: str) -> dict[int, list[int]]:
    """GBIF species key -> indices into the species list (one GBIF species can be several eBird species after a split)."""
    out: dict[int, list[int]] = {}
    with open(path, encoding="utf-8") as f:
        next(f, None)                                   # header: gbif_key,index
        for line in f:
            k, _, i = line.strip().partition(",")
            if k and i:
                out.setdefault(int(k), []).append(int(i))
    return out


Fetch = Callable[[str], bytes]


def _fetch(url: str) -> bytes:
    if not url.startswith("https://api.gbif.org/"):
        raise ValueError(f"refusing to fetch {url}")
    req = urllib.request.Request(url, headers={"User-Agent": "Imai (github.com/varunmarimuthu-alt/imai)"})
    with urllib.request.urlopen(req, timeout=30) as r:  # noqa: S310 - host checked above
        return bytes(r.read(5 << 20))


def nearby_url(lat: float, lon: float, radius_km: int) -> str:
    q = {"classKey": AVES_CLASS_KEY, "geoDistance": f"{lat:.3f},{lon:.3f},{radius_km}km", "facet": "speciesKey",
         "facetLimit": 3000, "limit": 0, "occurrenceStatus": "PRESENT", "hasGeospatialIssue": "false"}
    return GBIF_SEARCH + "?" + urllib.parse.urlencode(q)


def parse_facets(payload: Any, gbif_keys: dict[int, list[int]], min_records: int = 2) -> set[int]:
    if not isinstance(payload, dict):
        return set()
    facets = payload.get("facets") or []
    out: set[int] = set()
    for facet in facets:
        for c in facet.get("counts", []):
            try:
                key, count = int(c["name"]), int(c["count"])
            except (KeyError, ValueError, TypeError):
                continue
            if count >= min_records and key in gbif_keys:
                out.update(gbif_keys[key])
    return out


def nearby_list(lat: float, lon: float, gbif_keys: dict[int, list[int]], cache_dir: str, radius_km: int = 100,
                fetch: Fetch = _fetch, max_age_days: int = 180, min_species: int = 20) -> SpeciesList | None:
    """Species with at least two GBIF records within radius_km. Cached per ~10 km square for max_age_days.
    Returns None (and the caller falls back to the country list) if offline or if too few records exist."""
    os.makedirs(cache_dir, exist_ok=True)
    cell = f"{round(lat, 1):+.1f}_{round(lon, 1):+.1f}_{radius_km}"
    path = os.path.join(cache_dir, f"gbif_{cell}.json")
    species: Iterable[int] | None = None
    try:
        if os.path.isfile(path) and time.time() - os.path.getmtime(path) < max_age_days * 86400:
            with open(path, encoding="utf-8") as f:
                species = json.load(f)["species"]
    except (OSError, ValueError, KeyError):
        species = None
    if species is None:
        try:
            payload = json.loads(fetch(nearby_url(round(lat, 1), round(lon, 1), radius_km)).decode("utf-8"))
        except Exception:  # noqa: BLE001 - offline or GBIF down: the country list takes over
            return None
        species = sorted(parse_facets(payload, gbif_keys))
        tmp = path + ".part"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump({"species": list(species), "fetched": time.strftime("%Y-%m-%d")}, f)
        os.replace(tmp, path)
    sp = frozenset(int(i) for i in species)
    if len(sp) < min_species:
        return None
    return SpeciesList(f"Birds recorded within {radius_km} km (GBIF)", sp, "nearby")
