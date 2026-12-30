# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
"""The world's national parks, sanctuaries and reserves, from GeoNames (CC BY 4.0).

Writes crates/imai-id/src/protected_places.csv: names (separated by |), state, country, latitude,
longitude. National parks come first, then sanctuaries and nature reserves, then the rest, so that
the first of several places of one name is the likeliest. Run by .github/workflows/protected-places.yml,
which has the network; the result is committed.

    python tools/build_protected_places.py OUT.csv [allCountries.zip admin1CodesASCII.txt]
"""

import csv
import io
import re
import sys
import unicodedata
import urllib.request
import zipfile

BASE = "https://download.geonames.org/export/dump/"
# Parks, and reserves for nature, wildlife and forest. City parks are left out by their names.
CODES = {"PRK", "RES", "RESN", "RESW", "RESF", "RESV"}
NATIONAL = re.compile(
    r"\b(national park|nationalpark|nasjonalpark|nationaal park|parc national|parque nacional|parco nazionale|"
    r"parque natural|taman nasional|taman negara|narodn\w+ park|park narodowy|kansallispuisto|milli park\w*|"
    r"tiger reserve|nemzeti park|nacionaln\w+ park)\b", re.I)
NATURE = re.compile(
    r"\b(sanctuar\w+|santuario|wildlife|game (reserve|park|management)|nature|natural|refuge|conservanc\w+|"
    r"conservation|biosphere|birds?|ramsar|reserva\w*|r[ée]serve|riserva|naturschutzgebiet|naturreservat|"
    r"natuurreservaat|zapovednik|zakaznik|suaka|cagar|marine|wetlands?|wilderness|faun\w+|biological)\b", re.I)
MORE = re.compile(r"\b(reserve[ds]?|forest|state park|provincial park|regional park|country park)\b", re.I)
MOST_NAMES = 5


def fetch(name: str) -> bytes:
    with urllib.request.urlopen(BASE + name, timeout=600) as r:
        return r.read()


def plain(text: str) -> str:
    return "".join(c for c in unicodedata.normalize("NFKD", text) if not unicodedata.combining(c)).lower().strip()


def is_latin(text: str) -> bool:
    return all(ord(c) < 0x250 or c in "\u2019\u02bb\u2018" for c in text)


def rank(code: str, names: list[str]) -> int | None:
    """0 the best known; None if it is no such place."""
    text = " | ".join(names)
    if NATIONAL.search(text):
        return 0
    if code in {"RESN", "RESW"} or NATURE.search(text):
        return 1
    # Forest reserves are many and small: only those that say so by name.
    return 2 if code in {"RESF", "PRK", "RES"} and MORE.search(text) else None


def rows(dump: io.TextIOBase, admin1: dict[str, str]):
    for line in dump:
        p = line.rstrip("\n").split("\t")
        if len(p) < 15 or p[6] != "L" or p[7] not in CODES or not p[8]:
            continue
        names = [p[1]]
        for a in [p[2], *p[3].split(",")]:
            a = a.strip()
            if a and "|" not in a and is_latin(a) and len(a) > 3 and plain(a) not in {plain(n) for n in names}:
                names.append(a)
        r = rank(p[7], names)
        if r is not None:
            yield r, names[:MOST_NAMES], admin1.get(f"{p[8]}.{p[10]}", ""), p[8], float(p[4]), float(p[5])


def main() -> None:
    out = sys.argv[1]
    if len(sys.argv) > 3:
        everything, states = open(sys.argv[2], "rb").read(), open(sys.argv[3], "rb").read()
    else:
        everything, states = fetch("allCountries.zip"), fetch("admin1CodesASCII.txt")
    admin1 = {}
    for line in states.decode("utf-8").splitlines():
        p = line.split("\t")
        if len(p) >= 3:
            admin1[p[0]] = p[2]
    with zipfile.ZipFile(io.BytesIO(everything)) as z, z.open("allCountries.txt") as f:
        found = sorted(rows(io.TextIOWrapper(f, encoding="utf-8"), admin1), key=lambda r: (r[0], r[3], plain(r[1][0])))
    seen, kept, count = set(), [], [0, 0, 0]
    for r, names, state, country, lat, lon in found:
        key = (plain(names[0]), country, state)
        if key in seen:
            continue
        seen.add(key)
        count[r] += 1
        kept.append(["|".join(names), state, country, f"{lat:.2f}", f"{lon:.2f}"])
    with open(out, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["names", "admin1", "country", "lat", "lon"])
        w.writerows(kept)
    print(f"{len(kept)} places: {count[0]} national parks, {count[1]} sanctuaries and nature reserves, {count[2]} more")


if __name__ == "__main__":
    main()
