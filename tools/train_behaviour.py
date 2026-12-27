# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Learn what an animal does from the search model's numbers, and write tools/behaviour.json.

  python tools/train_behaviour.py <photos> <the original model's file> [--out tools/behaviour.json]

<photos> has a folder for each behaviour and "plain", with photos.json naming each photo's author. One set of
weights (512 numbers and a bias) for each behaviour. Photographers are kept apart between learning and testing, and
the limit is set so that few photos of anything else are called by a behaviour's name: a missed tag costs less than
a wrong one. Behaviours that cannot be told well enough are left out.
"""
from __future__ import annotations

import argparse
import json
import os

import numpy as np
import open_clip
import torch
from build_search_model import ARCH, sha256, whole
from sklearn.linear_model import LogisticRegression
from sklearn.model_selection import GroupKFold

KINDS = ["flight", "feeding", "young", "fighting"]
SAYS = {"flight": ["a bird in flight", "a bird flying with its wings spread"],
        "feeding": ["an animal eating", "a bird with food in its beak", "a predator with its prey"],
        "young": ["a mother with her young", "a bird feeding its chicks", "an animal with its baby"],
        "fighting": ["two animals fighting", "birds fighting"]}
ANIMAL = ["a bird", "a wild mammal", "a wild animal", "birds", "a flock of birds"]
OTHER = ["a landscape", "a building", "a painting", "a statue", "an old drawing", "people", "a man", "a boat",
         "a stamp", "a museum object", "an insect", "a spider", "a pet at home", "a frog"]
WRONG = 0.03          # of the photos of anything else
LEAST = 0.40          # of its own photos a behaviour must find, or it is left out
FOLDS, ROUNDS = 5, 4


def numbers(clip, folder: str, rows: list[dict]) -> np.ndarray:
    out = []
    with torch.no_grad():
        for i in range(0, len(rows), 32):
            x = np.stack([whole(os.path.join(folder, r["kind"], r["name"])) for r in rows[i:i + 32]])
            out.append(torch.nn.functional.normalize(clip.encode_image(torch.tensor(x)), dim=-1).numpy())
    return np.concatenate(out)


def fit(x: np.ndarray, y: np.ndarray, c: float) -> LogisticRegression:
    return LogisticRegression(C=c, max_iter=3000, class_weight="balanced").fit(x, y)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("photos")
    ap.add_argument("model")
    ap.add_argument("--out", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "behaviour.json"))
    a = ap.parse_args()
    print("model sha256", sha256(a.model))
    with open(os.path.join(a.photos, "photos.json"), encoding="utf-8") as f:
        rows = [r for r in json.load(f) if os.path.exists(os.path.join(a.photos, r["kind"], r["name"]))]
    kind = np.array([r["kind"] for r in rows])
    ids = {n: i for i, n in enumerate(sorted({r["author"] for r in rows}))}
    group = np.array([ids[r["author"]] for r in rows])
    print({k: int((kind == k).sum()) for k in [*KINDS, "plain"]}, len(ids), "photographers")
    clip = open_clip.create_model(ARCH, pretrained=a.model).eval()
    tok = open_clip.get_tokenizer(ARCH)
    x = numbers(clip, a.photos, rows)

    def fits_best(says: list[str]) -> np.ndarray:
        with torch.no_grad():
            t = torch.nn.functional.normalize(clip.encode_text(tok([f"a photo of {s}" for s in says])), dim=-1)
        return (x @ t.numpy().T).max(1)

    # The categories of Commons also hold landscapes, statues and dinners.
    animal = fits_best(ANIMAL) > fits_best(OTHER)
    for k in [*KINDS, "plain"]:
        print("not wild animals:", k, [r["file"][:40] for r, w in zip(rows, animal, strict=True) if not w and r["kind"] == k])
    rows = [r for r, w in zip(rows, animal, strict=True) if w]
    x, kind, group = x[animal], kind[animal], group[animal]
    print("kept", {k: int((kind == k).sum()) for k in [*KINDS, "plain"]})
    doing = {}
    for k in KINDS:
        own = kind == k
        fits = fits_best(SAYS[k])
        # A bird that eats may also fly: photos labelled otherwise that fit this too are neither. Only for flight,
        # the one behaviour the words alone tell well (0.96 of 1; fighting 0.53, no better than a coin).
        both = ~own & (kind != "plain") & (fits > np.median(fits[own])) & (k == "flight")
        use = ~both
        best = None
        for c in (0.3, 1.0, 3.0, 10.0):
            score = np.zeros(len(rows))
            for r in range(ROUNDS):
                cv = GroupKFold(FOLDS, shuffle=True, random_state=r)
                for tr, te in cv.split(x, own, group):
                    tr = tr[use[tr]]
                    m = fit(x[tr], own[tr], c)
                    score[te] += m.decision_function(x[te]) / np.linalg.norm(m.coef_) / ROUNDS
            limit = np.quantile(score[use & ~own], 1 - WRONG)
            found = float((score[own] > limit).mean())
            if best is None or found > best[0] + 0.01:
                best = (found, c, limit, score)
        found, c, limit, score = best
        plain = float((score[kind == "plain"] > limit).mean())
        print(f"{k}: finds {found:.0%} of its own; wrongly in {WRONG:.0%} of the others, {plain:.1%} of plain photos "
              f"(C {c}, {int(both.sum())} left out as both)")
        for i in np.argsort(-score)[:60]:
            if use[i] and not own[i] and score[i] > limit:
                print("   wrongly:", kind[i], rows[i]["file"][:80])
        if found < LEAST:
            print("   left out")
            continue
        m = fit(x[use], own[use], c)
        n = np.linalg.norm(m.coef_)
        doing[k] = {"bias": round(float(m.intercept_[0] / n - limit), 5),
                    "weights": [round(float(v), 5) for v in m.coef_[0] / n]}
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump({"about": "Made by tools/train_behaviour.py; see there.", "doing": doing}, f)
    print("behaviour.json", json.dumps(doing, separators=(",", ":")))


if __name__ == "__main__":
    main()
