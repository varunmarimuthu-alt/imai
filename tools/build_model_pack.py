# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Build Imai's wildlife-ID model pack (pack v3). Runs in CI (.github/workflows/models.yml), not on users' machines.

Inputs (all downloaded, all permissively licensed):
  * MegaDetector V6 MIT YOLOv9-compact (MIT, Microsoft AI for Good Lab), ONNX, from the SPARROW model zoo on Zenodo
  * BioCLIP 2 image encoder (MIT, Imageomics Institute), ONNX, from the same zoo
  * BioCLIP 2 text encoder via open_clip (hf-hub:imageomics/bioclip-2), used here only to embed names
  * birds: the eBird taxonomy (species rows only), from the eBird API
  * mammals, reptiles, butterflies (Papilionoidea), amphibians: accepted species of the GBIF Backbone Taxonomy
    (CC BY 4.0), with English names from GBIF where they exist, else the scientific name
  * country lists from GBIF occurrence data; towns from GeoNames (CC BY 4.0)

Pack v3 keeps format 1's top-level sections (the bird pack, so Imai 1.x still reads it) and adds
"pack_format": 3 and "packs": a shared part (detector, image encoder, gazetteer), a router (class prompts
and insect orders) and one pack per group, each with its own species list, text embeddings (float16),
country lists, source, licence, species count and build date. Every step checks its own result; the build
fails rather than ship a pack that does not agree with the originals or whose counts look wrong.
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import io
import json
import os
import sys
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
import zipfile

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "legacy"))  # the 1.x app (imai.birdid) lives in legacy/

ZENODO_RECORD = "24790698"          # SPARROW model zoo v0.34.0 (microsoft/SPARROW-Engine scripts/catalog.toml)
DETECTOR_ZIP = "camera_trap__detector__MDV6-mit-yolov9-c.zip"
ENCODER_ZIP = "general__encoder__bioclip-2.zip"
EBIRD_TAXONOMY = "https://api.ebird.org/v2/ref/taxonomy/ebird?fmt=csv&cat=species"
PROMPT = "a photo of Animalia Chordata Aves {order} {family} {scientific} with common name {common}."

# Test photos: tools/test_photos.json, fetched (and their licences checked) by tools/fetch_test_photos.py.

# Groups other than birds, from the GBIF backbone. "taxa": names resolved to GBIF keys at build time (several
# for reptiles, whose classes the backbone splits, and the seven butterfly families of Papilionoidea).
# "species": the expected range of accepted species; "country": a known country's list must fall in range.
GROUPS = {
    "mammals": {"taxa": [("Mammalia", "CLASS")], "species": (5000, 9000), "country": ("IN", 200, 700),
                "enabled": True},
    "reptiles": {"taxa": [("Squamata", "ORDER"), ("Testudines", "ORDER"), ("Crocodylia", "ORDER"),
                          ("Rhynchocephalia", "ORDER"), ("Reptilia", "CLASS")],
                 "species": (9000, 14000), "country": ("IN", 250, 1000), "enabled": True},
    "butterflies": {"taxa": [(f, "FAMILY") for f in ("Papilionidae", "Hesperiidae", "Pieridae", "Lycaenidae",
                                                       "Riodinidae", "Nymphalidae", "Hedylidae")],
                    "species": (14000, 25000), "country": ("IN", 500, 2000), "enabled": True},
    "amphibians": {"taxa": [("Amphibia", "CLASS")], "species": (7000, 10000), "country": ("IN", 150, 600),
                   "enabled": False},
}

# The router: class-level prompts, each label's embedding the mean of its prompts.
ROUTER = [
    ("bird", ["a photo of Animalia Chordata Aves.", "a photo of a bird."]),
    ("mammal", ["a photo of Animalia Chordata Mammalia.", "a photo of a mammal."]),
    ("reptile", ["a photo of Animalia Chordata Reptilia.", "a photo of a reptile: a snake, lizard, turtle or crocodile."]),
    ("amphibian", ["a photo of Animalia Chordata Amphibia.", "a photo of an amphibian: a frog, toad or salamander."]),
    ("butterfly", ["a photo of Animalia Arthropoda Insecta Lepidoptera Papilionoidea.", "a photo of a butterfly."]),
    ("moth", ["a photo of a moth.", "a photo of Animalia Arthropoda Insecta Lepidoptera, a moth."]),
    ("other insect", ["a photo of Animalia Arthropoda Insecta.", "a photo of an insect."]),
    ("other animal", ["a photo of Animalia Arthropoda Arachnida, a spider.", "a photo of Animalia Mollusca, a snail.",
                      "a photo of Animalia Chordata Actinopterygii, a fish.", "a photo of a crab.",
                      "a photo of Animalia Annelida, a worm."]),
    ("no animal", ["a photo of a landscape.", "a photo of leaves and branches.", "a photo of the sky.",
                   "a photo of rocks and water.", "a blurry photo with no animal."]),
]
ROUTER_LABELS = [lab for lab, _p in ROUTER]

