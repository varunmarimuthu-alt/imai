# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Build Imai's wildlife-ID model pack (pack v3) from the pinned source snapshot. Runs with the network closed.

  python tools/get_sources.py --out sources                      # Imai's own release, every file checked
  python tools/build_model_pack.py --sources sources --out modelpack --version models-v3

Inputs, all in the snapshot folder (made by tools/snapshot_sources.py; origins and licences in its sources.json):
  * MegaDetector v5a and the BioCLIP 2 image encoder, ONNX (both MIT)
  * the BioCLIP 2 text encoder (MIT), used here only to embed names
  * birds: AviList's living species (CC BY 4.0), with eBird's English names and codes
  * mammals, reptiles, butterflies (Papilionoidea), amphibians: accepted species of the GBIF Backbone Taxonomy
    (CC BY 4.0), with English names from GBIF where they exist, else the scientific name
  * species per country from GBIF occurrence records; towns from GeoNames (CC BY 4.0); the test photos

Pack v3 keeps format 1's top-level sections (the bird pack, so Imai 1.x still reads it) and adds
"pack_format": 3 and "packs": a shared part (detector, image encoder, gazetteer), a router (class prompts
and insect orders) and one pack per group, each with its own species list, text embeddings (float16),
country lists, source, licence, species count and build date.

