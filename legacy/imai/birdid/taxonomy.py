# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""The species list: one row per species, in the same order as the text embeddings."""
from __future__ import annotations

import csv
import re
import unicodedata
from collections.abc import Iterable
from dataclasses import dataclass

COLUMNS = ("code", "common", "scientific", "order", "family")


@dataclass(frozen=True)
class Species:
    code: str           # eBird species code, e.g. "indpit1"
    common: str         # English name, e.g. "Indian Pitta"
    scientific: str     # e.g. "Pitta brachyura"
    order: str = ""
    family: str = ""


def normalise(name: str) -> str:
    """Lower-case, accents and punctuation removed, single spaces: 'Oriental Magpie-Robin' -> 'oriental magpie robin'."""
    s = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode("ascii").lower()
    s = re.sub(r"[^a-z0-9]+", " ", s)
    return " ".join(s.split())


def _squash(name: str) -> str:
    """Spaces removed too, so 'Magpie Robin' and 'Magpie-Robin' and 'Magpierobin' all meet."""
    return normalise(name).replace(" ", "")


class Taxonomy:
    def __init__(self, species: Iterable[Species]):
        self.species: list[Species] = list(species)
        if not self.species:
            raise ValueError("species list is empty")
        self._index: dict[str, int] = {}
        for i, sp in enumerate(self.species):
            for key in (sp.code.lower(), _squash(sp.common), _squash(sp.scientific)):
                if key:
                    self._index.setdefault(key, i)

    def __len__(self) -> int:
        return len(self.species)

    @classmethod
    def from_csv(cls, path: str) -> Taxonomy:
        with open(path, newline="", encoding="utf-8") as f:
            reader = csv.DictReader(f)
            missing = [c for c in COLUMNS[:3] if c not in (reader.fieldnames or [])]
            if missing:
                raise ValueError(f"{path}: missing columns {missing}")
            rows = [Species(**{c: (r.get(c) or "").strip() for c in COLUMNS}) for r in reader]
        return cls(rows)

    def find(self, name: str) -> int | None:
        """Index of a species by code, English name or scientific name (spelling-tolerant), or None."""
        key = name.strip().lower()
        if key in self._index:
            return self._index[key]
        return self._index.get(_squash(name))

    def search(self, text: str, limit: int = 10) -> list[int]:
        """Species whose names contain every word typed, best (shortest) names first. For the manual-ID box."""
        words = normalise(text).split()
        if not words:
            return []
        hits = []
        for i, sp in enumerate(self.species):
            hay = normalise(f"{sp.common} {sp.scientific} {sp.code}")
            if all(w in hay for w in words):
                hits.append((not normalise(sp.common).startswith(words[0]), len(sp.common), i))
        return [i for *_k, i in sorted(hits)[:limit]]
