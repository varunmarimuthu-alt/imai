# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
"""When birds are away: per region of 5 by 10 degrees, the months in which a bird seen there in the rest of the
year is hardly ever recorded, from GBIF's counts (GBIF.org occurrence search, facets only).

A month counts as "away" when a species' share of that month's bird records is under a twenty-fifth of its share in
its best month, and at its yearly average it would have been recorded there at least ten times: few records say
nothing. Regions without enough records in every month are left out, so nothing is said about them.

Writes crates/imai-id/src/seasons.csv, a line a region: south edge, west edge, then `key:months` for each bird, the
GBIF species key in base 36 and twelve bits (January is the lowest) in hexadecimal. Run by
.github/workflows/seasons.yml, which has the network; the result is committed.

    python tools/build_seasons.py OUT.csv [CACHE]
"""

import concurrent.futures
import json
import os
import sys
import time
import urllib.error
import urllib.request

API = "https://api.gbif.org/v1/occurrence/search"
UA = {"User-Agent": "Imai season list (github.com/varunmarimuthu-alt/imai)"}
BIRDS = 212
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
    file = os.path.join(cache, query.replace("&", "+").replace(",", "_") + ".json") if cache else None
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


def main() -> None:
    out, cache = sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else None
    if cache:
        os.makedirs(cache, exist_ok=True)
    cells = [(a, o) for a in range(-60, 80, HIGH) for o in range(-180, 180, WIDE)]
    found: dict[tuple[int, int], dict[int, int]] = {}
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        jobs = {pool.submit(region, a, o, cache): (a, o) for a, o in cells}
        for n, job in enumerate(concurrent.futures.as_completed(jobs), 1):
            got = job.result()
            if got is not None:
                found[jobs[job]] = got
            if n % 25 == 0:
                print(f"{n} of {len(cells)} regions looked at, {len(found)} with enough records", flush=True)
    wrong = []
    for cell, name, month, away in KNOWN:
        mask = found.get(cell, {}).get(key_of(name), 0)
        is_away = bool(mask >> (month - 1) & 1)
        print(f"{cell} {name} month {month}: {'away' if is_away else 'there'} ({mask:012b})")
        if is_away != away:
            wrong.append(f"{name} in {cell}, month {month}")
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        f.write("south,west,away\n")
        for (a, o), birds in sorted(found.items()):
            f.write(f"{a},{o},{' '.join(f'{base36(k)}:{m:x}' for k, m in sorted(birds.items()))}\n")
    print(f"{len(found)} regions, {sum(map(len, found.values()))} entries, {os.path.getsize(out)} bytes")
    if wrong:
        raise SystemExit("not as known: " + "; ".join(wrong))


if __name__ == "__main__":
    main()
