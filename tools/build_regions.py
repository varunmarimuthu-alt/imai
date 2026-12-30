# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
"""What lives where, and when birds are away: per region of 5 by 10 degrees, from GBIF's counts of field observations
(GBIF.org occurrence search, facets only).

regions.csv, a line for each region and group: south edge, west edge, group, all records, then the species recorded
there since 1990 by people or cameras in the field (no museum or zoo specimens, no fossils): the GBIF species key in
base 36, as the step from the one before, and one more letter for how often (0 once, 1 twice, 2 four times...).

seasons.csv, a line for each region: the months a bird seen there in the rest of the year is hardly ever recorded. A
month counts as "away" when a species' share of that month's bird records is under a twenty-fifth of its share in its
best month, and at its yearly average it would have been recorded there at least ten times: few records say nothing.
Each bird is `key:months`, the months as twelve bits (January is the lowest) in hexadecimal. Regions without enough
records in every month are left out.

Run by .github/workflows/regions.yml, which has the network; the results are committed to crates/imai-id/src.

    python tools/build_regions.py OUTFOLDER [CACHE]
"""

import concurrent.futures
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.request

API = "https://api.gbif.org/v1/occurrence/search"
UA = {"User-Agent": "Imai region lists (github.com/varunmarimuthu-alt/imai)"}
BIRDS = 212
# As in the model pack (tools/snapshot_sources.py).
GROUPS = {
    "birds": [BIRDS], "mammals": [359], "reptiles": [11418114, 11493978, 11569602, 11592253],
    "butterflies": [5473, 5481, 6953, 7017, 9417, 1933999], "amphibians": [131],
}
FIELD = "basisOfRecord=HUMAN_OBSERVATION&basisOfRecord=MACHINE_OBSERVATION&basisOfRecord=OBSERVATION"
HIGH, WIDE = 5, 10
LEAST_IN_A_MONTH = 1500
EXPECTED = 10
AWAY = 1 / 25
YEARS = "1990,2026"
DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz"

# What must come out, or the list is not written: (region, GBIF name, month, away?).
KNOWN = [
    ((10, 70), "Anas acuta", 1, False), ((10, 70), "Anas acuta", 7, True),
    ((10, 70), "Pavo cristatus", 1, False), ((10, 70), "Pavo cristatus", 7, False),
    ((10, 70), "Pitta brachyura", 12, False), ((10, 70), "Pitta brachyura", 7, True),
    ((50, -10), "Hirundo rustica", 6, False), ((50, -10), "Hirundo rustica", 1, True),
    ((50, -10), "Erithacus rubecula", 1, False), ((50, -10), "Erithacus rubecula", 7, False),
]


def get(query: str, cache: str | None) -> dict:
    # Short questions by their own name, as before; long ones by their hash.
    name = query.replace("&", "+").replace(",", "_")
    if len(name) > 200:
        name = hashlib.sha256(query.encode()).hexdigest()
    file = os.path.join(cache, name + ".json") if cache else None
    if file and os.path.exists(file):
        with open(file, encoding="utf-8") as f:
            return json.load(f)
    url = f"{API}?{query}"
    for attempt in range(9):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=180) as r:
                raw = r.read().decode()
            answer = json.loads(raw)
            break
        except urllib.error.HTTPError as ex:
            if ex.code in (400, 401, 403, 404) or attempt == 8:
                raise
            time.sleep(10 * (attempt + 1))
        except (OSError, ValueError):
            if attempt == 8:
                raise
            time.sleep(10 * (attempt + 1))
    if file:
        with open(file + ".part", "w", encoding="utf-8") as f:
            f.write(raw)
        os.replace(file + ".part", file)
    return answer


def counts(answer: dict) -> dict[int, int]:
    return {int(c["name"]): int(c["count"]) for f in answer.get("facets", []) for c in f.get("counts", [])}


def where(lat: int, lon: int) -> str:
    return (f"taxonKey={BIRDS}&decimalLatitude={lat},{lat + HIGH}&decimalLongitude={lon},{lon + WIDE}"
            f"&year={YEARS}&occurrenceStatus=PRESENT&hasGeospatialIssue=false&limit=0")


