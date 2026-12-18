# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Where a photo was taken: typed place names and GPS, matched offline against a gazetteer of towns (GeoNames)."""
from __future__ import annotations

import csv
import math
import re
from dataclasses import dataclass

import numpy as np

from .taxonomy import normalise

EARTH_KM = 6371.0
_COORDS = re.compile(r"^\s*(-?\d{1,2}(?:\.\d+)?)\s*[, ]\s*(-?\d{1,3}(?:\.\d+)?)\s*$")


@dataclass(frozen=True)
class Place:
    name: str
    admin1: str          # state / province
    country: str         # ISO 3166-1 alpha-2, e.g. "IN"
    lat: float
    lon: float
    population: int = 0

    @property
    def label(self) -> str:
        return ", ".join(x for x in (self.name, self.admin1, self.country) if x)


def parse_coordinates(text: str) -> tuple[float, float] | None:
    """'10.32, 76.95' or '10.32 76.95' -> (lat, lon); anything else -> None."""
    m = _COORDS.match(text)
    if not m:
        return None
    lat, lon = float(m.group(1)), float(m.group(2))
    return (lat, lon) if -90 <= lat <= 90 and -180 <= lon <= 180 else None


def km_between(lat1: float, lon1: float, lat2: float, lon2: float) -> float:
    p1, p2 = math.radians(lat1), math.radians(lat2)
    dp, dl = p2 - p1, math.radians(lon2 - lon1)
    a = math.sin(dp / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(dl / 2) ** 2
    return 2 * EARTH_KM * math.asin(min(1.0, math.sqrt(a)))


class Gazetteer:
    def __init__(self, places: list[Place], alternates: list[list[str]] | None = None):
        if not places:
            raise ValueError("gazetteer is empty")
        self.places = places
        self._keys = [normalise(p.name) for p in places]
        self._alts = [[normalise(a) for a in alts] for alts in (alternates or [[] for _ in places])]
        self._lat = np.radians(np.array([p.lat for p in places], dtype=np.float64))
        self._lon = np.radians(np.array([p.lon for p in places], dtype=np.float64))

    @classmethod
    def from_csv(cls, path: str) -> Gazetteer:
        places, alts = [], []
        with open(path, newline="", encoding="utf-8") as f:
            for r in csv.DictReader(f):
                places.append(Place(r["name"], r.get("admin1", ""), r["country"], float(r["lat"]), float(r["lon"]),
                                    int(r.get("population") or 0)))
                alts.append([a for a in (r.get("alternates") or "").split("|") if a])
        return cls(places, alts)

    def nearest(self, lat: float, lon: float) -> tuple[Place, float]:
        """The nearest town and its distance in km."""
        la, lo = math.radians(lat), math.radians(lon)
        a = np.sin((self._lat - la) / 2) ** 2 + np.cos(la) * np.cos(self._lat) * np.sin((self._lon - lo) / 2) ** 2
        i = int(np.argmin(a))
        return self.places[i], float(2 * EARTH_KM * np.arcsin(np.sqrt(min(1.0, float(a[i])))))

    def search(self, text: str, limit: int = 8) -> list[Place]:
        """Places for typed text. 'Valparai', 'valparai, tamil nadu', 'Kandy LK' or '10.32, 76.95'.
        Exact names first, then names starting with the text, then containing it; bigger towns first within each."""
        coords = parse_coordinates(text)
        if coords is not None:
            near, _km = self.nearest(*coords)
            return [Place(f"{coords[0]:.4f}, {coords[1]:.4f}", near.admin1, near.country, coords[0], coords[1])]
        head, _, qual = text.partition(",")
        name = normalise(head)
        qualifier = normalise(qual)
        if not name:
            return []
        words = name.split()
        if not qualifier and len(words) > 1 and len(words[-1]) == 2:       # "Kandy LK"
            name, qualifier = " ".join(words[:-1]), words[-1]
        hits: list[tuple[int, int, int]] = []
        for i, (key, alts) in enumerate(zip(self._keys, self._alts, strict=True)):
            names = [key, *alts]
            if name in names:
                rank = 0
            elif any(n.startswith(name) for n in names):
                rank = 1
            elif len(name) >= 4 and any(name in n for n in names):
                rank = 2
            else:
                continue
            p = self.places[i]
            if qualifier and qualifier not in (normalise(p.admin1), p.country.lower()) \
                    and not normalise(p.admin1).startswith(qualifier):
                continue
            hits.append((rank, -p.population, i))
        hits.sort()
        return [self.places[i] for *_k, i in hits[:limit]]