# Insects other than butterflies stop at their order.
INSECT_ORDERS = [
    ("Lepidoptera", "Butterflies and moths"), ("Odonata", "Dragonflies and damselflies"), ("Coleoptera", "Beetles"),
    ("Hymenoptera", "Bees, wasps and ants"), ("Diptera", "Flies"), ("Hemiptera", "True bugs"),
    ("Orthoptera", "Grasshoppers and crickets"), ("Mantodea", "Mantises"), ("Phasmida", "Stick insects"),
    ("Neuroptera", "Lacewings and antlions"), ("Blattodea", "Cockroaches and termites"), ("Dermaptera", "Earwigs"),
    ("Ephemeroptera", "Mayflies"), ("Trichoptera", "Caddisflies"), ("Plecoptera", "Stoneflies"),
    ("Megaloptera", "Dobsonflies and alderflies"),
]

def log(*a: object) -> None:
    print(time.strftime("%H:%M:%S"), *a, flush=True)


def fetch(url: str, timeout: int = 600) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": "Imai model-pack builder (github.com/varunmarimuthu-alt/imai)"})
    with urllib.request.urlopen(req, timeout=timeout) as r:  # noqa: S310 - fixed https URLs above
        return r.read()


def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


# ------------------------------------------------------------------ zoo models
def zoo_model(zip_name: str, work: str) -> tuple[str, dict]:
    """Download one zoo zip, check its Zenodo MD5, unpack, return (onnx path, its manifest.toml as a dict)."""
    record = json.loads(fetch(f"https://zenodo.org/api/records/{ZENODO_RECORD}"))
    entry = next((f for f in record["files"] if f["key"] == zip_name), None)
    if entry is None:
        raise SystemExit(f"{zip_name} not found in Zenodo record {ZENODO_RECORD}")
    log("downloading", zip_name, f"{entry['size'] / 1e6:.0f} MB")
    data = fetch(f"https://zenodo.org/records/{ZENODO_RECORD}/files/{zip_name}?download=1", timeout=3600)
    algo, want = entry["checksum"].split(":", 1)
    got = hashlib.new(algo, data).hexdigest()
    if got != want:
        raise SystemExit(f"{zip_name}: {algo} mismatch ({got} != {want})")
    dest = os.path.join(work, zip_name[:-4])
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        for n in z.namelist():
            if n.startswith("/") or ".." in n.split("/"):
                raise SystemExit(f"unsafe path in {zip_name}: {n}")
        z.extractall(dest)
    manifests = [os.path.join(r, f) for r, _d, fs in os.walk(dest) for f in fs if f == "manifest.toml"]
    if len(manifests) != 1:
        raise SystemExit(f"{zip_name}: expected one manifest.toml, found {manifests}")
    with open(manifests[0], "rb") as f:
        man = tomllib.load(f)
    log(zip_name, "manifest:", json.dumps(man, default=str))
    model = dict(man.get("model", man))
    for sec in ("preprocessing", "postprocessing", "labels", "normalization"):   # either [x] or [model.x]
        if sec not in model and sec in man:
            model[sec] = man[sec]
    onnx_path = os.path.join(os.path.dirname(manifests[0]), model["file"])
    if "sha256" in model and not set(model["sha256"]) <= {"0"} and sha256(onnx_path) != model["sha256"]:
        raise SystemExit(f"{zip_name}: ONNX sha256 does not match its manifest")
    return onnx_path, model


def session(path: str):
    import onnxruntime as ort
    s = ort.InferenceSession(path, providers=["CPUExecutionProvider"])
    log(os.path.basename(path), "inputs", [(i.name, i.shape, i.type) for i in s.get_inputs()],
        "outputs", [(o.name, o.shape, o.type) for o in s.get_outputs()])
    return s