Everything that can fail quickly is checked first (the lists, the encoder, the router on the test photos);
--check-only stops there. The slow part, embedding about 65,000 names, is saved in pieces under --work, so a
build that was stopped carries on where it was.
"""
from __future__ import annotations

import argparse
import collections
import csv
import hashlib
import json
import os
import re
import shutil
import socket
import sys
import time
import tomllib
import zipfile

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "legacy"))  # the 1.x app (imai.birdid) lives in legacy/
from add_patches import NAME as PATCHES  # noqa: E402
from add_patches import add_patches  # noqa: E402
from snapshot_sources import BIRD_FIELDS, BIRDS, DETECTOR, ZENODO_RECORD, log, sha256  # noqa: E402
from snapshot_sources import GROUPS as SOURCE_GROUPS  # noqa: E402

DETECTOR_SOURCE = "MegaDetector v5a (MIT), github.com/agentmorris/MegaDetector, exported to ONNX"

PROMPT = "a photo of Animalia Chordata Aves {order} {family} {scientific} with common name {common}."

CROP_PADDING = 0.4                            # as imai-id (EngineConfig::crop_padding)
GROUPS = tuple(SOURCE_GROUPS)                 # besides birds
OFF_BY_DEFAULT = ("amphibians",)

# The router and the insect orders. BioCLIP 2 learned names in the taxonomic form of the species lists, so the
# router's prompts are families in that form: the largest families of each group's own list, and the families
# below where the pack has no list. A photo goes by its best-matching prompt. On the 69 test photos this sends 62
# to the right group (class-level prompts such as "a photo of an insect": 49) and names 21 of 22 insect orders
# (one prompt per order: 17).
ROUTER_FAMILIES = 40
INSECTS = "Animalia Arthropoda Insecta"
INSECT_ORDERS = {                              # order: (English name, families)
    "Odonata": ("Dragonflies and damselflies",
                "Aeshnidae Libellulidae Gomphidae Corduliidae Coenagrionidae Calopterygidae Lestidae"),
    "Coleoptera": ("Beetles", "Carabidae Coccinellidae Scarabaeidae Cerambycidae Chrysomelidae Curculionidae "
                              "Buprestidae Lampyridae Lucanidae Staphylinidae"),
    "Hymenoptera": ("Bees, wasps and ants",
                    "Apidae Vespidae Formicidae Halictidae Megachilidae Ichneumonidae Sphecidae"),
    "Diptera": ("Flies", "Syrphidae Muscidae Calliphoridae Asilidae Tabanidae Culicidae Tipulidae Bombyliidae"),
    "Hemiptera": ("True bugs", "Pentatomidae Cicadidae Reduviidae Coreidae Membracidae Fulgoridae Gerridae"),
    "Orthoptera": ("Grasshoppers and crickets", "Acrididae Tettigoniidae Gryllidae Pyrgomorphidae"),
    "Mantodea": ("Mantises", "Mantidae Hymenopodidae"),
    "Phasmida": ("Stick insects", "Phasmatidae"),
    "Neuroptera": ("Lacewings and antlions", "Chrysopidae Myrmeleontidae Ascalaphidae"),
    "Blattodea": ("Cockroaches and termites", "Blattidae Ectobiidae"),
    "Dermaptera": ("Earwigs", "Forficulidae"),
    "Ephemeroptera": ("Mayflies", "Ephemeridae Baetidae"),
    "Trichoptera": ("Caddisflies", "Limnephilidae"),
    "Plecoptera": ("Stoneflies", "Perlidae"),
    "Megaloptera": ("Dobsonflies and alderflies", "Corydalidae"),
    "Mecoptera": ("Scorpionflies", "Panorpidae"),
}
MOTH_FAMILIES = ("Sphingidae Saturniidae Erebidae Noctuidae Geometridae Zygaenidae Crambidae Lasiocampidae "
                 "Notodontidae Sesiidae Pyralidae Tortricidae Limacodidae Uraniidae")
OTHER_ANIMALS = (
    "Arthropoda Arachnida Araneae Araneidae", "Arthropoda Arachnida Araneae Salticidae",
    "Arthropoda Arachnida Araneae Lycosidae", "Arthropoda Arachnida Araneae Thomisidae",
    "Arthropoda Arachnida Araneae Theraphosidae", "Arthropoda Arachnida Scorpiones Buthidae",
    "Arthropoda Arachnida Opiliones", "Mollusca Gastropoda Stylommatophora Helicidae",
    "Mollusca Gastropoda Stylommatophora Achatinidae", "Mollusca Gastropoda Stylommatophora Limacidae",
    "Arthropoda Malacostraca Decapoda Ocypodidae", "Arthropoda Malacostraca Decapoda Portunidae",
    "Arthropoda Malacostraca Isopoda Armadillidiidae", "Arthropoda Diplopoda Spirobolida",
    "Arthropoda Chilopoda Scolopendromorpha Scolopendridae", "Annelida Clitellata Lumbricidae",
    "Chordata Perciformes Percidae", "Chordata Cypriniformes Cyprinidae", "Cnidaria Anthozoa Actiniaria",
)
NO_ANIMAL = (
    "a photo of a landscape.", "a photo of leaves and branches.", "a photo of the sky.",
    "a photo of rocks and water.", "a blurry photo with no animal.",
    "a photo of Plantae Tracheophyta Magnoliopsida with common name flower.",
    "a photo of Plantae Tracheophyta with common name tree.", "a photo of grass.",
)
LABEL_OF = {"birds": "bird", "mammals": "mammal", "reptiles": "reptile", "amphibians": "amphibian",
            "butterflies": "butterfly", "insects": "other insect"}


def family_prompts(rows: list[dict[str, str]], limit: int) -> list[str]:
    """The largest families of a species list, in the taxonomic form."""
    count = collections.Counter(" ".join(x for x in (r.get("kingdom", "Animalia"), r.get("phylum", "Chordata"),
                                                    r.get("class", "Aves"), r["order"], r["family"]) if x)
                                for r in rows if r["family"])
    return [f"a photo of {t}." for t, _n in sorted(count.items(), key=lambda x: (-x[1], x[0]))[:limit]]


def router_prompts(lists: dict[str, list[dict[str, str]]]) -> tuple[list[tuple[str, str]], list[tuple[str, str]]]:
    """(label, prompt) for the router and (order, prompt) for the insect orders. `lists`: rows per group."""
    insects = [(o, f"a photo of {INSECTS} {o} {f}.") for o, (_n, fs) in INSECT_ORDERS.items() for f in fs.split()]
    moths = [f"a photo of {INSECTS} Lepidoptera {f}." for f in MOTH_FAMILIES.split()]
    router = [(LABEL_OF[g], p) for g in ("birds", *GROUPS) for p in family_prompts(lists[g], ROUTER_FAMILIES)]
    router += [("moth", p) for p in moths]
    router += [("other insect", p) for _o, p in insects]
    router += [("other animal", f"a photo of Animalia {t}.") for t in OTHER_ANIMALS]
    router += [("no animal", p) for p in NO_ANIMAL]
    orders = insects + [("Lepidoptera", p) for p in [*moths, *family_prompts(lists["butterflies"], 6)]]
    return router, orders


def by_label(labels: list[str], logits: np.ndarray) -> list[tuple[str, float]]:
    """Each label's probability, by its best prompt, best first (as imai-id's engine does)."""
    best: dict[str, float] = {}
    for lab, v in zip(labels, logits, strict=True):
        best[lab] = max(best.get(lab, -np.inf), float(v))
    p = softmax(np.array(list(best.values())))
    return sorted(zip(best, map(float, p), strict=True), key=lambda x: -x[1])


def route(labels: list[str], logits: np.ndarray, detected: bool) -> tuple[list[tuple[str, float]], bool]:
    """Where a photo goes, and whether the engine would call that sure: moth and other insect are one place, and
    a detected animal is never "no animal"."""
    out: dict[str, float] = {}
    for lab, p in by_label(labels, logits):
        if not (detected and lab == "no animal"):
            place = "insect" if lab in ("moth", "other insect") else lab
            out[place] = out.get(place, 0.0) + p
    total = sum(out.values())
    ranked = sorted(((k, v / total) for k, v in out.items()), key=lambda x: -x[1])
    return ranked, ranked[0][1] >= 0.60 and ranked[0][1] - ranked[1][1] >= 0.20


def close_network() -> None:
    """The build reads the snapshot and nothing else: any attempt to go online is an error, not a dependency."""
    def refuse(*_a, **_k):
        raise OSError("the pack build must not use the network (see tools/snapshot_sources.py)")
    socket.socket.connect = refuse  # type: ignore[method-assign]
    socket.create_connection = refuse  # type: ignore[assignment]
    socket.getaddrinfo = refuse  # type: ignore[assignment]
    os.environ["HF_HUB_OFFLINE"] = "1"


def check_sources(src: str) -> dict:
    """The snapshot's index, after checking every file against it."""
    with open(os.path.join(src, "sources.json"), encoding="utf-8") as f:
        index = json.load(f)
    entries = index["files"]
    wrong = [n for n, e in entries.items()
             if not os.path.exists(os.path.join(src, n)) or sha256(os.path.join(src, n)) != e["sha256"]]
    if wrong:
        raise SystemExit(f"missing or changed in {src}: {wrong}; run tools/get_sources.py")
    log(f"sources: {index['tag']} of {index['made']}, {len(entries)} files")
    return index


