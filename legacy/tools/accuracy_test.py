# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""How well does Imai name the birds? Run on a folder of RAWs sorted by hand into species folders.

    photos/
      Indian Pitta/        DSC_0001.NEF ...
      Oriental Magpie-Robin/
      Unknown/             birds you could not name (shown, not scored)
      No bird/             frames without a bird (scored: Imai should say "no bird")

    python tools/accuracy_test.py --photos photos --out report [--pack <model folder>] [--download]

Reads the photos only. Writes report.md, results.csv and summary.json to --out, which must not be inside --photos.
"""
from __future__ import annotations

import argparse
import csv
import json
import os
import statistics
import sys
import time
from collections import Counter
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))

from imai.birdid.engine import Engine, Result  # noqa: E402
from imai.birdid.taxonomy import Taxonomy, normalise  # noqa: E402
from imai.rawfile import RAW_EXTENSIONS  # noqa: E402

UNKNOWN, NO_BIRD = "unknown", "no bird"


@dataclass
class Item:
    path: str
    folder: str
    truth: int | None          # species index, or None for Unknown / No bird / unmatched
    kind: str                  # "species", "unknown", "no bird", "unmatched"


@dataclass
class Row:
    item: Item
    status: str
    guesses: list[tuple[int, str, float]] = field(default_factory=list)
    found_by: str = ""
    ms: float = 0.0
    error: str = ""
    place_list: str = ""                                                  # the list used for this photo, if any
    world: list[tuple[int, str, float]] = field(default_factory=list)    # guesses with no place, for comparison
    world_status: str = ""


def collect(photos: str, taxonomy: Taxonomy) -> tuple[list[Item], dict[str, str]]:
    """Every RAW under each top-level folder, with the folder matched to a species. Returns (items, folder notes)."""
    items: list[Item] = []
    notes: dict[str, str] = {}
    for folder in sorted(os.listdir(photos)):
        d = os.path.join(photos, folder)
        if not os.path.isdir(d):
            continue
        key = normalise(folder)
        if key in (UNKNOWN, "unidentified", "unknown bird"):
            kind, truth = "unknown", None
        elif key in (NO_BIRD, "no birds", "empty", "nobird"):
            kind, truth = "no bird", None
        else:
            truth = taxonomy.find(folder)
            kind = "species" if truth is not None else "unmatched"
            notes[folder] = taxonomy.species[truth].common if truth is not None else "NOT FOUND in the species list"
        for root, _dirs, files in os.walk(d):
            for f in sorted(files):
                if os.path.splitext(f)[1].lower() in RAW_EXTENSIONS:
                    items.append(Item(os.path.join(root, f), folder, truth, kind))
    return items, notes


Loader = Callable[[str], tuple[object, tuple[float, float] | None, tuple[float, float] | None]]
PriorFor = Callable[[tuple[float, float] | None], tuple[object | None, str]]    # photo GPS -> (prior, list name)


def _g(r: Result) -> list[tuple[int, str, float]]:
    return [(g.index, g.species.common, g.probability) for g in r.guesses]


def evaluate(engine: Engine, items: Iterable[Item], load: Loader,
             progress: Callable[[int, Row], None] | None = None, prior_for: PriorFor | None = None) -> list[Row]:
    rows = []
    for n, it in enumerate(items, 1):
        t = time.perf_counter()
        try:
            pixels, focus, gps = load(it.path)
            prior, list_name = prior_for(gps) if prior_for else (None, "")
            r: Result = engine.identify(pixels, focus, prior=prior)  # type: ignore[arg-type]
            row = Row(it, r.status, _g(r), r.found_by, place_list=list_name)
            if prior is not None and r.embedding is not None:
                w = engine.score(r.embedding)
                row.world, row.world_status = _g(w), (r.status if r.found_by == "focus point" else w.status)
        except Exception as ex:  # noqa: BLE001 - one unreadable file must not stop the test
            row = Row(it, "error", error=f"{type(ex).__name__}: {ex}")
        row.ms = (time.perf_counter() - t) * 1000
        rows.append(row)
        if progress:
            progress(n, row)
    return rows


def pct(a: int, b: int) -> str:
    return f"{100 * a / b:.0f}% ({a}/{b})" if b else "-"


def summarise(rows: list[Row]) -> dict[str, object]:
    out = _summary(rows)
    if any(r.world for r in rows):           # the same photos scored with no place at all
        world = [Row(r.item, r.world_status or r.status, r.world or r.guesses, r.found_by, r.ms, r.error) for r in rows]
        ws = _summary(world)
        out["without_place"] = {k: ws[k] for k in ("top1", "top3", "sorted_automatically",
                                                   "correct_when_sorted_automatically")}
    out["place_lists"] = dict(Counter(r.place_list for r in rows if r.place_list))
    return out


def _summary(rows: list[Row]) -> dict[str, object]:
    sp = [r for r in rows if r.item.kind == "species" and r.status != "error"]
    top1 = sum(1 for r in sp if r.guesses and r.guesses[0][0] == r.item.truth)
    top3 = sum(1 for r in sp if any(g[0] == r.item.truth for g in r.guesses[:3]))
    auto = [r for r in sp if r.status == "identified"]
    auto_right = sum(1 for r in auto if r.guesses[0][0] == r.item.truth)
    missed = sum(1 for r in sp if r.status == "no_bird")
    nb = [r for r in rows if r.item.kind == "no bird" and r.status != "error"]
    nb_right = sum(1 for r in nb if r.status == "no_bird")
    times = [r.ms for r in rows if r.status != "error"]
    per_species: dict[str, list[int]] = {}
    for r in sp:
        s = per_species.setdefault(r.item.folder, [0, 0])
        s[0] += bool(r.guesses and r.guesses[0][0] == r.item.truth)
        s[1] += 1
    return {
        "photos": len(rows), "errors": sum(1 for r in rows if r.status == "error"),
        "scored_bird_photos": len(sp),
        "top1": pct(top1, len(sp)), "top3": pct(top3, len(sp)),
        "sorted_automatically": pct(len(auto), len(sp)),
        "correct_when_sorted_automatically": pct(auto_right, len(auto)),
        "sent_to_check_these": pct(sum(1 for r in sp if r.status == "check"), len(sp)),
        "bird_missed": pct(missed, len(sp)),
        "no_bird_recognised": pct(nb_right, len(nb)),
        "ms_median": round(statistics.median(times)) if times else None,
        "ms_mean": round(statistics.fmean(times)) if times else None,
        "per_species_top1": {k: f"{v[0]}/{v[1]}" for k, v in sorted(per_species.items())},
        "statuses": dict(Counter(r.status for r in rows)),
    }


def write_report(out: str, rows: list[Row], summary: dict[str, object], notes: dict[str, str], info: dict[str, str]) -> None:
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "summary.json"), "w", encoding="utf-8") as f:
        json.dump({"info": info, "summary": summary, "folders": notes}, f, indent=1)
    with open(os.path.join(out, "results.csv"), "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["file", "folder", "kind", "status", "found_by", "guess1", "p1", "guess2", "p2", "guess3", "p3",
                     "correct_top1", "ms", "error"])
        for r in rows:
            g = [x for gg in r.guesses[:3] for x in (gg[1], f"{gg[2]:.3f}")] + [""] * (6 - 2 * len(r.guesses[:3]))
            ok = "" if r.item.truth is None else int(bool(r.guesses) and r.guesses[0][0] == r.item.truth)
            w.writerow([os.path.basename(r.item.path), r.item.folder, r.item.kind, r.status, r.found_by, *g, ok,
                        f"{r.ms:.0f}", r.error])
    s = summary
    lines = ["# Imai bird ID: accuracy test", "",
             *(f"- {k}: {v}" for k, v in info.items()), "",
             "| Measure | Result |", "|---|---|",
             f"| First guess right | {s['top1']} |", f"| Right bird in the top 3 | {s['top3']} |",
             f"| Sorted without asking | {s['sorted_automatically']} |",
             f"| ... and right when sorted without asking | {s['correct_when_sorted_automatically']} |",
             f"| Sent to *Check these* | {s['sent_to_check_these']} |",
             f"| Bird missed (said no bird) | {s['bird_missed']} |",
             f"| *No bird* frames recognised | {s['no_bird_recognised']} |",
             f"| Time per photo (median / mean) | {s['ms_median']} / {s['ms_mean']} ms |",
             f"| Unreadable files | {s['errors']} |", "",
             *(["## Without the place list (whole world)", "", "| Measure | Result |", "|---|---|",
                *(f"| {k.replace('_', ' ')} | {v} |" for k, v in s["without_place"].items()), ""]  # type: ignore[attr-defined]
               if "without_place" in s else []),
             *(["## Place lists used", "", *(f"- {k}: {v} photos" for k, v in s["place_lists"].items()), ""]  # type: ignore[attr-defined]
               if s.get("place_lists") else []),
             "## Folders", "", *(f"- {k} → {v}" for k, v in notes.items()), "",
             "## Per species (first guess right)", "",
             *(f"- {k}: {v}" for k, v in s["per_species_top1"].items()), "",  # type: ignore[attr-defined]
             "## Wrong first guesses", ""]
    for r in rows:
        if r.item.kind == "species" and r.guesses and r.guesses[0][0] != r.item.truth:
            lines.append(f"- {os.path.basename(r.item.path)} ({r.item.folder}): "
                         + ", ".join(f"{n} {p:.0%}" for _i, n, p in r.guesses) + f" [{r.status}]")
    with open(os.path.join(out, "report.md"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")


def make_prior_for(p: object, engine: Engine, place_text: str | None, online: bool, cache: str) -> PriorFor:
    """Typed place for every photo, or each photo's own GPS. Nearby GBIF records if online, else the country list."""
    from imai.birdid import lists

    pk = p  # Pack, typed loosely to keep this tool importable without onnxruntime
    gaz = pk.gazetteer()  # type: ignore[attr-defined]
    countries = pk.country_lists()  # type: ignore[attr-defined]
    names = pk.country_names()  # type: ignore[attr-defined]
    keys = pk.gbif_keys() if online else {}  # type: ignore[attr-defined]
    fixed = None
    if place_text:
        hits = gaz.search(place_text)
        if not hits:
            raise SystemExit(f"place not found: {place_text}")
        fixed = hits[0]
        print("place:", fixed.label)
    memo: dict[tuple[float, float], tuple[object | None, str]] = {}

    def prior_for(gps: tuple[float, float] | None) -> tuple[object | None, str]:
        if fixed is not None:
            lat, lon, country = fixed.lat, fixed.lon, fixed.country
        elif gps is not None:
            near, _km = gaz.nearest(*gps)
            lat, lon, country = gps[0], gps[1], near.country
        else:
            return None, ""
        key = (round(lat, 1), round(lon, 1))
        if key not in memo:
            sl = lists.nearby_list(lat, lon, keys, cache) if online else None
            sl = sl or lists.country_list(countries, country, names.get(country, ""))
            memo[key] = (lists.place_prior(len(engine.taxonomy), sl), sl.name if sl else "")
        return memo[key]
    return prior_for