# ------------------------------------------------------------------ species
def species_rows(work: str) -> list[dict[str, str]]:
    log("downloading the eBird taxonomy")
    text = fetch(EBIRD_TAXONOMY).decode("utf-8-sig")
    reader = csv.DictReader(io.StringIO(text))
    cols = {c.upper(): c for c in (reader.fieldnames or [])}
    log("taxonomy columns:", list(cols))

    def col(row: dict[str, str], *names: str) -> str:
        for n in names:
            if n in cols:
                return (row.get(cols[n]) or "").strip()
        return ""
    rows = []
    for r in reader:
        if col(r, "CATEGORY") not in ("species", ""):
            continue
        rows.append({"code": col(r, "SPECIES_CODE"), "common": col(r, "COMMON_NAME", "PRIMARY_COM_NAME"),
                     "scientific": col(r, "SCIENTIFIC_NAME", "SCI_NAME"), "order": col(r, "ORDER", "ORDER1"),
                     "family": col(r, "FAMILY_SCI_NAME", "FAMILY")})
    rows = [r for r in rows if r["code"] and r["common"] and r["scientific"]]
    if not 9000 <= len(rows) <= 13000:
        raise SystemExit(f"unexpected number of species: {len(rows)}")
    if len({r["code"] for r in rows}) != len(rows):
        raise SystemExit("duplicate species codes")
    log(len(rows), "species, e.g.", rows[0], rows[len(rows) // 2])
    return rows


def embed_texts(prompts: list[str], model, tokenizer, what: str = "text") -> np.ndarray:
    import torch
    out = []
    with torch.no_grad():
        for i in range(0, len(prompts), 256):
            t = model.encode_text(tokenizer(prompts[i:i + 256]))
            out.append(torch.nn.functional.normalize(t, dim=-1).float().numpy())
            if i % 2560 == 0:
                log(f"{what} embeddings {i}/{len(prompts)}")
    return np.concatenate(out).astype(np.float32)


def text_embeddings(rows: list[dict[str, str]], model, tokenizer) -> tuple[np.ndarray, list[str]]:
    prompts = [PROMPT.format(**r).replace("  ", " ") for r in rows]
    return embed_texts(prompts, model, tokenizer, "birds"), prompts


def mean_embeddings(groups: list[list[str]], model, tokenizer) -> np.ndarray:
    """One embedding per list of prompts: the normalised mean of their embeddings."""
    rows = []
    for prompts in groups:
        e = embed_texts(prompts, model, tokenizer, "router").mean(axis=0)
        rows.append(e / np.linalg.norm(e))
    return np.stack(rows).astype(np.float32)


# ------------------------------------------------------------------ places
GBIF = "https://api.gbif.org/v1"
GBIF_BACKBONE = "d7dddbf4-2cf0-4f39-9b2a-bb099caae36c"
GEONAMES = "https://download.geonames.org/export/dump/"


_GBIF_CACHE: dict[str, dict] = {}
_GBIF_CACHED = ("/enumeration/",)          # answers that do not change during a build


def gbif_json(path: str) -> dict:
    """GBIF's answer, retried patiently: GBIF has outages of several minutes (503s), and a
    build that has already run for an hour should wait them out rather than fail."""
    if path in _GBIF_CACHE:
        return _GBIF_CACHE[path]
    waits = [10, 20, 40, 60, 120, 180, 300, 300, 600, 600]          # about 37 minutes in all
    for attempt, wait in enumerate([*waits, None]):
        try:
            answer = json.loads(fetch(GBIF + path, 120))
            if path.startswith(_GBIF_CACHED):
                _GBIF_CACHE[path] = answer
            return answer
        except Exception as ex:  # noqa: BLE001 - GBIF is busy now and then: retry, then give up loudly
            if wait is None:
                raise
            log(f"GBIF retry {attempt + 1} in {wait} s", path[:80], ex)
            time.sleep(wait)
    raise AssertionError


def gbif_bird_names() -> tuple[dict[str, int], dict[str, int]]:
    """Backbone bird species: canonical name -> accepted key, and synonym name -> accepted key."""
    accepted: dict[str, int] = {}
    synonyms: dict[str, int] = {}
    offset = 0
    while True:
        page = gbif_json(f"/species/search?datasetKey={GBIF_BACKBONE}&highertaxonKey=212&rank=SPECIES"
                         f"&limit=1000&offset={offset}")
        for r in page.get("results", []):
            name = (r.get("canonicalName") or "").strip()
            if not name:
                continue
            status = r.get("taxonomicStatus", "")
            if status == "ACCEPTED":
                accepted.setdefault(name, int(r.get("nubKey") or r["key"]))
            elif r.get("acceptedKey"):
                synonyms.setdefault(name, int(r["acceptedKey"]))
        offset += 1000
        if page.get("endOfRecords", True) or offset > 200000:
            break
    log(f"GBIF backbone birds: {len(accepted)} accepted names, {len(synonyms)} synonyms")
    if len(accepted) < 9000:
        raise SystemExit("too few GBIF bird names; the backbone query has changed")
    return accepted, synonyms


_COUNTRIES: list[str] = []


def country_codes() -> list[str]:
    """ISO 3166 country codes: GBIF's own list, or GeoNames' when that GBIF endpoint is down
    (it was out for over half an hour on 2026-12-24 while the rest of GBIF answered)."""
    if not _COUNTRIES:
        try:
            codes = [c["iso2"] for c in json.loads(fetch(GBIF + "/enumeration/country", 60)) if c.get("iso2")]
        except Exception as ex:  # noqa: BLE001 - fall back to GeoNames below
            log("GBIF country list unavailable, using GeoNames':", ex)
            codes = [line.split("\t")[0] for line in fetch(GEONAMES + "countryInfo.txt").decode("utf-8").splitlines()
                     if line and not line.startswith("#") and len(line.split("\t")[0]) == 2]
        if len(codes) < 200:
            raise SystemExit(f"only {len(codes)} country codes")
        _COUNTRIES.extend(sorted(set(codes)))
        log(f"{len(_COUNTRIES)} countries")
    return _COUNTRIES


def gbif_key(name: str, rank: str) -> int | None:
    """The backbone key of a higher taxon, by exact name (the rank given first, then any rank:
    the backbone ranks some reptile groups differently from the usual)."""
    for q in (f"&rank={rank}", ""):
        m = gbif_json(f"/species/match?name={urllib.parse.quote(name)}{q}&kingdom=Animalia&strict=true")
        if m.get("matchType") == "EXACT" and "usageKey" in m:
            log(f"GBIF {name}: key {m['usageKey']} ({m.get('rank')})")
            return int(m.get("acceptedUsageKey") or m["usageKey"])
    log(f"GBIF has no exact match for {name}; left out")
    return None


def english_name(r: dict) -> str:
    for v in r.get("vernacularNames") or []:
        if (v.get("language") or "").lower() in ("eng", "en") and (v.get("vernacularName") or "").strip():
            return " ".join(v["vernacularName"].split())
    return ""


def gbif_group_species(group: str, keys: list[int]) -> list[dict[str, str]]:
    """Accepted backbone species under any of `keys` (each once), with English names where GBIF has them."""
    seen: set[int] = set()
    rows: list[dict[str, str]] = []
    extinct = 0
    for k in keys:
        offset = 0
        while True:
            page = gbif_json(f"/species/search?datasetKey={GBIF_BACKBONE}&highertaxonKey={k}&rank=SPECIES"
                             f"&status=ACCEPTED&limit=1000&offset={offset}")
            for r in page.get("results", []):
                key = int(r.get("nubKey") or r["key"])
                name = (r.get("canonicalName") or "").strip()
                if not name or key in seen or r.get("taxonomicStatus") != "ACCEPTED":
                    continue
                if r.get("extinct") is True:
                    extinct += 1
                    continue
                seen.add(key)
                rows.append({"code": str(key), "common": english_name(r) or name, "scientific": name,
                             "order": (r.get("order") or "").strip(), "family": (r.get("family") or "").strip(),
                             "class": (r.get("class") or "").strip(), "phylum": (r.get("phylum") or "").strip(),
                             "kingdom": (r.get("kingdom") or "Animalia").strip()})
            offset += 1000
            if page.get("endOfRecords", True) or offset >= 100000:
                break
    with_names = sum(r["common"] != r["scientific"] for r in rows)
    log(f"{group}: {len(rows)} accepted species ({extinct} marked extinct left out), "
        f"{with_names} with English names; e.g. {rows[:2]}")
    return rows


def country_lists(taxon_keys: list[int], gbif_to_idx: dict[int, list[int]]) -> dict[str, list[int]]:
    """Per country, the species (indices) with at least two GBIF records there."""
    taxa = "".join(f"&taxonKey={k}" for k in taxon_keys)
    lists: dict[str, list[int]] = {}
    for iso in country_codes():
        idx: set[int] = set()
        offset = 0
        while True:                       # GBIF caps one facet page (about 1,000), so page through
            res = gbif_json(f"/occurrence/search?country={iso}{taxa}&facet=speciesKey&facetLimit=1000"
                            f"&facetOffset={offset}&limit=0&occurrenceStatus=PRESENT&hasGeospatialIssue=false")
            counts = [c for f in res.get("facets", []) for c in f.get("counts", [])]
            for cnt in counts:
                if int(cnt["count"]) >= 2 and int(cnt["name"]) in gbif_to_idx:
                    idx.update(gbif_to_idx[int(cnt["name"])])
            if len(counts) < 1000 or offset >= 30000:
                break
            offset += 1000
        if idx:
            lists[iso] = sorted(idx)
        time.sleep(0.1)
    return lists


def prompt_for(r: dict[str, str]) -> str:
    """BioCLIP's own form: the taxonomic names, then the common name when there is one."""
    taxa = " ".join(x for x in (r["kingdom"], r["phylum"], r["class"], r["order"], r["family"], r["scientific"]) if x)
    return f"a photo of {taxa} with common name {r['common']}." if r["common"] != r["scientific"] else f"a photo of {taxa}."


def build_group(group: str, out: str, model, tokenizer) -> dict:
    g = GROUPS[group]
    # The backbone has no class Reptilia (turtles, crocodiles, lizards and snakes sit under
    # their own names), so a group needs at least one of its names, not all.
    keys = sorted({k for n, rank in g["taxa"] if (k := gbif_key(n, rank)) is not None})
    if not keys:
        raise SystemExit(f"{group}: GBIF has none of {[n for n, _r in g['taxa']]}")
    log(group, "GBIF keys", keys)
    rows = gbif_group_species(group, keys)
    lo, hi = g["species"]
    if not lo <= len(rows) <= hi:
        raise SystemExit(f"{group}: {len(rows)} species, outside the expected {lo}-{hi}")
    gbif_to_idx = {int(r["code"]): [i] for i, r in enumerate(rows)}
    lists = country_lists(keys, gbif_to_idx)
    iso, clo, chi = g["country"]
    n = len(lists.get(iso, []))
    log(f"{group} country lists: {len(lists)} countries; {iso} {n}, LK {len(lists.get('LK', []))}, "
        f"GB {len(lists.get('GB', []))}, US {len(lists.get('US', []))}")
    if not clo <= n <= chi:
        raise SystemExit(f"{group}: {iso} lists {n} species, outside the expected {clo}-{chi}")
    prompts = [prompt_for(r) for r in rows]
    text = embed_texts(prompts, model, tokenizer, group)
    names = {k: f"{group}_{k}" for k in ("species.csv", "text.npy", "countries.json", "gbif_keys.csv")}
    with open(os.path.join(out, names["species.csv"]), "w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=["code", "common", "scientific", "order", "family"], extrasaction="ignore")
        w.writeheader()
        w.writerows(rows)
    np.save(os.path.join(out, names["text.npy"]), text.astype(np.float16), allow_pickle=False)
    with open(os.path.join(out, names["countries.json"]), "w", encoding="utf-8") as f:
        json.dump(lists, f, separators=(",", ":"))
    with open(os.path.join(out, names["gbif_keys.csv"]), "w", encoding="utf-8") as f:
        f.write("gbif_key,index\n" + "".join(f"{r['code']},{i}\n" for i, r in enumerate(rows)))
    return {
        "species": names["species.csv"], "embeddings": names["text.npy"], "country_lists": names["countries.json"],
        "gbif_keys": names["gbif_keys.csv"], "gbif_taxon_keys": keys,
        "source": f"GBIF Backbone Taxonomy, accepted species of {', '.join(n for n, _r in g['taxa'])}",
        "licence": "CC-BY-4.0 (GBIF Secretariat, GBIF Backbone Taxonomy, doi:10.15468/39omei)",
        "species_count": len(rows), "built": time.strftime("%Y-%m-%d"), "prompt": "a photo of {taxonomy} with common name {common}.",
        "enabled_by_default": g["enabled"], "_rows": rows, "_text": text,
    }


def build_places(rows: list[dict[str, str]], out: str) -> dict:
    # 1. eBird species -> GBIF keys
    accepted, synonyms = gbif_bird_names()
    key_rows: list[tuple[int, int]] = []
    unmatched = []
    for i, r in enumerate(rows):
        k = accepted.get(r["scientific"]) or synonyms.get(r["scientific"])
        if k:
            key_rows.append((k, i))
        else:
            unmatched.append(r["scientific"])
    rate = len(key_rows) / len(rows)
    log(f"eBird species matched to GBIF: {rate:.1%}; unmatched e.g. {unmatched[:15]}")
    if rate < 0.85:
        raise SystemExit("fewer than 85% of species matched GBIF names")
    gbif_to_idx: dict[int, list[int]] = {}
    for k, i in key_rows:
        gbif_to_idx.setdefault(k, []).append(i)
    with open(os.path.join(out, "gbif_keys.csv"), "w", encoding="utf-8") as f:
        f.write("gbif_key,index\n" + "".join(f"{k},{i}\n" for k, i in sorted(key_rows)))

    # 2. per-country lists
    lists: dict[str, list[int]] = {}
    for iso in country_codes():
        idx: set[int] = set()
        offset = 0
        while True:                       # GBIF caps one facet page (about 1,000), so page through
            res = gbif_json(f"/occurrence/search?country={iso}&classKey=212&facet=speciesKey&facetLimit=1000"
                            f"&facetOffset={offset}&limit=0&occurrenceStatus=PRESENT&hasGeospatialIssue=false")
            counts = [c for f in res.get("facets", []) for c in f.get("counts", [])]
            for cnt in counts:
                if int(cnt["count"]) >= 2 and int(cnt["name"]) in gbif_to_idx:
                    idx.update(gbif_to_idx[int(cnt["name"])])
            if len(counts) < 1000 or offset >= 10000:
                break
            offset += 1000
        if idx:
            lists[iso] = sorted(idx)
        time.sleep(0.2)
    sizes = {k: len(v) for k, v in lists.items()}
    log(f"country lists: {len(lists)} countries; IN {sizes.get('IN')}, LK {sizes.get('LK')}, GB {sizes.get('GB')}, "
        f"US {sizes.get('US')}, CO {sizes.get('CO')}")
    # sanity: India has about 1,350 bird species, Colombia about 1,950; a cap near 1,000 means paging failed
    if not (1100 <= sizes.get("IN", 0) <= 2000 and sizes.get("CO", 0) >= 1500 and 300 <= sizes.get("GB", 0) <= 1300):
        raise SystemExit("country lists look wrong (India, Colombia or Britain out of range)")
    with open(os.path.join(out, "country_species.json"), "w", encoding="utf-8") as f:
        json.dump(lists, f, separators=(",", ":"))

    # 3. does GBIF answer "birds within 100 km" (used online, optional)?
    try:
        near = gbif_json("/occurrence/search?classKey=212&geoDistance=10.327,76.955,100km&facet=speciesKey"
                         "&facetLimit=1000&limit=0&occurrenceStatus=PRESENT")
        n_near = sum(1 for f in near.get("facets", []) for c in f.get("counts", []) if int(c["count"]) >= 2)
    except Exception as ex:  # noqa: BLE001
        log("nearby query failed:", ex)
        n_near = 0
    log(f"GBIF species within 100 km of Valparai: {n_near}")

    # 4. gazetteer: towns of 1,000+ people (GeoNames, CC BY 4.0)
    admin1: dict[str, str] = {}
    for line in fetch(GEONAMES + "admin1CodesASCII.txt").decode("utf-8").splitlines():
        parts = line.split("\t")
        if len(parts) >= 3:
            admin1[parts[0]] = parts[2]
    names: dict[str, str] = {}
    for line in fetch(GEONAMES + "countryInfo.txt").decode("utf-8").splitlines():
        parts = line.split("\t")
        if len(parts) > 4 and not line.startswith("#"):
            names[parts[0]] = parts[4]
    with zipfile.ZipFile(io.BytesIO(fetch(GEONAMES + "cities1000.zip", 600))) as z:
        text = z.read("cities1000.txt").decode("utf-8")
    n = 0
    with open(os.path.join(out, "places.csv"), "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["name", "admin1", "country", "lat", "lon", "population", "alternates"])
        for line in text.splitlines():
            p = line.split("\t")
            if len(p) < 15:
                continue
            alts = [p[2]] if p[2] != p[1] else []
            for a in p[3].split(","):
                if a and a not in alts and a != p[1] and a.isascii() and a.replace(" ", "").replace("-", "").isalpha() \
                        and 3 <= len(a) <= 40:
                    alts.append(a)
                if len(alts) >= 6:
                    break
            w.writerow([p[1], admin1.get(f"{p[8]}.{p[10]}", ""), p[8], f"{float(p[4]):.4f}", f"{float(p[5]):.4f}",
                        p[14] or 0, "|".join(alts)])
            n += 1
    from imai.birdid.places import Gazetteer
    g = Gazetteer.from_csv(os.path.join(out, "places.csv"))
    for q in ("Valparai", "Coimbatore", "Bangalore", "Kandy LK"):
        log(f"gazetteer '{q}':", [p.label for p in g.search(q, 3)])
    if not g.search("Coimbatore") or not g.search("Bangalore"):
        raise SystemExit("gazetteer search failed for known towns")
    log(f"gazetteer: {n} places")
    return {"gazetteer": "places.csv", "country_lists": "country_species.json", "gbif_keys": "gbif_keys.csv",
            "country_names": names, "nearby_test_species": n_near,
            "sources": "GBIF.org occurrence data (species per country, GBIF backbone names); GeoNames (CC BY 4.0)"}


# ------------------------------------------------------------------ checks
def cosine(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    a = a / np.linalg.norm(a, axis=-1, keepdims=True)
    b = b / np.linalg.norm(b, axis=-1, keepdims=True)
    return (a * b).sum(-1)


def test_photos(work: str) -> dict:
    """Fetch the test photos (tools/fetch_test_photos.py checks their licences) and return its report."""
    import subprocess
    dest = os.path.join(work, "testphotos")
    subprocess.run([sys.executable, os.path.join(HERE, "fetch_test_photos.py"), "--out", dest], check=True)
    with open(os.path.join(dest, "photos.json"), encoding="utf-8") as f:
        return json.load(f)


def load_rgb(path: str, max_edge: int = 2000) -> np.ndarray:
    from PIL import Image, ImageOps
    with Image.open(path) as im:
        im = ImageOps.exif_transpose(im).convert("RGB")
        im.thumbnail((max_edge, max_edge))
        return np.asarray(im)


def softmax(x: np.ndarray) -> np.ndarray:
    z = np.exp(x - x.max())
    return z / z.sum()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--work", default="build/modelpack-work")
    ap.add_argument("--groups", default=",".join(GROUPS), help="groups besides birds to build")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    os.makedirs(args.work, exist_ok=True)
    wanted = [g for g in args.groups.split(",") if g]
    if any(g not in GROUPS for g in wanted):
        raise SystemExit(f"unknown group in {wanted}; known: {list(GROUPS)}")

    import open_clip
    import torch
    from onnxruntime.quantization import QuantType, quantize_dynamic

    from imai.birdid.classifier import Classifier, normalise_rows
    from imai.birdid.detector import DetectorSpec, detect
    from imai.birdid.engine import Engine, EngineConfig, choose_subject
    from imai.birdid.imageprep import clip_input, crop, square_around
    from imai.birdid.runtime import OnnxRunner
    from imai.birdid.taxonomy import Species, Taxonomy

    report = test_photos(args.work)

    # 1. detector
    det_path, det_man = zoo_model(DETECTOR_ZIP, args.work)
    det_sess = session(det_path)
    pre = det_man.get("preprocessing", {})
    size = int((pre.get("resize") or det_sess.get_inputs()[0].shape[-2:])[0])
    channels = str(pre.get("channel_order") or pre.get("color_space") or "RGB").upper()
    if not pre:
        log("WARNING: detector manifest has no preprocessing section; assuming 640 letterbox, RGB, pad 114")
    pad = pre.get("pad_value", 114)
    pad = int(round(pad * 255)) if isinstance(pad, float) and pad <= 1 else int(pad)
    post = det_man.get("postprocessing", {})
    if post.get("type") not in ("yolo_e2e", "yolo_nms", None):
        raise SystemExit(f"detector postprocessing {post.get('type')} is not an in-graph-NMS layout")
    outs = det_sess.get_outputs()
    if len(outs) != 1 or outs[0].shape[-1] != 6:
        raise SystemExit(f"detector output is not [1, K, 6]: {[(o.name, o.shape) for o in outs]}")
    labels = det_man.get("labels", {})
    animal = int(next((k for k, v in labels.items() if str(v).lower() == "animal"), 0))
    spec = DetectorSpec(size, "e2e", "BGR" if channels == "BGR" else "RGB", pad, animal)
    log("detector spec", spec)

    # 2. image encoder: the zoo's ONNX must agree with open_clip's own model, then is shrunk to int8
    enc_path, enc_man = zoo_model(ENCODER_ZIP, args.work)
    enc_sess = session(enc_path)
    model, _, preprocess = open_clip.create_model_and_transforms("hf-hub:imageomics/bioclip-2")
    tokenizer = open_clip.get_tokenizer("hf-hub:imageomics/bioclip-2")
    model.eval()
    vis = model.visual
    mean = tuple(float(v) for v in getattr(vis, "image_mean", None) or (0.48145466, 0.4578275, 0.40821073))
    std = tuple(float(v) for v in getattr(vis, "image_std", None) or (0.26862954, 0.26130258, 0.27577711))
    isize = int(vis.image_size[0] if isinstance(vis.image_size, (tuple, list)) else vis.image_size)
    logit_scale = float(model.logit_scale.exp().item())
    log("open_clip preprocessing:", preprocess, "mean", mean, "std", std, "size", isize, "logit scale", logit_scale)
    enc_pre = enc_man.get("preprocessing", {})
    log("zoo encoder preprocessing:", enc_pre)
    # The zoo graph may carry CLIP normalisation inside it ("unit" input, 0..1); then Imai must not normalise again.
    if str(enc_pre.get("normalization", "")).lower() == "unit":
        onnx_mean, onnx_std = (0.0, 0.0, 0.0), (1.0, 1.0, 1.0)
    else:
        onnx_mean, onnx_std = mean, std
    log("Imai will feed the encoder with mean", onnx_mean, "std", onnx_std)

    photos = [(load_rgb(p["path"]), p["common"]) for p in report["parity"]]
    from PIL import Image
    with torch.no_grad():
        ref = torch.stack([preprocess(Image.fromarray(p)) for p, _n in photos])
        ref_emb = model.encode_image(ref).float().numpy()
    enc_in = enc_sess.get_inputs()[0].name
    ours = clip_input([p for p, _n in photos], isize, onnx_mean, onnx_std)   # Imai's own preprocessing
    onnx_emb = enc_sess.run(None, {enc_in: ours})[0]
    c = cosine(ref_emb, onnx_emb)
    log("zoo ONNX (Imai preprocessing) vs open_clip:", np.round(c, 5))
    if c.min() < 0.995:
        raise SystemExit("the ONNX encoder or Imai's preprocessing does not match open_clip")

    int8_path = os.path.join(args.out, "image_encoder.onnx")
    log("quantising the encoder to int8")
    quantize_dynamic(enc_path, int8_path, weight_type=QuantType.QInt8)
    q_emb = session(int8_path).run(None, {enc_in: ours})[0]
    cq = cosine(onnx_emb, q_emb)
    log("int8 vs fp32:", np.round(cq, 4))
    if cq.min() < 0.97:
        log("int8 drifts too far; shipping the fp32 encoder instead")
        os.replace(enc_path, int8_path)
        encoder_precision = "fp32"
    else:
        encoder_precision = "int8"

    # 3. birds: species and their text embeddings (as models-v2, so Imai 1.x reads them)
    rows = species_rows(args.work)
    places = build_places(rows, args.out)          # before the slow text step, so list problems show early
    text, prompts = text_embeddings(rows, model, tokenizer)
    with open(os.path.join(args.out, "species.csv"), "w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=["code", "common", "scientific", "order", "family"])
        w.writeheader()
        w.writerows(rows)
    np.save(os.path.join(args.out, "species_text.npy"), text.astype(np.float16), allow_pickle=False)
    import shutil
    shutil.copy(det_path, os.path.join(args.out, "detector.onnx"))

    # 4. the other groups, and the router
    groups = {g: build_group(g, args.out, model, tokenizer) for g in wanted}
    router_text = mean_embeddings([p for _l, p in ROUTER], model, tokenizer)
    order_text = embed_texts([f"a photo of Animalia Arthropoda Insecta {o} with common name {n.lower()}."
                              for o, n in INSECT_ORDERS], model, tokenizer, "insect orders")
    np.save(os.path.join(args.out, "router_text.npy"), router_text.astype(np.float16), allow_pickle=False)
    np.save(os.path.join(args.out, "insect_orders_text.npy"), order_text.astype(np.float16), allow_pickle=False)

    # 5. end-to-end check through Imai's own engine code: birds as Imai 1.x, then the router and each group
    taxonomy = Taxonomy(Species(**r) for r in rows)
    clf = Classifier(OnnxRunner(int8_path, enc_in), text, isize, onnx_mean, onnx_std, logit_scale)
    det_runner = OnnxRunner(os.path.join(args.out, "detector.onnx"), det_sess.get_inputs()[0].name)
    engine = Engine(taxonomy, clf, det_runner, EngineConfig(), spec)
    right = 0
    for pixels, name in photos:
        t = time.perf_counter()
        r = engine.identify(pixels)
        guesses = [(g.species.common, round(g.probability, 3)) for g in r.guesses]
        ok = bool(r.guesses) and r.guesses[0].species.common == name
        right += ok
        log(f"{'OK ' if ok else 'XX '} {name}: {r.status} via {r.found_by} {r.box} {guesses}"
            f" ({(time.perf_counter() - t) * 1000:.0f} ms)")
    if right < (len(photos) + 1) // 2:
        raise SystemExit(f"only {right}/{len(photos)} test photos identified correctly")

    router_n = normalise_rows(router_text)
    orders_n = normalise_rows(order_text)
    routed = named = 0
    for group, photo in report["groups"].items():
        pixels = load_rgb(photo["path"], 3000)
        dets = detect(det_runner, pixels, spec, 0.2)
        h, w = pixels.shape[:2]
        if dets:
            region = square_around(choose_subject(dets, None).box, w, h, 0.2)
        else:                                     # small insects: a crop around the middle
            side = 0.3 * min(w, h)
            region = square_around((w / 2 - side / 2, h / 2 - side / 2, w / 2 + side / 2, h / 2 + side / 2), w, h, 0.0)
        emb = clf.embed([crop(pixels, region)])
        rp = softmax(router_n @ emb * logit_scale)
        top = [(ROUTER_LABELS[i], round(float(rp[i]), 3)) for i in np.argsort(-rp)[:3]]
        want = {"birds": "bird", "mammals": "mammal", "reptiles": "reptile", "butterflies": "butterfly",
                "amphibians": "amphibian", "insects": "other insect"}[group]
        ok_route = top[0][0] == want or (group == "insects" and top[0][0] == "moth")
        routed += ok_route
        detail = ""
        if group == "insects":
            op = softmax(orders_n @ emb * logit_scale)
            best = INSECT_ORDERS[int(np.argmax(op))][0]
            named += best == photo["label"]
            detail = f"order {best} ({float(op.max()):.3f})"
        elif group == "birds":
            g3 = [taxonomy.species[i].scientific for i in np.argsort(-(clf.text @ emb))[:3]]
            named += photo["label"] in g3
            detail = f"top 3 {g3}"
        elif group in groups:
            gt = normalise_rows(groups[group]["_text"])
            gp = softmax(gt @ emb * logit_scale)
            g3 = [(groups[group]["_rows"][i]["scientific"], round(float(gp[i]), 3)) for i in np.argsort(-gp)[:3]]
            named += photo["label"] in [s for s, _p in g3]
            detail = f"top 3 {g3}"
        log(f"{'OK ' if ok_route else 'XX '} {group} ({photo['file']}, {photo['licence']}): routed {top}; {detail}")
    if routed < len(report["groups"]):
        raise SystemExit(f"the router sent only {routed}/{len(report['groups'])} test photos to the right group")
    if named < (len(report["groups"]) + 1) // 2:
        raise SystemExit(f"only {named}/{len(report['groups'])} group test photos named in the top 3")

    # 6. manifest last
    def entries(names: list[str]) -> dict:
        out = {}
        for name in names:
            p = os.path.join(args.out, name)
            out[name] = {"sha256": sha256(p), "bytes": os.path.getsize(p)}
        return out

    bird_files = ["species.csv", "species_text.npy", "country_species.json", "gbif_keys.csv"]
    shared_files = ["detector.onnx", "image_encoder.onnx", "places.csv"]
    router_files = ["router_text.npy", "insect_orders_text.npy"]
    files = entries(shared_files + bird_files)
    classifier = {"file": "image_encoder.onnx", "input": enc_in, "size": isize, "mean": list(onnx_mean),
                  "std": list(onnx_std), "logit_scale": logit_scale, "precision": encoder_precision}
    detector = {"file": "detector.onnx", "input": det_sess.get_inputs()[0].name, "size": size, "layout": "e2e",
                "channels": spec.channels, "pad": pad, "animal_class": animal}
    built = time.strftime("%Y-%m-%d")
    packs: dict = {
        "shared": {"encoder": classifier, "detector": detector, "gazetteer": "places.csv",
                   "country_names": places["country_names"], "files": entries(shared_files),
                   "sources": {"detector": f"MDV6-mit-yolov9-c (MIT), zenodo {ZENODO_RECORD}",
                               "image_encoder": f"bioclip-2 (MIT), zenodo {ZENODO_RECORD}, quantised {encoder_precision}",
                               "gazetteer": "GeoNames cities1000 (CC BY 4.0)"}},
        "router": {"labels": ROUTER_LABELS, "prompts": [p for _l, p in ROUTER], "embeddings": "router_text.npy",
                   "insect_orders": [o for o, _n in INSECT_ORDERS], "insect_order_names": [n for _o, n in INSECT_ORDERS],
                   "insect_order_embeddings": "insect_orders_text.npy", "files": entries(router_files)},
        "birds": {"species": "species.csv", "embeddings": "species_text.npy", "country_lists": "country_species.json",
                  "gbif_keys": "gbif_keys.csv", "gbif_taxon_keys": [212], "source": "eBird/Clements taxonomy (species)",
                  "licence": "eBird taxonomy, Cornell Lab of Ornithology (free to use with citation)",
                  "species_count": len(rows), "built": built, "prompt": PROMPT, "enabled_by_default": True,
                  "files": entries(bird_files)},
    }
    for g, info in groups.items():
        names = [info["species"], info["embeddings"], info["country_lists"], info["gbif_keys"]]
        packs[g] = {k: v for k, v in info.items() if not k.startswith("_")} | {"files": entries(names)}
    manifest = {
        "format": 1, "pack_format": 3, "version": args.version, "built": built,
        "classifier": classifier,
        "text": {"species": "species.csv", "embeddings": "species_text.npy", "prompt": PROMPT,
                 "species_count": len(rows)},
        "detector": detector,
        "places": places,
        "sources": {"detector": f"MDV6-mit-yolov9-c (MIT), zenodo {ZENODO_RECORD}",
                    "image_encoder": f"bioclip-2 (MIT), zenodo {ZENODO_RECORD}, quantised {encoder_precision}",
                    "text": "imageomics/bioclip-2 text encoder via open_clip", "species": "eBird taxonomy (species)"},
        "files": files,
        "packs": packs,
        "test_photos": {g: {"file": p["file"], "licence": p["licence"], "page": p["page"]}
                        for g, p in report["groups"].items()},
    }
    with open(os.path.join(args.out, "manifest.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=1)
    from imai.birdid.pack import Pack
    Pack.load(args.out, verify_hashes=True)          # Imai 1.x still reads the birds
    every = {n for sec in packs.values() for n in sec.get("files", {})}
    log("pack ready:", {g: packs[g].get("species_count") for g in packs if "species_count" in packs[g]},
        f"{sum(os.path.getsize(os.path.join(args.out, n)) for n in every) / 1e6:.0f} MB in {len(every)} files")
    with open(os.path.join(args.out, "prompts-sample.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(prompts[:10] + [prompt_for(r) for g in groups.values() for r in g["_rows"][:5]]))


if __name__ == "__main__":
    main()
