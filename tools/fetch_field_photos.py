# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
"""Field photos to test naming on: observations on iNaturalist that others have confirmed, from India where there are
any, found through GBIF. Taken in 2026, after the species model was made, so it cannot have learned from them. Freely
licensed (CC0, CC BY, CC BY-NC); looked at by the test in .github/workflows/regions.yml and thrown away. Each photo gets
the place and the date of its observation, as a camera would write them.

    python tools/fetch_field_photos.py OUT        writes OUT/<group>/<species>/<GBIF number>.jpg
"""

import concurrent.futures
import io
import json
import os
import sys
import time
import urllib.parse
import urllib.request

from PIL import Image

API = "https://api.gbif.org/v1/occurrence/search"
UA = {"User-Agent": "Imai field test (github.com/varunmarimuthu-alt/imai)"}
INATURALIST = "50c9509d-22c7-4a22-a47d-8c48425ef4a7"
EACH = {"mammals": 6, "birds": 4}
MAMMALS = [
    "Panthera tigris", "Panthera pardus", "Panthera leo", "Felis chaus", "Cuon alpinus", "Canis aureus",
    "Vulpes bengalensis", "Canis lupus", "Hyaena hyaena", "Melursus ursinus", "Elephas maximus",
    "Rhinoceros unicornis", "Bos gaurus", "Axis axis", "Rusa unicolor", "Rucervus duvaucelii", "Muntiacus muntjak",
    "Boselaphus tragocamelus", "Antilope cervicapra", "Gazella bennettii", "Nilgiritragus hylocrius", "Sus scrofa",
    "Equus hemionus", "Macaca radiata", "Macaca mulatta", "Macaca silenus", "Semnopithecus entellus",
    "Semnopithecus priam", "Semnopithecus johnii", "Ratufa indica", "Funambulus palmarum", "Funambulus pennantii",
    "Urva edwardsii", "Urva smithii", "Lutrogale perspicillata", "Pteropus medius", "Lepus nigricollis",
    "Equus quagga", "Giraffa camelopardalis", "Acinonyx jubatus", "Crocuta crocuta", "Loxodonta africana",
]


BIRDS = [
    "Aquila nipalensis", "Aquila rapax", "Aquila fasciata", "Clanga clanga", "Clanga hastata", "Falco jugger",
    "Falco peregrinus", "Falco tinnunculus", "Falco chicquera", "Falco naumanni", "Circus macrourus",
    "Circus aeruginosus", "Circus pygargus", "Milvus migrans", "Elanus caeruleus", "Accipiter badius",
    "Circaetus gallicus", "Spilornis cheela", "Nisaetus cirrhatus", "Buteo rufinus", "Pernis ptilorhynchus",
    "Haliastur indus", "Athene brama", "Bubo bengalensis", "Asio flammeus", "Phoenicopterus roseus",
    "Phoeniconaias minor", "Grus virgo", "Grus grus", "Pelecanus onocrotalus", "Anas acuta", "Spatula clypeata",
    "Anas crecca", "Tadorna ferruginea", "Mareca penelope", "Himantopus himantopus", "Tringa totanus",
    "Tringa glareola", "Actitis hypoleucos", "Calidris minuta", "Charadrius dubius", "Vanellus indicus",
    "Merops orientalis", "Merops philippinus", "Merops persicus", "Coracias benghalensis", "Alcedo atthis",
    "Halcyon smyrnensis", "Ceryle rudis", "Upupa epops", "Pitta brachyura", "Dicrurus macrocercus",
    "Dicrurus leucophaeus", "Lanius vittatus", "Lanius schach", "Lanius cristatus", "Lanius isabellinus",
    "Pycnonotus cafer", "Pycnonotus jocosus", "Pycnonotus luteolus", "Copsychus saularis", "Copsychus fulicatus",
    "Saxicola maurus", "Saxicola caprata", "Phoenicurus ochruros", "Luscinia svecica", "Oenanthe isabellina",
    "Oenanthe deserti", "Muscicapa dauurica", "Ficedula parva", "Eumyias thalassinus", "Cyornis tickelliae",
    "Leptocoma zeylonica", "Cinnyris asiaticus", "Motacilla alba", "Motacilla cinerea", "Motacilla flava",
    "Anthus rufulus", "Ploceus philippinus", "Lonchura punctulata", "Merops leschenaulti", "Harpactes fasciatus",
    "Dinopium benghalense", "Psilopogon viridis", "Psilopogon haemacephalus", "Eudynamys scolopaceus",
    "Clamator jacobinus", "Pavo cristatus", "Gallus sonneratii", "Francolinus pondicerianus", "Ardeola grayii",
    "Ardea purpurea", "Mycteria leucocephala", "Anastomus oscitans", "Threskiornis melanocephalus",
    "Platalea leucorodia", "Pseudibis papillosa", "Sterna aurantia", "Chlidonias hybrida",
]


def as_from_a_camera(data: bytes, lat: float, lon: float, date: str) -> bytes:
    """The photo with its place and date in its Exif data."""
    img = Image.open(io.BytesIO(data)).convert("RGB")
    exif = Image.Exif()

    def dms(v: float) -> tuple[float, float, float]:
        v = abs(v)
        minutes = (v % 1) * 60
        return (float(int(v)), float(int(minutes)), round((minutes % 1) * 60, 2))

    exif.get_ifd(0x8825).update({1: "S" if lat < 0 else "N", 2: dms(lat), 3: "W" if lon < 0 else "E", 4: dms(lon)})
    exif.get_ifd(0x8769)[0x9003] = date[:10].replace("-", ":") + " 09:00:00"
    out = io.BytesIO()
    img.save(out, "JPEG", quality=92, exif=exif)
    return out.getvalue()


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


def photos(name: str, most: int) -> list[tuple[dict, str]]:
    """One photo of each of up to `most` photographers."""
    out: list[tuple[dict, str]] = []
    people: set[str] = set()
    for where in ("&country=IN", ""):
        q = {"scientificName": name, "datasetKey": INATURALIST, "mediaType": "StillImage", "year": "2026",
             "limit": "100"}
        for o in json.loads(get(f"{API}?{urllib.parse.urlencode(q)}{where}"))["results"]:
            who = o.get("recordedBy") or "?"
            media = [m["identifier"] for m in o.get("media", []) if m.get("identifier", "").startswith("https://")]
            whole = "decimalLatitude" in o and len(o.get("eventDate", "")) >= 10 and o.get("species")
            if who in people or not media or not whole:
                continue
            people.add(who)
            out.append((o, media[0].replace("/original.", "/large.")))
            if len(out) == most:
                return out
    return out


def one(group: str, name: str, out: str) -> str:
    folder = os.path.join(out, group, name)
    os.makedirs(folder, exist_ok=True)
    n = 0
    for o, url in photos(name, EACH[group]):
        try:
            data = as_from_a_camera(get(url), o["decimalLatitude"], o["decimalLongitude"], o["eventDate"])
        except (OSError, ValueError) as ex:
            print(f"{name}: {url}: {ex}", flush=True)
            continue
        with open(os.path.join(folder, f"{o['key']}.jpg"), "wb") as f:
            f.write(data)
        n += 1
    return f"{name}: {n}"


def main() -> None:
    want = [("mammals", n) for n in MAMMALS] + [("birds", n) for n in BIRDS]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for line in pool.map(lambda w: one(*w, sys.argv[1]), want):
            print(line, flush=True)


if __name__ == "__main__":
    main()
