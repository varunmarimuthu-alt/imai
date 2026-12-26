# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Which search model understands what animals do, and how well can behaviour be told? Prints numbers only.

  python tools/research/try_search.py <photos> <clip folder>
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
from sklearn.metrics import average_precision_score, roc_auc_score
from sklearn.model_selection import GroupKFold

KINDS = ["flight", "feeding", "young", "fighting"]
PROMPTS = {
    "flight": ["a bird in flight", "a bird flying with its wings spread"],
    "feeding": ["an animal eating", "a bird with food in its beak", "a predator with its prey"],
    "young": ["a mother with her young", "a bird feeding its chicks", "an animal with its baby"],
    "fighting": ["two animals fighting", "birds fighting"],
}
PLAIN = ["a bird perched on a branch", "a portrait of an animal", "an animal standing"]


def squash(img: Image.Image, n: int) -> Image.Image:
    return img.resize((n, n), Image.Resampling.BICUBIC)


def pad(img: Image.Image, n: int) -> Image.Image:
    w, h = img.size
    s = max(w, h)
    out = Image.new("RGB", (s, s), (124, 117, 104))
    out.paste(img, ((s - w) // 2, (s - h) // 2))
    return out.resize((n, n), Image.Resampling.BICUBIC)


def crop(img: Image.Image, n: int) -> Image.Image:
    w, h = img.size
    s = min(w, h)
    return img.crop(((w - s) // 2, (h - s) // 2, (w + s) // 2, (h + s) // 2)).resize((n, n), Image.Resampling.BICUBIC)


def main() -> None:
    folder, clip = sys.argv[1:3]
    with open(os.path.join(folder, "photos.json"), encoding="utf-8") as f:
        rows = [r for r in json.load(f) if os.path.exists(os.path.join(folder, r["kind"], r["name"]))]
    kind = np.array([r["kind"] for r in rows])
    authors = {a: i for i, a in enumerate(sorted({r["author"] for r in rows}))}
    group = np.array([authors[r["author"]] for r in rows])
    print({k: int((kind == k).sum()) for k in [*KINDS, "plain"]}, len(authors), "authors")
    KINDS[:] = [k for k in KINDS if (kind == k).sum() >= 20]
    mean = torch.tensor(open_clip.OPENAI_DATASET_MEAN)[:, None, None]
    std = torch.tensor(open_clip.OPENAI_DATASET_STD)[:, None, None]
    for name, path in (("ViT-B-32", "open_clip_b32/open_clip_model.safetensors"),
                       ("ViT-B-16", "open_clip_b16/open_clip_pytorch_model.bin")):
        model = open_clip.create_model(name, pretrained=os.path.join(clip, path)).eval()
        tok = open_clip.get_tokenizer(name)
        with torch.no_grad():
            text = {k: torch.nn.functional.normalize(model.encode_text(tok([f"a photo of {p}" for p in v])), dim=-1).numpy()
                    for k, v in {**PROMPTS, "plain": PLAIN}.items()}
            for how in (squash, pad, crop):
                emb = []
                for i in range(0, len(rows), 32):
                    x = torch.stack([(torch.tensor(np.asarray(how(Image.open(os.path.join(folder, r["kind"], r["name"]))
                                                                  .convert("RGB"), 224))).permute(2, 0, 1) / 255 - mean) / std
                                     for r in rows[i:i + 32]])
                    emb.append(torch.nn.functional.normalize(model.encode_image(x), dim=-1).numpy())
                e = np.concatenate(emb)
                line = []
                probe = np.zeros((len(rows), len(KINDS)))
                for j, k in enumerate(KINDS):
                    y = kind == k
                    zs = (e @ text[k].T).max(1) - (e @ text["plain"].T).max(1)
                    for tr, te in GroupKFold(5).split(e, y, group):
                        c = LogisticRegression(C=3, max_iter=2000, class_weight="balanced").fit(e[tr], y[tr])
                        probe[te, j] = c.decision_function(e[te])
                    line.append(f"{k}: zero-shot AUC {roc_auc_score(y, zs):.2f} AP {average_precision_score(y, zs):.2f}, "
                                f"learned AUC {roc_auc_score(y, probe[:, j]):.2f} AP {average_precision_score(y, probe[:, j]):.2f}")
                print(name, how.__name__, "|", " | ".join(line), flush=True)
                if how is squash:
                    for j, k in enumerate(KINDS):
                        o = np.argsort(-probe[:, j])
                        print(" ", k, "top, but labelled otherwise:",
                              [(rows[i]["kind"], rows[i]["file"][:60]) for i in o[:60] if kind[i] != k][:14])
                        low = [i for i in o[::-1] if kind[i] == k][:14]
                        print(" ", k, "labelled, but unlikely:", [(rows[i]["query"][:28], rows[i]["file"][:60]) for i in low])


if __name__ == "__main__":
    main()