# ------------------------------------------------------------------ zoo models
def zoo_model(zip_path: str, work: str) -> tuple[str, dict]:
    """Unpack one zoo zip; return (onnx path, its manifest.toml as a dict)."""
    zip_name = os.path.basename(zip_path)
    dest = os.path.join(work, zip_name[:-4])
    with zipfile.ZipFile(zip_path) as z:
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
def species_rows(src: str) -> list[dict[str, str]]:
    with open(os.path.join(src, BIRDS), newline="", encoding="utf-8") as f:
        rows = [{k: r[k] for k in BIRD_FIELDS} for r in csv.DictReader(f)]
    if not 9000 <= len(rows) <= 13000 or not all(r["code"] and r["common"] and r["scientific"] for r in rows):
        raise SystemExit(f"the bird list looks wrong ({len(rows)} rows)")
    if len({r["code"] for r in rows}) != len(rows):
        raise SystemExit("duplicate species codes")
    log(len(rows), "birds, e.g.", rows[0], rows[len(rows) // 2])
    return rows


def stem(scientific: str) -> str:
    """The species part without its Latin ending: badius and badia are one bird under two genera."""
    return re.sub(r"(us|um|a|is|e|er|ra|rum|i|ii|os|on)$", "", scientific.split()[-1])


def link_birds(rows: list[dict[str, str]], names: list[tuple[str, int, bool]]) -> dict[int, list[int]]:
    """GBIF species key -> indices into `rows`. `names`: (name, key, accepted) from GBIF's backbone.

    First by name. Then, because checklists move species between genera (the Shikra, Accipiter badius to GBIF, is
    Tachyspiza badia to AviList) and a bird that misses its country's list would wrongly look unusual there: a
    GBIF species no bird claimed goes to the one bird of the same family with the same species name, whatever its
    ending. The family is known from the other birds GBIF keeps in that genus. No single match, no link."""
    accepted = {n: k for n, k, ok in names if ok}
    synonyms = {n: k for n, k, ok in names if not ok}
    known: dict[int, set[str]] = {}
    for n, k, _ok in names:
        known.setdefault(k, set()).add(n)
    links: dict[int, list[int]] = {}
    for i, r in enumerate(rows):
        k = accepted.get(r["scientific"]) or synonyms.get(r["scientific"])
        if k:
            links.setdefault(k, []).append(i)
    families: dict[str, set[str]] = {}
    for r in rows:
        families.setdefault(r["scientific"].split()[0], set()).add(r["family"])
    for k, idx in links.items():
        for n in known[k]:
            families.setdefault(n.split()[0], set()).update(rows[i]["family"] for i in idx)
    by_stem: dict[str, list[int]] = {}
    for i, r in enumerate(rows):
        by_stem.setdefault(stem(r["scientific"]), []).append(i)
    for name, k in accepted.items():
        if k in links:
            continue
        # GBIF's own name first, then its synonyms too (old ones are loose: owls were once in Falco).
        for tried in ({name}, known[k]):
            fam = set().union(*(families.get(n.split()[0], set()) for n in tried))
            found = {i for n in tried for i in by_stem.get(stem(n), ()) if rows[i]["family"] in fam}
            if found:
                break
        if len(found) == 1:
            links[k] = [found.pop()]
    return links


class TextEncoder:
    """BioCLIP 2's text encoder. Every name embedded is kept on disk, 1,024 to a file, so a build that was stopped,
    or one whose lists changed a little, embeds only what is new."""

    def __init__(self, model, tokenizer, cache: str, revision: str) -> None:
        self.model, self.tokenizer, self.cache = model, tokenizer, cache
        import open_clip
        self.salt = f"{revision}|open_clip {open_clip.__version__}|1\n"
        self.done: dict[bytes, np.ndarray] = {}
        os.makedirs(cache, exist_ok=True)
        for file in sorted(os.listdir(cache)):
            if file.endswith(".npz"):
                with np.load(os.path.join(cache, file), allow_pickle=False) as z:
                    self.done.update(zip((k.tobytes() for k in z["keys"]), z["embeddings"], strict=True))
        log(f"{len(self.done)} names already embedded")

    def key(self, prompt: str) -> bytes:
        return hashlib.sha256((self.salt + prompt).encode()).digest()

    def __call__(self, prompts: list[str], what: str) -> np.ndarray:
        import torch
        keys = [self.key(p) for p in prompts]
        new = [(k, p) for k, p in dict(zip(keys, prompts, strict=True)).items() if k not in self.done]
        for i in range(0, len(new), 1024):
            piece = new[i:i + 1024]
            parts = []
            with torch.no_grad():
                for j in range(0, len(piece), 256):
                    t = self.model.encode_text(self.tokenizer([p for _k, p in piece[j:j + 256]]))
                    parts.append(torch.nn.functional.normalize(t, dim=-1).float().numpy())
            e = np.concatenate(parts).astype(np.float32)
            if e.shape[0] != len(piece) or not np.isfinite(e).all():
                raise SystemExit(f"{what}: the text encoder gave a bad result")
            ids = np.frombuffer(b"".join(k for k, _p in piece), np.uint8).reshape(-1, 32)
            file = os.path.join(self.cache, hashlib.sha256(ids.tobytes()).hexdigest() + ".npz")
            with open(file + ".part", "wb") as f:
                np.savez(f, keys=ids, embeddings=e)
            os.replace(file + ".part", file)
            self.done.update(zip((k for k, _p in piece), e, strict=True))
            log(f"{what} embeddings {min(i + 1024, len(new))}/{len(new)}")
        log(f"{what}: {len(prompts)} names, {len(prompts) - len(new)} already done")
        return np.stack([self.done[k] for k in keys])


# ------------------------------------------------------------------ places
def read_text(src: str, name: str) -> str:
    with open(os.path.join(src, name), encoding="utf-8") as f:
        return f.read()


def load_json(path: str) -> dict:
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def country_indices(path: str, gbif_to_idx: dict[int, list[int]]) -> dict[str, list[int]]:
    """The snapshot's species per country, as indices into the group's own list."""
    out = {}
    for iso, keys in load_json(path).items():
        idx = sorted({i for k in keys for i in gbif_to_idx.get(k, ())})
        if idx:
            out[iso] = idx
    return out


def prompt_for(r: dict[str, str]) -> str:
    """BioCLIP's own form: the taxonomic names, then the common name when there is one."""
    taxa = " ".join(x for x in (r["kingdom"], r["phylum"], r["class"], r["order"], r["family"], r["scientific"]) if x)
    return f"a photo of {taxa} with common name {r['common']}." if r["common"] != r["scientific"] else f"a photo of {taxa}."


def prepare_group(group: str, src: str, out: str, index: dict) -> dict:
    """Everything of a group but its text embeddings: quick, and checked before anything slow starts."""
    with open(os.path.join(src, f"gbif-{group}-species.csv"), newline="", encoding="utf-8") as f:
        rows = [{**r, "code": r["key"]} for r in csv.DictReader(f)]
    with open(os.path.join(src, f"gbif-{group}-english.csv"), newline="", encoding="utf-8") as f:
        english = {r["key"]: r for r in csv.DictReader(f)}
    for r in rows:
        e = english.get(r["key"])
        r["common"], r["aliases"] = (e["common"], e["aliases"]) if e else (r["scientific"], "")
    # The backbone has a few entries that name no species ("Hungarobatrachus spec").
    rows = [r for r in rows if r["scientific"].split()[-1] not in ("spec", "sp", "indet")]
    lo, hi = SOURCE_GROUPS[group]["species"]
    if not lo <= len(rows) <= hi or len({r["code"] for r in rows}) != len(rows):
        raise SystemExit(f"{group}: {len(rows)} species, outside the expected {lo}-{hi} or repeated")
    # It also calls thousands of misspelt, doubtful and extinct names accepted ("Alligator missisipensis"), and each
    # takes probability from the real species. A name nobody has recorded in any country, and that has no English
    # name either, is left out.
    recorded = {k for keys in load_json(os.path.join(src, f"gbif-{group}-countries.json")).values() for k in keys}
    known = [r for r in rows if r["common"] != r["scientific"] or int(r["key"]) in recorded]
    log(f"{group}: {len(rows) - len(known)} names with no record anywhere and no English name left out")
    if len(known) < 0.5 * len(rows):
        raise SystemExit(f"{group}: too many names would be left out; the country lists look wrong")
    rows = known
    lists = country_indices(os.path.join(src, f"gbif-{group}-countries.json"),
                            {int(r["code"]): [i] for i, r in enumerate(rows)})
    iso, lo, hi = SOURCE_GROUPS[group]["country"]
    n = len(lists.get(iso, []))
    log(f"{group}: {len(rows)} species; {len(lists)} countries; " +
        ", ".join(f"{c} {len(lists.get(c, []))}" for c in ("IN", "LK", "GB", "US")))
    if not lo <= n <= hi:
        raise SystemExit(f"{group}: {iso} lists {n} species, outside the expected {lo}-{hi}")
    names = {k: f"{group}_{k}" for k in ("species.csv", "text.npy", "countries.json", "gbif_keys.csv")}
    with open(os.path.join(out, names["species.csv"]), "w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=BIRD_FIELDS, extrasaction="ignore")
        w.writeheader()
        w.writerows(rows)
    with open(os.path.join(out, names["countries.json"]), "w", encoding="utf-8") as f:
        json.dump(lists, f, separators=(",", ":"))
    with open(os.path.join(out, names["gbif_keys.csv"]), "w", encoding="utf-8") as f:
        f.write("gbif_key,index\n" + "".join(f"{r['code']},{i}\n" for i, r in enumerate(rows)))
    return {
        "species": names["species.csv"], "embeddings": names["text.npy"], "country_lists": names["countries.json"],
        "gbif_keys": names["gbif_keys.csv"], "gbif_taxon_keys": index["taxon_keys"][group],
        "source": f"GBIF Backbone Taxonomy, accepted species of {', '.join(n for n, _r in SOURCE_GROUPS[group]['taxa'])}",
        "licence": "CC-BY-4.0 (GBIF Secretariat, GBIF Backbone Taxonomy, doi:10.15468/39omei)",
        "species_count": len(rows), "built": time.strftime("%Y-%m-%d"), "prompt": "a photo of {taxonomy} with common name {common}.",
        "enabled_by_default": group not in OFF_BY_DEFAULT, "_rows": rows,
    }


def build_places(rows: list[dict[str, str]], src: str, out: str) -> dict:
    # 1. the birds' GBIF keys
    with open(os.path.join(src, "gbif-birds-names.csv"), newline="", encoding="utf-8") as f:
        gbif_to_idx = link_birds(rows, [(r["name"], int(r["key"]), r["status"] == "accepted") for r in csv.DictReader(f)])
    key_rows = sorted((k, i) for k, idx in gbif_to_idx.items() for i in idx)
    linked = {i for _k, i in key_rows}
    unmatched = [r["common"] for i, r in enumerate(rows) if i not in linked]
    log(f"birds matched to GBIF: {len(linked) / len(rows):.1%}; unmatched e.g. {unmatched[:15]}")
    if len(linked) < 0.95 * len(rows):
        raise SystemExit("fewer than 95% of the birds matched GBIF names")
    with open(os.path.join(out, "gbif_keys.csv"), "w", encoding="utf-8") as f:
        f.write("gbif_key,index\n" + "".join(f"{k},{i}\n" for k, i in key_rows))

    # 2. per-country lists
    lists = country_indices(os.path.join(src, "gbif-birds-countries.json"), gbif_to_idx)
    sizes = {k: len(v) for k, v in lists.items()}
    log(f"country lists: {len(lists)} countries; IN {sizes.get('IN')}, LK {sizes.get('LK')}, GB {sizes.get('GB')}, "
        f"US {sizes.get('US')}, CO {sizes.get('CO')}")
    # sanity: India has about 1,350 bird species, Colombia about 1,950; a cap near 1,000 means paging failed
    if not (1100 <= sizes.get("IN", 0) <= 2000 and sizes.get("CO", 0) >= 1500 and 300 <= sizes.get("GB", 0) <= 1300):
        raise SystemExit("country lists look wrong (India, Colombia or Britain out of range)")
    # Common birds whose genus changed lately: missing here means the names no longer link up.
    india = {rows[i]["common"] for i in lists["IN"]}
    lost = [b for b in ("Shikra", "Besra", "Little Ringed Plover", "Yellow Bittern", "Cinnamon Bittern", "Black Bittern",
                        "White-rumped Shama", "Jerdon's Bushlark", "Indian Pitta") if b not in india]
    if lost:
        raise SystemExit(f"missing from India's birds: {lost}")
    with open(os.path.join(out, "country_species.json"), "w", encoding="utf-8") as f:
        json.dump(lists, f, separators=(",", ":"))

    # 3. gazetteer: towns of 1,000+ people (GeoNames, CC BY 4.0)
    admin1: dict[str, str] = {}
    for line in read_text(src, "geonames-admin1CodesASCII.txt").splitlines():
        parts = line.split("\t")
        if len(parts) >= 3:
            admin1[parts[0]] = parts[2]
    names: dict[str, str] = {}
    for line in read_text(src, "geonames-countryInfo.txt").splitlines():
        parts = line.split("\t")
        if len(parts) > 4 and not line.startswith("#"):
            names[parts[0]] = parts[4]
    with zipfile.ZipFile(os.path.join(src, "geonames-cities1000.zip")) as z:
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
            "country_names": names,
            "sources": "GBIF.org occurrence data (species per country, GBIF backbone names); GeoNames (CC BY 4.0)"}


# ------------------------------------------------------------------ checks
def cosine(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    a = a / np.linalg.norm(a, axis=-1, keepdims=True)
    b = b / np.linalg.norm(b, axis=-1, keepdims=True)
    return (a * b).sum(-1)


def test_photos(src: str, work: str) -> dict:
    """Unpack the snapshot's test photos and return their report, with each photo's path."""
    dest = os.path.join(work, "testphotos")
    shutil.rmtree(dest, ignore_errors=True)
    with zipfile.ZipFile(os.path.join(src, "testphotos.zip")) as z:
        if any(n.startswith("/") or ".." in n.split("/") for n in z.namelist()):
            raise SystemExit("unsafe path in testphotos.zip")
        z.extractall(dest)
    report = load_json(os.path.join(dest, "photos.json"))
    for p in [*report["parity"], *report["groups"].values()]:
        p["path"] = os.path.join(dest, *p["path"].split("/"))
    return report


def extra_photos(src: str, work: str) -> list[dict]:
    """The router's extra photos, when the snapshot has them."""
    if not os.path.exists(os.path.join(src, "testphotos-extra.zip")):
        return []
    dest = os.path.join(work, "testphotos-extra")
    shutil.rmtree(dest, ignore_errors=True)
    with zipfile.ZipFile(os.path.join(src, "testphotos-extra.zip")) as z:
        if any(n.startswith("/") or ".." in n.split("/") for n in z.namelist()):
            raise SystemExit("unsafe path in testphotos-extra.zip")
        z.extractall(dest)
    with open(os.path.join(dest, "photos.json"), encoding="utf-8") as f:
        photos = json.load(f)
    for p in photos:
        p["path"] = os.path.join(dest, *p["path"].split("/"))
    return photos


def label_photos(report: dict, extra: list[dict], out: str) -> None:
    """Every test photo whose species is known, in <group>/<species>/ folders, as `imai-cli accuracy` reads them."""
    group_of = {v: k for k, v in LABEL_OF.items() if k != "insects"}
    known = [(p["path"], "birds", p["scientific"]) for p in report["parity"]]
    known += [(p["path"], g, p["label"]) for g, p in report["groups"].items() if g != "insects"]
    known += [(p["path"], group_of[p["label"]], p["name"]) for p in extra if p["label"] in group_of]
    for path, group, species in known:
        folder = os.path.join(out, group, species)
        os.makedirs(folder, exist_ok=True)
        shutil.copy(path, folder)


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
    ap.add_argument("--sources", required=True, help="the snapshot folder (tools/get_sources.py)")
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--check-only", action="store_true", help="stop before the slow part")
    ap.add_argument("--work", default="build/modelpack-work")
    ap.add_argument("--groups", default=",".join(GROUPS), help="groups besides birds to build")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    os.makedirs(args.work, exist_ok=True)
    wanted = [g for g in args.groups.split(",") if g]
    if any(g not in GROUPS for g in wanted):
        raise SystemExit(f"unknown group in {wanted}; known: {list(GROUPS)}")
    src = args.sources
    close_network()
    index = check_sources(src)

    import open_clip
    import torch
    from onnxruntime.quantization import QuantType, quantize_dynamic

    from imai.birdid.classifier import Classifier, normalise_rows
    from imai.birdid.detector import DetectorSpec, detect
    from imai.birdid.engine import Engine, EngineConfig, choose_subject
    from imai.birdid.imageprep import clip_input, crop, square_around
    from imai.birdid.runtime import OnnxRunner
    from imai.birdid.taxonomy import Species, Taxonomy

    # 0. the lists: all of them, before any model is loaded
    report = test_photos(src, args.work)
    rows = species_rows(src)
    places = build_places(rows, src, args.out)
    groups = {g: prepare_group(g, src, args.out, index) for g in wanted}

    # 1. detector (tools/export_detector.py says what goes in and comes out)
    det_path = os.path.join(src, DETECTOR)
    det_sess = session(det_path)
    outs = {o.name for o in det_sess.get_outputs()}
    if [i.name for i in det_sess.get_inputs()] != ["images"] or outs != {"boxes", "scores"}:
        raise SystemExit("the detector's input or outputs are not images, boxes and scores")
    size = int(det_sess.get_inputs()[0].shape[-1])
    pad, animal = 114, 0
    spec = DetectorSpec(size, "boxes_scores", "RGB", pad, animal)
    log("detector spec", spec)

    # 2. image encoder: the zoo's ONNX must agree with open_clip's own model, then is shrunk to int8
    enc_path, enc_man = zoo_model(os.path.join(src, "encoder.zip"), args.work)
    int8_path = os.path.join(args.out, "image_encoder.onnx")
    log("quantising the encoder to int8")               # first, while no other model fills the memory
    quantize_dynamic(enc_path, int8_path, weight_type=QuantType.QInt8)
    enc_sess = session(enc_path)
    clip_dir = os.path.join(args.work, "bioclip2")
    os.makedirs(clip_dir, exist_ok=True)
    for n in index["files"]:
        if n.startswith("bioclip2-"):
            dest = os.path.join(clip_dir, n.removeprefix("bioclip2-"))
            if not os.path.exists(dest):
                os.symlink(os.path.abspath(os.path.join(src, n)), dest)
    model, _, preprocess = open_clip.create_model_and_transforms(f"local-dir:{clip_dir}")
    tokenizer = open_clip.get_tokenizer(f"local-dir:{clip_dir}")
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

    del enc_sess
    q_emb = session(int8_path).run(None, {enc_in: ours})[0]
    cq = cosine(onnx_emb, q_emb)
    log("int8 vs fp32:", np.round(cq, 4))
    if cq.min() < 0.97:
        log("int8 drifts too far; shipping the fp32 encoder instead")
        os.replace(enc_path, int8_path)
        encoder_precision = "fp32"
    else:
        encoder_precision = "int8"

    # a second output for finding heads; the first must stay as it was
    before = session(int8_path).run(None, {enc_in: ours})[0]
    add_patches(int8_path, int8_path + ".tmp")
    os.replace(int8_path + ".tmp", int8_path)
    after = session(int8_path).run(None, {enc_in: ours})
    if len(after) != 2 or not np.array_equal(before, after[0]) or after[1].shape[1:] != (257, 1024):
        raise SystemExit("adding the output for heads changed the encoder")

    # 3. the router, on the test photos: a photo sent to the wrong group stops the build here, not hours later
    encode = TextEncoder(model, tokenizer, os.path.join(args.work, "text"),
                         read_text(src, "bioclip2-revision.txt").strip())
    lists = {"birds": rows}
    for g in GROUPS:
        with open(os.path.join(src, f"gbif-{g}-species.csv"), newline="", encoding="utf-8") as f:
            lists[g] = list(csv.DictReader(f))
    router, orders = router_prompts(lists)
    router_labels, order_labels = [lab for lab, _p in router], [o for o, _p in orders]
    router_text = encode([p for _l, p in router], "router")
    order_text = encode([p for _o, p in orders], "insect orders")
    np.save(os.path.join(args.out, "router_text.npy"), router_text.astype(np.float16), allow_pickle=False)
    np.save(os.path.join(args.out, "insect_orders_text.npy"), order_text.astype(np.float16), allow_pickle=False)
    shutil.copy(det_path, os.path.join(args.out, "detector.onnx"))
    det_runner = OnnxRunner(os.path.join(args.out, "detector.onnx"), det_sess.get_inputs()[0].name)
    enc_runner = OnnxRunner(int8_path, enc_in)
    embedder = Classifier(enc_runner, router_text, isize, onnx_mean, onnx_std, logit_scale)
    router_n = normalise_rows(router_text)

    def look(path: str) -> tuple[np.ndarray, list[tuple[str, float]], bool, int]:
        """A photo's embedding, where the router sends it, whether surely, and the animals found."""
        pixels = load_rgb(path, 3000)
        dets = detect(det_runner, pixels, spec, 0.2)
        h, w = pixels.shape[:2]
        if dets:
            region = square_around(choose_subject(dets, None).box, w, h, CROP_PADDING)
        else:                                     # small insects: a crop around the middle
            side = 0.3 * min(w, h)
            region = square_around((w / 2 - side / 2, h / 2 - side / 2, w / 2 + side / 2, h / 2 + side / 2), w, h, 0.0)
        emb = embedder.embed([crop(pixels, region)])
        ranked, sure = route(router_labels, router_n @ emb * logit_scale, bool(dets))
        return emb, ranked, sure, len(dets)

    def place(label: str) -> str:
        return "insect" if label in ("moth", "other insect") else label

    embedded = {}
    wrong = []
    for group, photo in report["groups"].items():
        embedded[group], ranked, sure, found = look(photo["path"])
        want = place(LABEL_OF[group])
        # When the router is unsure the engine scores its first two groups, so either place is fine.
        ok = want == ranked[0][0] or (not sure and want == ranked[1][0])
        if not ok:
            wrong.append(group)
        log(f"{'OK ' if ok else 'XX '} {group} ({photo['file']}, {photo['licence']}): {found} found, routed "
            f"{[(k, round(v, 3)) for k, v in ranked[:3]]}{' (sure)' if sure else ''}")
    if len(wrong) > 1:
        raise SystemExit(f"the router sent these test photos to the wrong group: {wrong}")
    extra = extra_photos(src, args.work)
    label_photos(report, extra, os.path.join(args.work, "testphotos", "labelled"))
    if extra:
        right = bad = 0
        for photo in extra:
            _emb, ranked, sure, _found = look(photo["path"])
            ok = ranked[0][0] == place(photo["label"])
            right += ok
            bad += sure and not ok
            if not ok:
                log(f"XX  {photo['label']} ({photo['name']}): {[(k, round(v, 3)) for k, v in ranked[:2]]}"
                    f"{' (sure)' if sure else ''}")
        log(f"router on {len(extra)} more photos: {right} right, {bad} wrong and sure of it")
        if right < 0.80 * len(extra) or bad > 0.08 * len(extra):
            raise SystemExit("the router does too badly on the extra photos")
    if args.check_only:
        log("checks passed; stopping before the text embeddings (--check-only)")
        return

    # 4. the slow part: every name's text embedding, birds first (as models-v2, so Imai 1.x reads them)
    prompts = [PROMPT.format(**r).replace("  ", " ") for r in rows]
    text = encode(prompts, "birds")
    shutil.copy(os.path.join(src, BIRDS), os.path.join(args.out, "species.csv"))
    np.save(os.path.join(args.out, "species_text.npy"), text.astype(np.float16), allow_pickle=False)
    for g, info in groups.items():
        info["_text"] = encode([prompt_for(r) for r in info["_rows"]], g)
        np.save(os.path.join(args.out, info["embeddings"]), info["_text"].astype(np.float16), allow_pickle=False)

    # 5. end-to-end check through Imai's own engine code: birds as Imai 1.x, then each group's names
    taxonomy = Taxonomy(Species(**{k: v for k, v in r.items() if k != "aliases"}) for r in rows)
    clf = Classifier(enc_runner, text, isize, onnx_mean, onnx_std, logit_scale)
    engine = Engine(taxonomy, clf, det_runner, EngineConfig(crop_padding=CROP_PADDING), spec)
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
    named = 0
    checked = 0
    for group, photo in report["groups"].items():
        if group == "insects":
            best = [(o, round(p, 3)) for o, p in by_label(order_labels, normalise_rows(order_text) @ embedded[group] * logit_scale)[:3]]
            ok = photo["label"] == best[0][0]
            named += ok
            checked += 1
            log(f"{'OK ' if ok else 'XX '} {group}: {photo['label']}, orders {best}")
            continue
        if group == "birds":
            table, labels_ = text, [r["scientific"] for r in rows]
        elif group in groups:
            table, labels_ = groups[group]["_text"], [r["scientific"] for r in groups[group]["_rows"]]
        else:
            continue
        p = softmax(normalise_rows(table) @ embedded[group] * logit_scale)
        best = [(labels_[i], round(float(p[i]), 3)) for i in np.argsort(-p)[:3]]
        ok = photo["label"] in [n for n, _p in best]
        named += ok
        checked += 1
        log(f"{'OK ' if ok else 'XX '} {group}: {photo['label']}, top 3 {best}")
    if named < (checked + 1) // 2:
        raise SystemExit(f"only {named}/{checked} group test photos named in the top 3")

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
                  "std": list(onnx_std), "logit_scale": logit_scale, "precision": encoder_precision,
                  "patches": PATCHES}
    detector = {"file": "detector.onnx", "input": det_sess.get_inputs()[0].name, "size": size, "layout": spec.layout,
                "channels": spec.channels, "pad": pad, "animal_class": animal}
    built = time.strftime("%Y-%m-%d")
    packs: dict = {
        "shared": {"encoder": classifier, "detector": detector, "gazetteer": "places.csv",
                   "country_names": places["country_names"], "files": entries(shared_files),
                   "sources": {"detector": DETECTOR_SOURCE,
                               "image_encoder": f"bioclip-2 (MIT), zenodo {ZENODO_RECORD}, quantised {encoder_precision}",
                               "gazetteer": "GeoNames cities1000 (CC BY 4.0)"}},
        "router": {"labels": router_labels, "prompts": [p for _l, p in router], "embeddings": "router_text.npy",
                   "insect_orders": order_labels,
                   "insect_order_names": ["Butterflies and moths" if o == "Lepidoptera" else INSECT_ORDERS[o][0]
                                          for o in order_labels],
                   "insect_order_embeddings": "insect_orders_text.npy", "files": entries(router_files)},
        "birds": {"species": "species.csv", "embeddings": "species_text.npy", "country_lists": "country_species.json",
                  "gbif_keys": "gbif_keys.csv", "gbif_taxon_keys": [212], "source": "AviList, living species, with eBird's English names and codes",
                  "licence": "CC-BY-4.0 (AviList Core Team, AviList: The Global Avian Checklist, avilist.org)",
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
        "sources": {"detector": DETECTOR_SOURCE,
                    "image_encoder": f"bioclip-2 (MIT), zenodo {ZENODO_RECORD}, quantised {encoder_precision}",
                    "text": "imageomics/bioclip-2 text encoder via open_clip", "species": "AviList (CC BY 4.0)"},
        "files": files,
        "built_from": {"tag": index["tag"], "made": index["made"]},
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
