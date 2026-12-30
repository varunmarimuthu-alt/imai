# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
"""Field photos of mammals to test naming on: observations on iNaturalist that others have confirmed, from India where
there are any, found through GBIF. Taken in 2026, after the species model was made, so it cannot have learned from
them. Freely licensed (CC0, CC BY, CC BY-NC); looked at by the test in .github/workflows/mammals.yml and thrown away.

    python tools/fetch_mammals.py OUT        writes OUT/mammals/<species>/<GBIF number>.jpg
"""

import concurrent.futures
import json
import os
import sys
import time
import urllib.parse
import urllib.request

API = "https://api.gbif.org/v1/occurrence/search"
UA = {"User-Agent": "Imai mammal test (github.com/varunmarimuthu-alt/imai)"}
INATURALIST = "50c9509d-22c7-4a22-a47d-8c48425ef4a7"
EACH = 6
NAMES = [
    "Panthera tigris", "Panthera pardus", "Panthera leo", "Felis chaus", "Cuon alpinus", "Canis aureus",
    "Vulpes bengalensis", "Canis lupus", "Hyaena hyaena", "Melursus ursinus", "Elephas maximus",
    "Rhinoceros unicornis", "Bos gaurus", "Axis axis", "Rusa unicolor", "Rucervus duvaucelii", "Muntiacus muntjak",
    "Boselaphus tragocamelus", "Antilope cervicapra", "Gazella bennettii", "Nilgiritragus hylocrius", "Sus scrofa",
    "Equus hemionus", "Macaca radiata", "Macaca mulatta", "Macaca silenus", "Semnopithecus entellus",
    "Semnopithecus priam", "Semnopithecus johnii", "Ratufa indica", "Funambulus palmarum", "Funambulus pennantii",
    "Urva edwardsii", "Urva smithii", "Lutrogale perspicillata", "Pteropus medius", "Lepus nigricollis",
    "Equus quagga", "Giraffa camelopardalis", "Acinonyx jubatus", "Crocuta crocuta", "Loxodonta africana",
]


def get(url: str) -> bytes:
    for attempt in range(6):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=120) as r:
                return r.read()
        except OSError:
            if attempt == 5:
                raise
            time.sleep(5 * (attempt + 1))
    raise AssertionError


def photos(name: str) -> list[tuple[int, str]]:
    """One photo of each of up to EACH photographers."""
    out: list[tuple[int, str]] = []
    people: set[str] = set()
    for where in ("&country=IN", ""):
        q = {"scientificName": name, "datasetKey": INATURALIST, "mediaType": "StillImage", "year": "2026",
             "limit": "100"}
        for o in json.loads(get(f"{API}?{urllib.parse.urlencode(q)}{where}"))["results"]:
            who = o.get("recordedBy") or "?"
            media = [m["identifier"] for m in o.get("media", []) if m.get("identifier", "").startswith("https://")]
            if who in people or not media or o.get("species") is None:
                continue
            people.add(who)
            out.append((int(o["key"]), media[0].replace("/original.", "/large.")))
            if len(out) == EACH:
                return out
    return out


def one(name: str, out: str) -> str:
    folder = os.path.join(out, "mammals", name)
    os.makedirs(folder, exist_ok=True)
    n = 0
    for key, url in photos(name):
        try:
            data = get(url)
        except OSError as ex:
            print(f"{name}: {url}: {ex}", flush=True)
            continue
        if data.startswith(b"\xff\xd8"):
            with open(os.path.join(folder, f"{key}.jpg"), "wb") as f:
                f.write(data)
            n += 1
    return f"{name}: {n}"


def main() -> None:
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for line in pool.map(lambda n: one(n, sys.argv[1]), NAMES):
            print(line, flush=True)


if __name__ == "__main__":
    main()