def region(lat: int, lon: int, cache: str | None) -> dict[int, int] | None:
    """Species key to the months it is away. None without enough records."""
    months = counts(get(where(lat, lon) + "&facet=month&facetLimit=12", cache))
    if len(months) < 12 or min(months.values()) < LEAST_IN_A_MONTH:
        return None
    seen: dict[int, list[int]] = {}
    for m in range(1, 13):
        offset = 0
        while True:
            page = counts(get(where(lat, lon) + f"&month={m}&facet=speciesKey&facetLimit=1000&facetOffset={offset}",
                              cache))
            for k, n in page.items():
                seen.setdefault(k, [0] * 12)[m - 1] = n
            if len(page) < 1000:
                break
            offset += 1000
    all_of_them = sum(months.values())
    out = {}
    for k, n in seen.items():
        share = [n[i] / months[i + 1] for i in range(12)]
        usual = sum(n) / all_of_them
        away = sum(1 << i for i in range(12)
                   if share[i] < max(share) * AWAY and usual * months[i + 1] >= EXPECTED)
        if away:
            out[k] = away
    return out


def recorded(lat: int, lon: int, group: str, cache: str | None) -> dict[int, int]:
    """Species key to its records in the field."""
    taxa = "&".join(f"taxonKey={k}" for k in GROUPS[group])
    place = (f"{taxa}&decimalLatitude={lat},{lat + HIGH}&decimalLongitude={lon},{lon + WIDE}&year={YEARS}&{FIELD}"
             "&occurrenceStatus=PRESENT&hasGeospatialIssue=false&limit=0")
    seen: dict[int, int] = {}
    offset = 0
    while True:
        page = counts(get(place + f"&facet=speciesKey&facetLimit=1000&facetOffset={offset}", cache))
        seen.update(page)
        if len(page) < 1000:
            return seen
        offset += 1000


def base36(n: int) -> str:
    s = ""
    while n:
        n, d = divmod(n, 36)
        s = DIGITS[d] + s
    return s or "0"


def key_of(name: str) -> int:
    url = "https://api.gbif.org/v1/species/match?strict=true&name=" + name.replace(" ", "%20")
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60) as r:
        m = json.load(r)
    return int(m.get("acceptedUsageKey") or m["usageKey"])


def species(seen: dict[int, int]) -> str:
    out, last = [], 0
    for k, n in sorted(seen.items()):
        out.append(base36(k - last) + DIGITS[min(n.bit_length() - 1, 35)])
        last = k
    return " ".join(out)


def main() -> None:
    out, cache = sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else None
    os.makedirs(out, exist_ok=True)
    if cache:
        os.makedirs(cache, exist_ok=True)
    cells = [(a, o) for a in range(-60, 80, HIGH) for o in range(-180, 180, WIDE)]
    away: dict[tuple[int, int], dict[int, int]] = {}
    lines: dict[tuple[int, int, str], str] = {}
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        jobs = {pool.submit(region, a, o, cache): (a, o, "") for a, o in cells}
        jobs |= {pool.submit(recorded, a, o, g, cache): (a, o, g) for a, o in cells for g in GROUPS}
        for n, job in enumerate(concurrent.futures.as_completed(jobs), 1):
            a, o, g = jobs[job]
            got = job.result()
            if g and got:
                lines[a, o, g] = f"{a},{o},{g},{sum(got.values())},{species(got)}"
            elif not g and got is not None:
                away[a, o] = got
            if n % 200 == 0:
                print(f"{n} of {len(jobs)} questions answered", flush=True)
    wrong = []
    for cell, name, month, gone in KNOWN:
        mask = away.get(cell, {}).get(key_of(name), 0)
        is_away = bool(mask >> (month - 1) & 1)
        print(f"{cell} {name} month {month}: {'away' if is_away else 'there'} ({mask:012b})")
        if is_away != gone:
            wrong.append(f"{name} in {cell}, month {month}")
    with open(os.path.join(out, "seasons.csv"), "w", encoding="utf-8", newline="\n") as f:
        f.write("south,west,away\n")
        for (a, o), birds in sorted(away.items()):
            f.write(f"{a},{o},{' '.join(f'{base36(k)}:{m:x}' for k, m in sorted(birds.items()))}\n")
    with open(os.path.join(out, "regions.csv"), "w", encoding="utf-8", newline="\n") as f:
        f.write("south,west,group,records,species\n")
        f.writelines(lines[k] + "\n" for k in sorted(lines))
    for name in ("seasons.csv", "regions.csv"):
        print(name, os.path.getsize(os.path.join(out, name)), "bytes")
    print(f"{len(away)} regions with seasons, {len(lines)} lists of species")
    if wrong:
        raise SystemExit("not as known: " + "; ".join(wrong))


if __name__ == "__main__":
    main()
