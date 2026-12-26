# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Is behaviour told better from the animal itself than from the whole photo? Prints numbers only.

  python tools/research/try_crop.py <photos> <clip model> <model pack>
"""
from __future__ import annotations

import json
import os
import sys

import numpy as np
import open_clip
import torch
from PIL import Image
from sklearn.linear_model import LogisticRegression
from sklearn.model_selection import GroupKFold

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [os.path.join(HERE, ".."), os.path.join(HERE, "..", "..", "legacy")]
from build_search_model import ARCH, SIZE  # noqa: E402
from imai.birdid.detector import DetectorSpec, detect  # noqa: E402
from imai.birdid.runtime import OnnxRunner  # noqa: E402

KINDS = ["flight", "feeding", "young", "fighting"]


def prepared(img: Image.Image) -> np.ndarray:
    x = np.asarray(img.resize((SIZE, SIZE), Image.Resampling.BICUBIC), np.float32) / 255
    return ((x - open_clip.OPENAI_DATASET_MEAN) / open_clip.OPENAI_DATASET_STD).astype(np.float32).transpose(2, 0, 1)


def around(img: Image.Image, b: tuple, room: float) -> Image.Image:
    side = max(b[2] - b[0], b[3] - b[1]) * (1 + 2 * room)
    cx, cy = (b[0] + b[2]) / 2, (b[1] + b[3]) / 2
    w, h = min(side, img.width), min(side, img.height)
    x, y = min(max(cx - w / 2, 0), img.width - w), min(max(cy - h / 2, 0), img.height - h)
    return img.crop((round(x), round(y), round(x + w), round(y + h)))


def main() -> None:
    folder, model, pack = sys.argv[1:4]
    with open(os.path.join(folder, "photos.json"), encoding="utf-8") as f:
        rows = [r for r in json.load(f) if os.path.exists(os.path.join(folder, r["kind"], r["name"]))]
    run = OnnxRunner(os.path.join(pack, "detector.onnx"), "images", allow_gpu=False)
    spec = DetectorSpec(size=640, layout="boxes_scores")
    inputs: dict[str, list] = {"whole": [], "animal": [], "all": []}
    kept = []
    for r in rows:
        img = Image.open(os.path.join(folder, r["kind"], r["name"])).convert("RGB")
        found = [d for d in detect(run, np.asarray(img), spec) if d.score >= 0.3]
        if not found:
            continue
        kept.append(r | {"n": len(found)})
        boxes = np.array([d.box for d in found])
        union = (*boxes[:, :2].min(0), *boxes[:, 2:].max(0))
        inputs["whole"].append(prepared(img))
        inputs["animal"].append(prepared(around(img, found[0].box, 0.15)))
        inputs["all"].append(prepared(around(img, union, 0.1)))
    print(len(kept), "of", len(rows), "with an animal")
    clip = open_clip.create_model(ARCH, pretrained=model).eval()
    x = {}
    with torch.no_grad():
        for k, v in inputs.items():
            x[k] = np.concatenate([torch.nn.functional.normalize(clip.encode_image(torch.tensor(np.stack(v[i:i + 32]))), dim=-1)
                                   .numpy() for i in range(0, len(v), 32)])
    np.savez(os.path.join(folder, "numbers.npz"), **x)
    with open(os.path.join(folder, "kept.json"), "w", encoding="utf-8") as f:
        json.dump(kept, f, ensure_ascii=False)
    kind = np.array([r["kind"] for r in kept])
    people = {n: i for i, n in enumerate(sorted({r["author"] for r in kept}))}
    group = np.array([people[r["author"]] for r in kept])
    print({k: int((kind == k).sum()) for k in [*KINDS, "plain"]}, len(people), "photographers")
    sets = {"whole": x["whole"], "animal": x["animal"], "all": x["all"], "whole+animal": np.hstack([x["whole"], x["animal"]]),
            "whole+all": np.hstack([x["whole"], x["all"]]), "three": np.hstack(list(x.values()))}
    for name, v in sets.items():
        line = []
        for k in KINDS:
            own = kind == k
            top = 0.0
            for c in (0.3, 1.0, 3.0):
                score = np.zeros(len(kept))
                for r in range(3):
                    for tr, te in GroupKFold(5, shuffle=True, random_state=r).split(v, own, group):
                        score[te] += LogisticRegression(C=c, max_iter=3000, class_weight="balanced").fit(
                            v[tr], own[tr]).decision_function(v[te])
                plain = np.quantile(score[kind == "plain"], 0.97)
                rest = np.quantile(score[~own], 0.95)
                top = max(top, float((score[own] > max(plain, rest)).mean()))
            line.append(f"{k} {top:.0%}")
        print(f"{name}: finds, with 3% wrong of plain and 5% of all others:", ", ".join(line), flush=True)


if __name__ == "__main__":
    main()
