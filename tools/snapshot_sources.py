# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Snapshot every outside source the model pack is built from. Runs in CI (models.yml, task "snapshot").

This is the only pack tool that talks to Zenodo, Hugging Face, GBIF, GeoNames or Wikimedia. It writes one
flat folder of files plus sources.json (each file's SHA-256, size, origin and licence), which is published
as a release of Imai's own. tools/build_model_pack.py then builds from that folder alone, with the network
closed, so an outage elsewhere can delay a refresh of the sources but never break a pack build.

It resumes: finished files are kept, and every GBIF answer is kept in --cache, so a run stopped by an outage
carries on where it stopped. Species counts and country lists are checked here, before anything slow is built.

A snapshot can also hold only what changed (--only detector,birdlist): tools/sources.lock.json then names
both snapshots, and tools/get_sources.py puts them together.

Birds come from AviList (CC BY 4.0), which carries eBird's English names and species codes, so folders named
the eBird way are still understood. The detector is MegaDetector v5a, exported by tools/export_detector.py.
"""
from __future__ import annotations

import argparse
import csv
import gzip
import hashlib
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
UA = {"User-Agent": "Imai source snapshot (github.com/varunmarimuthu-alt/imai)"}

ZENODO_RECORD = "24790698"          # SPARROW model zoo v0.34.0
ZOO = {"encoder.zip": "general__encoder__bioclip-2.zip"}
DETECTOR = "detector-mdv5a.onnx"
HF_MODEL = "imageomics/bioclip-2"
HF_FILES = ("open_clip_config.json", "open_clip_model.safetensors", "tokenizer.json", "tokenizer_config.json",
            "special_tokens_map.json", "vocab.json", "merges.txt")
GBIF = "https://api.gbif.org/v1"
GBIF_BACKBONE = "d7dddbf4-2cf0-4f39-9b2a-bb099caae36c"
GEONAMES = "https://download.geonames.org/export/dump/"
GEONAMES_FILES = ("cities1000.zip", "admin1CodesASCII.txt", "countryInfo.txt")
# avilist.org refuses automated downloads, so the copy in CRAN's avilistr package is used, at a fixed commit.
AVILIST = {"url": "https://raw.githubusercontent.com/cran/avilistr/32871967572ce6059164ce7d0613b33bd5a11e6e/data/avilist_2025.rda",
           "sha256": "4b8287a7cc727b3dfdfaaccd6968dd4648bba4ba4196cb409d0a562bcef616a1", "version": "v2025"}
BIRDS = "avilist-birds.csv"
BIRD_FIELDS = ["code", "common", "scientific", "order", "family", "aliases"]
# Files of earlier snapshots that a newer one replaces.
REPLACED: dict[str, list[str]] = {"detector": ["detector.zip"], "birdlist": ["birds-species.csv"], "names": []}

# Groups other than birds. "taxa": resolved to GBIF keys here (the backbone has no class Reptilia, so reptiles
# are its turtles, crocodiles, lizards and snakes). "species" and "country" are the ranges that must hold.
GROUPS = {
    "mammals": {"taxa": [("Mammalia", "CLASS")], "species": (5000, 9000), "country": ("IN", 200, 700)},
    "reptiles": {"taxa": [("Squamata", "ORDER"), ("Testudines", "ORDER"), ("Crocodylia", "ORDER"),
                          ("Rhynchocephalia", "ORDER"), ("Sphenodontia", "ORDER")],
                 "species": (9000, 14000), "country": ("IN", 250, 1000)},
    "butterflies": {"taxa": [(f, "FAMILY") for f in ("Papilionidae", "Hesperiidae", "Pieridae", "Lycaenidae",
                                                     "Riodinidae", "Nymphalidae", "Hedylidae")],
                    "species": (14000, 25000), "country": ("IN", 500, 2000)},
    "amphibians": {"taxa": [("Amphibia", "CLASS")], "species": (7000, 10000), "country": ("IN", 150, 600)},
}
SPECIES_FIELDS = ["key", "common", "scientific", "order", "family", "class", "phylum", "kingdom"]
WAITS = [10, 20, 40, 60, 120, 180, 300, 300, 600, 600]          # about 37 minutes in all


def log(*a: object) -> None:
    print(time.strftime("%H:%M:%S"), *a, flush=True)


def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def retrying(what: str, call):
    """`call()`, retried through an outage. A definite "no" (400, 401, 403, 404) is not retried."""
    for attempt, wait in enumerate([*WAITS, None]):
        try:
            return call()
        except Exception as ex:  # noqa: BLE001 - any network trouble: wait, then give up loudly
            if wait is None or (isinstance(ex, urllib.error.HTTPError) and ex.code in (400, 401, 403, 404)):
                raise
            log(f"retry {attempt + 1} in {wait} s: {what[:100]}: {ex}")
            time.sleep(wait)
    raise AssertionError


def fetch(url: str, timeout: int = 120) -> bytes:
    def once() -> bytes:
        with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=timeout) as r:  # noqa: S310
            return r.read()
    return retrying(url, once)


def download(url: str, dest: str, algo: str | None = None, want: str | None = None) -> None:
    """Stream a file to `dest` through a temporary name, checked before it counts as there."""
    def once() -> None:
        h = hashlib.new(algo or "sha256")
        tmp = dest + ".part"
        with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=300) as r, \
                open(tmp, "wb") as f:  # noqa: S310
            size = r.headers.get("Content-Length")
            n = 0
            for b in iter(lambda: r.read(1 << 20), b""):
                h.update(b)
                f.write(b)
                n += len(b)
        if size and int(size) != n:
            raise OSError(f"cut off at {n} of {size} bytes")
        if want and h.hexdigest() != want:
            raise OSError(f"{algo} mismatch: {h.hexdigest()} instead of {want}")
        os.replace(tmp, dest)
    log("downloading", url)
    retrying(url, once)


def write_text(path: str, text: str) -> None:
    with open(path + ".part", "w", encoding="utf-8", newline="") as f:
        f.write(text)
    os.replace(path + ".part", path)


class Gbif:
    """GBIF answers, each kept on disk by its address, so a rerun asks only for what is missing."""

    def __init__(self, cache: str) -> None:
        self.cache = cache
        os.makedirs(cache, exist_ok=True)
        self.asked = self.kept = 0
        self.unknown: set[str] = set()

    def get(self, path: str) -> dict:
        file = os.path.join(self.cache, hashlib.sha256(path.encode()).hexdigest() + ".json.gz")
        if os.path.exists(file):
            self.kept += 1
            with gzip.open(file, "rb") as f:
                return json.loads(f.read())
        raw = fetch(GBIF + path)
        answer = json.loads(raw)
        with gzip.open(file + ".part", "wb", compresslevel=6) as f:
            f.write(raw)
        os.replace(file + ".part", file)
        self.asked += 1
        time.sleep(0.1)
        return answer

    def key(self, name: str, rank: str) -> int | None:
        for q in (f"&rank={rank}", ""):
            m = self.get(f"/species/match?name={urllib.parse.quote(name)}{q}&kingdom=Animalia&strict=true")
            if m.get("matchType") == "EXACT" and "usageKey" in m:
                return int(m.get("acceptedUsageKey") or m["usageKey"])
        return None

    def species_pages(self, key: int, accepted_only: bool):
        status = "&status=ACCEPTED" if accepted_only else ""
        offset = 0
        while True:
            page = self.get(f"/species/search?datasetKey={GBIF_BACKBONE}&highertaxonKey={key}&rank=SPECIES"
                            f"{status}&limit=1000&offset={offset}")
            yield from page.get("results", [])
            offset += 1000
            if page.get("endOfRecords", True):
                return
            if offset >= 100000:
                raise SystemExit(f"GBIF taxon {key} has more species than its search can page through")

    def countries(self, keys: list[int], codes: list[str]) -> dict[str, list[int]]:
        """Per country, the GBIF species keys with at least two records there."""
        taxa = "".join(f"&taxonKey={k}" for k in keys)
        out: dict[str, list[int]] = {}
        for iso in codes:
            if iso in self.unknown:
                continue
            found: set[int] = set()
            offset = 0
            while True:                       # GBIF caps one facet page (about 1,000), so page through
                try:
                    res = self.get(f"/occurrence/search?country={iso}{taxa}&facet=speciesKey&facetLimit=1000"
                                   f"&facetOffset={offset}&limit=0&occurrenceStatus=PRESENT&hasGeospatialIssue=false")
                except urllib.error.HTTPError as ex:
                    # GeoNames still lists abolished countries (AN, CS), which GBIF refuses with a 400. A few
                    # are fine; many would mean the query itself is wrong. Anything else is an outage.
                    if ex.code != 400 or len(self.unknown) >= 5:
                        raise
                    self.unknown.add(iso)
                    log(f"GBIF does not know country {iso}: {ex}")
                    break
                counts = [c for f in res.get("facets", []) for c in f.get("counts", [])]
                found.update(int(c["name"]) for c in counts if int(c["count"]) >= 2)
                if len(counts) < 1000 or offset >= 30000:
                    break
                offset += 1000
            if found:
                out[iso] = sorted(found)
        return out


SMALL_WORDS = {"of", "the", "and", "de", "la", "del", "du", "von", "van", "in", "on"}


def english_names(r: dict) -> list[str]:
    """A species' English names in GBIF, best first. GBIF gathers them from many lists, so one entry may hold several
    names, or a scientific word ("diluta" for the Bonnet Macaque). The name most lists agree on comes first; of
    equals, one of several words, then the one GBIF lists first."""
    latin = {w.lower() for w in (r.get("canonicalName") or "").split()}
    votes: dict[str, int] = {}
    spelt: dict[str, list[str]] = {}
    for v in r.get("vernacularNames") or []:
        if (v.get("language") or "").lower() not in ("eng", "en"):
            continue
        for part in re.split(r"[,;/|]| or ", re.sub(r"\([^)]*\)|\[[^]]*\]", " ", v.get("vernacularName") or "")):
            name = " ".join(part.strip(" .'\"").split())
            words = name.lower().split()
            if not 3 <= len(name) <= 60 or any(c.isdigit() for c in name) or set(words) <= latin:
                continue
            k = plain(name)
            votes[k] = votes.get(k, 0) + 1
            spelt.setdefault(k, []).append(name)

    def tidy(names: list[str]) -> str:
        """The commonest spelling, preferably one with capitals, as a title."""
        good = [n for n in names if n[0].isupper() and not n.isupper()] or [n.lower() for n in names]
        return " ".join(w if i and w in SMALL_WORDS else w[:1].upper() + w[1:]
                        for i, w in enumerate(max(good, key=good.count).split()))
    order = list(votes)
    # A lone word in small letters that only one list has is more often a subspecies than a name.
    order = [k for k in order if votes[k] > 1 or any(not n.islower() or " " in n for n in spelt[k])]
    order.sort(key=lambda k: (-votes[k], " " not in spelt[k][0]))
    return [tidy(spelt[k]) for k in order]


def english_name(r: dict) -> str:
    return next(iter(english_names(r)), "")


def snapshot_names(out: str, gbif: Gbif) -> None:
    """Every English name of the groups' species, apart from the species lists so they can be improved alone."""
    for group, g in GROUPS.items():
        dest = os.path.join(out, f"gbif-{group}-english.csv")
        if os.path.exists(dest):
            continue
        rows: dict[int, list[str]] = {}
        for k in sorted({k for n, rank in g["taxa"] if (k := gbif.key(n, rank)) is not None}):
            for r in gbif.species_pages(k, accepted_only=True):
                names = english_names(r)
                if names:
                    rows.setdefault(int(r.get("nubKey") or r["key"]), names)
        log(f"{group}: {len(rows)} species with English names")
        if len(rows) < 1000:
            raise SystemExit(f"{group}: too few English names")
        with open(dest + ".part", "w", newline="", encoding="utf-8") as f:
            w = csv.writer(f, lineterminator="\n")
            w.writerow(["key", "common", "aliases"])
            w.writerows([k, n[0], ";".join(n[1:9])] for k, n in sorted(rows.items()))
        os.replace(dest + ".part", dest)


def snapshot_zoo(out: str) -> None:
    if all(os.path.exists(os.path.join(out, n)) for n in ZOO):
        return
    record = json.loads(fetch(f"https://zenodo.org/api/records/{ZENODO_RECORD}"))
    for name, zoo_name in ZOO.items():
        dest = os.path.join(out, name)
        if os.path.exists(dest):
            continue
        entry = next((f for f in record["files"] if f["key"] == zoo_name), None)
        if entry is None:
            raise SystemExit(f"{zoo_name} not found in Zenodo record {ZENODO_RECORD}")
        algo, want = entry["checksum"].split(":", 1)
        download(f"https://zenodo.org/records/{ZENODO_RECORD}/files/{zoo_name}?download=1", dest, algo, want)


def snapshot_text_model(out: str) -> None:
    rev_file = os.path.join(out, "bioclip2-revision.txt")
    names = {f: os.path.join(out, f"bioclip2-{f}") for f in HF_FILES}
    if os.path.exists(rev_file) and all(os.path.exists(p) for p in names.values()):
        return
    meta = json.loads(fetch(f"https://huggingface.co/api/models/{HF_MODEL}?blobs=true"))
    blobs = {s["rfilename"]: s for s in meta["siblings"]}
    for f, dest in names.items():
        if f not in blobs:
            raise SystemExit(f"{HF_MODEL} no longer has {f}")
        if not os.path.exists(dest):
            want = (blobs[f].get("lfs") or {}).get("sha256")
            download(f"https://huggingface.co/{HF_MODEL}/resolve/{meta['sha']}/{f}", dest,
                     "sha256" if want else None, want)
    write_text(rev_file, meta["sha"] + "\n")


def snapshot_geonames(out: str) -> list[str]:
    for f in GEONAMES_FILES:
        dest = os.path.join(out, f"geonames-{f}")
        if not os.path.exists(dest):
            download(GEONAMES + f, dest)
    with zipfile.ZipFile(os.path.join(out, "geonames-cities1000.zip")) as z:
        if z.testzip() is not None:
            raise SystemExit("cities1000.zip is damaged")
    with open(os.path.join(out, "geonames-countryInfo.txt"), encoding="utf-8") as f:
        codes = [line.split("\t")[0] for line in f if line.strip() and not line.startswith("#")]
    codes = sorted({c for c in codes if len(c) == 2})
    if len(codes) < 200:
        raise SystemExit(f"only {len(codes)} country codes")
    return codes


def snapshot_birds(out: str, gbif: Gbif, codes: list[str]) -> None:
    names = os.path.join(out, "gbif-birds-names.csv")
    if not os.path.exists(names):
        accepted: dict[str, int] = {}
        synonyms: dict[str, int] = {}
        for r in gbif.species_pages(212, accepted_only=False):
            name = (r.get("canonicalName") or "").strip()
            if not name:
                continue
            if r.get("taxonomicStatus") == "ACCEPTED":
                accepted.setdefault(name, int(r.get("nubKey") or r["key"]))
            elif r.get("acceptedKey"):
                synonyms.setdefault(name, int(r["acceptedKey"]))
        log(f"birds: {len(accepted)} accepted names, {len(synonyms)} synonyms")
        if len(accepted) < 9000:
            raise SystemExit("too few GBIF bird names; the backbone query has changed")
        rows = [f"{n},{k},accepted" for n, k in sorted(accepted.items())]
        rows += [f"{n},{k},synonym" for n, k in sorted(synonyms.items()) if n not in accepted]
        write_text(names, "name,key,status\n" + "\n".join(rows) + "\n")
    lists = os.path.join(out, "gbif-birds-countries.json")
    if not os.path.exists(lists):
        got = gbif.countries([212], codes)
        size = {c: len(got.get(c, [])) for c in ("IN", "LK", "GB", "US", "CO")}
        log(f"birds: {len(got)} countries; {size}")
        # A cap near 1,000 would mean paging failed (India has about 1,350 species, Colombia about 1,950).
        if len(got) < 200 or size["IN"] < 1100 or size["CO"] < 1500 or size["GB"] < 300:
            raise SystemExit("bird country lists look wrong")
        write_text(lists, json.dumps(got, separators=(",", ":")))


def plain(name: str) -> str:
    return "".join(c for c in name.lower() if c.isalnum())


def avilist_rows(sheet) -> list[dict[str, str]]:
    """AviList's living species from its rows (the first that names the columns, then the list). The English name is eBird's, or AviList's own; the others are kept as aliases, so a folder named
    either way is understood. The code is eBird's species code, or one made from the scientific name."""
    rows = iter(sheet)
    head: dict[str, int] = {}
    for r in rows:
        cells = [str(c or "").strip() for c in r]
        if "Taxon_rank" in cells and "Scientific_name" in cells:
            head = {c: i for i, c in enumerate(cells) if c}
            break
    if not head:
        raise SystemExit("AviList: no row names the columns")

    def column(prefix: str) -> int:
        """Some columns carry the version they follow (English_name_Clements_v2024)."""
        found = [i for c, i in head.items() if c == prefix or c.startswith(prefix + "_v")]
        if len(found) != 1:
            raise SystemExit(f"AviList: {len(found)} columns named {prefix}")
        return found[0]
    at = {k: column(c) for k, c in {
        "rank": "Taxon_rank", "order": "Order", "family": "Family", "scientific": "Scientific_name",
        "avilist": "English_name_AviList", "clements": "English_name_Clements", "birdlife": "English_name_BirdLife",
        "extinct": "Extinct_or_possibly_extinct", "code": "Species_code_Cornell_Lab"}.items()}
    out = []
    for r in rows:
        v = {k: " ".join(str(r[i] if i < len(r) and r[i] is not None else "").split()) for k, i in at.items()}
        if v["rank"].lower() != "species" or v["extinct"].lower() == "extinct":
            continue
        common = v["clements"] or v["avilist"] or v["birdlife"] or v["scientific"]
        aliases, seen = [], {plain(common)}
        for a in (v["avilist"], v["birdlife"]):
            if a and plain(a) not in seen:                 # "Bush Lark" and "Bushlark" are one name to Imai
                seen.add(plain(a))
                aliases.append(a)
        out.append({"code": v["code"] or "avl-" + v["scientific"].lower().replace(" ", "-"), "common": common,
                    "scientific": v["scientific"], "order": v["order"], "family": v["family"],
                    "aliases": ";".join(aliases)})
    codes = {r["code"] for r in out}
    if not 10500 <= len(out) <= 12000 or len(codes) != len(out) or not all(r["scientific"] and r["family"] for r in out):
        raise SystemExit(f"AviList looks wrong: {len(out)} living species, {len(codes)} codes")
    return out


def snapshot_birdlist(out: str, work: str) -> None:
    dest = os.path.join(out, BIRDS)
    if os.path.exists(dest):
        return
    import pyreadr
    data = os.path.join(work, "avilist.rda")
    if not os.path.exists(data):
        download(AVILIST["url"], data, "sha256", AVILIST["sha256"])
    (table,) = pyreadr.read_r(data).values()
    listed = ([None if v != v else v for v in r] for r in table.itertuples(index=False))      # NaN is an empty cell
    rows = avilist_rows([list(table.columns), *listed])
    log(f"AviList {AVILIST['version']}: {len(rows)} living species, "
        f"{sum(r['code'].startswith('avl-') for r in rows)} without an eBird code, e.g. {rows[100]}")
    with open(dest + ".part", "w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=BIRD_FIELDS, lineterminator="\n")
        w.writeheader()
        w.writerows(rows)
    os.replace(dest + ".part", dest)


def snapshot_detector(out: str, work: str) -> None:
    """MegaDetector v5a as ONNX: the released checkpoint and YOLOv5's own code, both pinned."""
    dest = os.path.join(out, DETECTOR)
    if os.path.exists(dest):
        return
    import export_detector as ed
    checkpoint = os.path.join(work, "md_v5a.0.0.pt")
    if not os.path.exists(checkpoint):
        download(ed.CHECKPOINT_URL, checkpoint, "sha256", ed.CHECKPOINT_SHA256)
    code = os.path.join(work, "yolov5")
    if not os.path.isdir(code):
        subprocess.run(["git", "init", "-q", code + ".part"], check=True)
        retrying("yolov5", lambda: subprocess.run(["git", "-C", code + ".part", "fetch", "-q", "--depth", "1",
                                                   ed.YOLOV5_URL, ed.YOLOV5_COMMIT], check=True))
        subprocess.run(["git", "-C", code + ".part", "checkout", "-q", "FETCH_HEAD"], check=True)
        os.replace(code + ".part", code)
    subprocess.run([sys.executable, os.path.join(HERE, "export_detector.py"), "--checkpoint", checkpoint,
                    "--yolov5", code, "--out", dest], check=True)


def snapshot_group(group: str, out: str, gbif: Gbif, codes: list[str]) -> list[int]:
    g = GROUPS[group]
    keys = {n: gbif.key(n, rank) for n, rank in g["taxa"]}
    log(group, "GBIF keys", keys)
    found = sorted({k for k in keys.values() if k is not None})
    if not found:
        raise SystemExit(f"{group}: GBIF has none of {list(keys)}")
    species = os.path.join(out, f"gbif-{group}-species.csv")
    if not os.path.exists(species):
        seen: set[int] = set()
        rows: list[dict[str, object]] = []
        extinct = 0
        for k in found:
            for r in gbif.species_pages(k, accepted_only=True):
                key = int(r.get("nubKey") or r["key"])
                name = (r.get("canonicalName") or "").strip()
                if not name or key in seen or r.get("taxonomicStatus") != "ACCEPTED":
                    continue
                if r.get("extinct") is True:
                    extinct += 1
                    continue
                seen.add(key)
                rows.append({"key": key, "common": english_name(r) or name, "scientific": name,
                             **{f: (r.get(f) or "").strip() for f in ("order", "family", "class", "phylum")},
                             "kingdom": (r.get("kingdom") or "Animalia").strip()})
        named = sum(r["common"] != r["scientific"] for r in rows)
        log(f"{group}: {len(rows)} species, {named} with English names, {extinct} extinct left out")
        lo, hi = g["species"]
        if not lo <= len(rows) <= hi:
            raise SystemExit(f"{group}: {len(rows)} species, outside the expected {lo}-{hi}")
        with open(species + ".part", "w", newline="", encoding="utf-8") as f:
            w = csv.DictWriter(f, fieldnames=SPECIES_FIELDS, lineterminator="\n")
            w.writeheader()
            w.writerows(rows)
        os.replace(species + ".part", species)
    lists = os.path.join(out, f"gbif-{group}-countries.json")
    if not os.path.exists(lists):
        with open(species, newline="", encoding="utf-8") as f:
            known = {int(r["key"]) for r in csv.DictReader(f)}
        got = {c: [k for k in ks if k in known] for c, ks in gbif.countries(found, codes).items()}
        got = {c: ks for c, ks in got.items() if ks}
        iso, lo, hi = g["country"]
        log(f"{group}: {len(got)} countries; " + ", ".join(f"{c} {len(got.get(c, []))}" for c in ("IN", "LK", "GB", "US")))
        if not lo <= len(got.get(iso, [])) <= hi:
            raise SystemExit(f"{group}: {iso} lists {len(got.get(iso, []))} species, outside the expected {lo}-{hi}")
        write_text(lists, json.dumps(got, separators=(",", ":")))
    return found


def snapshot_photos(out: str, work: str, name: str, *args: str) -> None:
    """One zip of test photos: testphotos.zip (one per group, and the parity photos) or testphotos-extra.zip."""
    dest = os.path.join(out, name)
    if os.path.exists(dest):
        return
    folder = os.path.join(work, name.removesuffix(".zip"))
    subprocess.run([sys.executable, os.path.join(HERE, "fetch_test_photos.py"), "--out", folder, *args], check=True)
    with zipfile.ZipFile(dest + ".part", "w", zipfile.ZIP_STORED) as z:
        for r, _d, fs in sorted(os.walk(folder)):
            for f in sorted(fs):
                p = os.path.join(r, f)
                z.write(p, os.path.relpath(p, folder).replace(os.sep, "/"))
    os.replace(dest + ".part", dest)


def origin(name: str) -> tuple[str, str]:
    """(where a file came from, its licence)."""
    if name in ZOO:
        return f"Zenodo record {ZENODO_RECORD}, {ZOO[name]}", "MIT (Imageomics Institute)"
    if name == DETECTOR:
        return "MegaDetector v5a, md_v5a.0.0.pt from github.com/agentmorris/MegaDetector, exported to ONNX by " \
            "tools/export_detector.py", "MIT (Microsoft and the MegaDetector project)"
    if name == BIRDS:
        return f"AviList {AVILIST['version']}, {AVILIST['url']}: living species, selected columns", \
            "CC-BY-4.0 (AviList Core Team, AviList: The Global Avian Checklist, avilist.org)"
    if name.startswith("bioclip2-"):
        return f"Hugging Face {HF_MODEL}", "MIT (Imageomics Institute)"
    if name.startswith("geonames-"):
        return GEONAMES + name.removeprefix("geonames-"), "CC-BY-4.0 (GeoNames)"
    if name.endswith("-countries.json"):
        return "GBIF occurrence search, species with two or more records per country", \
            "Species per country, compiled from GBIF.org occurrence records; no records are included"
    if name.startswith("gbif-"):
        return f"GBIF Backbone Taxonomy ({GBIF_BACKBONE})", "CC-BY-4.0 (GBIF Secretariat, doi:10.15468/39omei)"
    if name.startswith("testphotos"):
        return "Wikimedia Commons", "Per photo: author, licence and page are in photos.json inside"
    raise SystemExit(f"no origin recorded for {name}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--cache", required=True, help="GBIF answers and scratch files, kept between runs")
    ap.add_argument("--tag", required=True, help="the release this snapshot is published as")
    ap.add_argument("--only", default="", help="only these (detector, birdlist, names), to go with an earlier snapshot")
    args = ap.parse_args()
    only = [x for x in args.only.split(",") if x]
    if any(x not in REPLACED for x in only):
        raise SystemExit(f"--only knows {list(REPLACED)}")
    os.makedirs(args.out, exist_ok=True)
    os.makedirs(args.cache, exist_ok=True)
    gbif = Gbif(os.path.join(args.cache, "gbif"))

    failed: list[str] = []
    result: dict[str, object] = {}

    def step(name: str, call) -> None:
        """One source at a time: a source that is down does not stop the others being saved."""
        try:
            result[name] = call()
            log("done:", name)
        except (Exception, SystemExit) as ex:  # noqa: BLE001 - reported together at the end
            log(f"FAILED: {name}: {ex!r}")
            failed.append(name)

    if "detector" in only or not only:
        step("detector", lambda: snapshot_detector(args.out, args.cache))
    if "birdlist" in only or not only:
        step("birdlist", lambda: snapshot_birdlist(args.out, args.cache))
    if "names" in only or not only:
        step("names", lambda: snapshot_names(args.out, gbif))
    if not only:
        step("geonames", lambda: snapshot_geonames(args.out))
        step("models", lambda: snapshot_zoo(args.out))
        step("text model", lambda: snapshot_text_model(args.out))
        codes = result.get("geonames")
        if codes:
            for group in GROUPS:
                step(group, lambda group=group: snapshot_group(group, args.out, gbif, codes))
            step("birds", lambda: snapshot_birds(args.out, gbif, codes))
        step("photos", lambda: snapshot_photos(args.out, args.cache, "testphotos.zip"))
        # Extra photos only help tune the router; without them the snapshot is still complete.
        step("more photos", lambda: snapshot_photos(args.out, args.cache, "testphotos-extra.zip", "--extra"))
        log(f"GBIF: {gbif.asked} answers fetched, {gbif.kept} already kept")
    if failed == ["more photos"]:
        log("going on without the extra photos")
        failed.clear()
    if failed:
        raise SystemExit(f"not finished: {', '.join(failed)}. What was fetched is kept; run again to carry on.")

    names = sorted(n for n in os.listdir(args.out) if n != "sources.json" and not n.endswith(".part"))
    index = {
        "format": 1, "tag": args.tag, "made": time.strftime("%Y-%m-%d"),
        **({"replaces": sorted(n for x in only for n in REPLACED[x])} if only else
           {"taxon_keys": {"birds": [212], **{g: result[g] for g in GROUPS}}}),
        "files": {n: {"sha256": sha256(os.path.join(args.out, n)), "bytes": os.path.getsize(os.path.join(args.out, n)),
                      "source": origin(n)[0], "licence": origin(n)[1]} for n in names},
    }
    for n, e in index["files"].items():
        if e["bytes"] >= 2 << 30:
            raise SystemExit(f"{n} is too large for a GitHub release")
    write_text(os.path.join(args.out, "sources.json"), json.dumps(index, indent=1) + "\n")
    log(f"snapshot ready: {len(names)} files, {sum(e['bytes'] for e in index['files'].values()) / 1e6:.0f} MB; "
        f"sources.json sha256 {sha256(os.path.join(args.out, 'sources.json'))}")


if __name__ == "__main__":
    main()
