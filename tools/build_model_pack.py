# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Build Imai's bird-ID model pack. Runs in CI (.github/workflows/models.yml), not on users' machines.

Inputs (all downloaded, all permissively licensed):
  * MegaDetector V6 MIT YOLOv9-compact (MIT, Microsoft AI for Good Lab), ONNX, from the SPARROW model zoo on Zenodo
  * BioCLIP 2 image encoder (MIT, Imageomics Institute), ONNX, from the same zoo
  * BioCLIP 2 text encoder via open_clip (hf-hub:imageomics/bioclip-2), used here only to embed species names
  * the eBird taxonomy (species rows only), from the eBird API

Output folder: manifest.json, detector.onnx, image_encoder.onnx, species.csv, species_text.npy, LICENCES.txt.
Every step checks its own result; the build fails rather than ship a pack that does not agree with the originals.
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

# Public-domain / freely licensed test photos (Wikimedia Commons), with the expected eBird species.
TEST_PHOTOS = [
    ("https://commons.wikimedia.org/wiki/Special:FilePath/Eopsaltria_australis_-_Mogo_Campground.jpg",
     "Eastern Yellow Robin"),
    ("https://commons.wikimedia.org/wiki/Special:FilePath/Bald_Eagle_Portrait.jpg", "Bald Eagle"),
    ("https://commons.wikimedia.org/wiki/Special:FilePath/Alcedo_atthis_2_(Lukasz_Lukasik).jpg", "Common Kingfisher"),
    ("https://commons.wikimedia.org/wiki/Special:FilePath/Passer_domesticus_male_(15).jpg", "House Sparrow"),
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


def text_embeddings(rows: list[dict[str, str]], model, tokenizer) -> tuple[np.ndarray, list[str]]:
    import torch
    prompts = [PROMPT.format(**r).replace("  ", " ") for r in rows]
    out = []
    with torch.no_grad():
        for i in range(0, len(prompts), 256):
            t = model.encode_text(tokenizer(prompts[i:i + 256]))
            out.append(torch.nn.functional.normalize(t, dim=-1).float().numpy())
            if i % 2560 == 0:
                log(f"text embeddings {i}/{len(prompts)}")
    return np.concatenate(out).astype(np.float32), prompts


# ------------------------------------------------------------------ places
GBIF = "https://api.gbif.org/v1"
GBIF_BACKBONE = "d7dddbf4-2cf0-4f39-9b2a-bb099caae36c"
GEONAMES = "https://download.geonames.org/export/dump/"


def gbif_json(path: str) -> dict:
    for attempt in range(5):
        try:
            return json.loads(fetch(GBIF + path, 120))
        except Exception as ex:  # noqa: BLE001 - GBIF is busy now and then: retry, then give up loudly
            if attempt == 4:
                raise
            log("GBIF retry", path[:80], ex)
            time.sleep(10 * (attempt + 1))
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
    countries = gbif_json("/enumeration/country")
    lists: dict[str, list[int]] = {}
    for c in countries:
        iso = c.get("iso2")
        if not iso:
            continue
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


def test_images() -> list[tuple[np.ndarray, str]]:
    from PIL import Image
    got = []
    for url, name in TEST_PHOTOS:
        try:
            data = b""
            for attempt in range(4):                        # Wikimedia rate-limits bursts (HTTP 429)
                try:
                    data = fetch(url, 120)
                    break
                except urllib.error.HTTPError as ex:
                    if ex.code != 429 or attempt == 3:
                        raise
                    time.sleep(15 * (attempt + 1))
            im = Image.open(io.BytesIO(data)).convert("RGB")
            im.thumbnail((2000, 2000))
            got.append((np.asarray(im), name))
        except Exception as ex:  # noqa: BLE001 - a missing test photo is reported, not fatal
            log("test photo unavailable:", url, ex)
    if len(got) < 2:
        raise SystemExit("fewer than two test photos could be downloaded")
    return got


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--work", default="build/modelpack-work")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    os.makedirs(args.work, exist_ok=True)

    import open_clip
    import torch
    from onnxruntime.quantization import QuantType, quantize_dynamic

    from imai.birdid.classifier import Classifier
    from imai.birdid.detector import DetectorSpec
    from imai.birdid.engine import Engine, EngineConfig
    from imai.birdid.imageprep import clip_input
    from imai.birdid.runtime import OnnxRunner
    from imai.birdid.taxonomy import Species, Taxonomy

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

    photos = test_images()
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

    # 3. species and their text embeddings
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

    # 4. end-to-end check through Imai's own engine code
    taxonomy = Taxonomy(Species(**r) for r in rows)
    clf = Classifier(OnnxRunner(int8_path, enc_in), text, isize, onnx_mean, onnx_std, logit_scale)
    engine = Engine(taxonomy, clf, OnnxRunner(os.path.join(args.out, "detector.onnx"), det_sess.get_inputs()[0].name),
                    EngineConfig(), spec)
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

    # 6. manifest last
    files = {}
    for name in ("detector.onnx", "image_encoder.onnx", "species.csv", "species_text.npy", "places.csv",
                 "country_species.json", "gbif_keys.csv"):
        p = os.path.join(args.out, name)
        files[name] = {"sha256": sha256(p), "bytes": os.path.getsize(p)}
    manifest = {
        "format": 1, "version": args.version, "built": time.strftime("%Y-%m-%d"),
        "classifier": {"file": "image_encoder.onnx", "input": enc_in, "size": isize, "mean": list(onnx_mean),
                       "std": list(onnx_std), "logit_scale": logit_scale, "precision": encoder_precision},
        "text": {"species": "species.csv", "embeddings": "species_text.npy", "prompt": PROMPT,
                 "species_count": len(rows)},
        "detector": {"file": "detector.onnx", "input": det_sess.get_inputs()[0].name, "size": size, "layout": "e2e",
                     "channels": spec.channels, "pad": pad, "animal_class": animal},
        "places": places,
        "sources": {"detector": f"MDV6-mit-yolov9-c (MIT), zenodo {ZENODO_RECORD}",
                    "image_encoder": f"bioclip-2 (MIT), zenodo {ZENODO_RECORD}, quantised {encoder_precision}",
                    "text": "imageomics/bioclip-2 text encoder via open_clip", "species": "eBird taxonomy (species)"},
        "files": files,
    }
    with open(os.path.join(args.out, "manifest.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=1)
    from imai.birdid.pack import Pack
    Pack.load(args.out, verify_hashes=True)
    log("pack ready:", json.dumps({k: v["bytes"] for k, v in files.items()}))
    with open(os.path.join(args.out, "prompts-sample.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(prompts[:20]))


if __name__ == "__main__":
    main()