def _inside(child: str, parent: str) -> bool:
    c, p = os.path.normcase(os.path.realpath(child)), os.path.normcase(os.path.realpath(parent))
    return c == p or c.startswith(p.rstrip("\\/") + os.sep)


def main() -> None:
    from imai.birdid import pack as packmod
    from imai.birdid import photo

    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--photos", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--pack", default=packmod.default_models_dir())
    ap.add_argument("--download", action="store_true", help="download the model pack if it is missing")
    ap.add_argument("--cpu", action="store_true", help="do not use the GPU")
    ap.add_argument("--place", help="where the photos were taken, e.g. 'Valparai' or '10.32, 76.95' "
                                    "(otherwise each photo's GPS is used, if it has any)")
    ap.add_argument("--online", action="store_true", help="also ask GBIF for birds recorded within 100 km")
    args = ap.parse_args()
    if _inside(args.out, args.photos):
        raise SystemExit("--out must not be inside --photos (the photo folder is never written to)")
    try:
        p = packmod.Pack.load(args.pack)
    except packmod.PackError:
        if not args.download:
            raise
        print("downloading the model pack to", args.pack)
        p = packmod.download(args.pack, progress=lambda d, t, n: print(f"\r{d / 1e6:.0f}/{t / 1e6:.0f} MB {n}   ",
                                                                         end="", flush=True))
        print()
    t0 = time.perf_counter()
    engine = p.engine(allow_gpu=not args.cpu)
    load_s = time.perf_counter() - t0
    items, notes = collect(args.photos, engine.taxonomy)
    print(f"{len(items)} photos in {len(notes)} species folders (+ Unknown / No bird); models loaded in {load_s:.1f} s")
    for k, v in notes.items():
        print(f"  {k} -> {v}")

    def load(path: str) -> tuple[object, tuple[float, float] | None, tuple[float, float] | None]:
        ph = photo.load(path)
        return ph.pixels, ph.focus, ph.gps

    prior_for = None
    if p.has_places:
        prior_for = make_prior_for(p, engine, args.place, args.online, os.path.join(args.pack, "lists-cache"))

    def show(n: int, r: Row) -> None:
        best = f"{r.guesses[0][1]} {r.guesses[0][2]:.0%}" if r.guesses else r.error
        print(f"[{n}/{len(items)}] {r.item.folder}/{os.path.basename(r.item.path)}: {r.status} {best} ({r.ms:.0f} ms)")

    rows = evaluate(engine, items, load, show, prior_for)
    providers = getattr(engine.classifier.runner, "providers", ["?"])
    info = {"pack": p.version, "species in list": str(len(engine.taxonomy)), "hardware": ", ".join(providers),
            "date": time.strftime("%Y-%m-%d %H:%M"),
            "place": args.place or ("photo GPS" if prior_for else "none (this pack has no place lists)"),
            "nearby records": "GBIF, online" if args.online else "off (country list only)"}
    summary = summarise(rows)
    write_report(args.out, rows, summary, notes, info)
    print(json.dumps(summary, indent=1))
    print("report written to", os.path.join(args.out, "report.md"))


if __name__ == "__main__":
    main()
