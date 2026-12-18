# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Naming the bird: compare an image embedding with the species' text embeddings.

Model contract:
  input  `pixel_values`: float32 [N, 3, S, S], CLIP-normalised
  output `embeddings`  : float32 [N, D] (normalised here, so the model need not)
Text embeddings: float16/float32 [species, D], one row per line of species.csv.
"""
from __future__ import annotations

from typing import Any

import numpy as np
import numpy.typing as npt

from .imageprep import RGB, clip_input
from .runtime import Runner

F32 = npt.NDArray[np.float32]


def normalise_rows(a: npt.NDArray[Any]) -> F32:
    a = np.asarray(a, dtype=np.float32)
    n = np.linalg.norm(a, axis=-1, keepdims=True)
    return (a / np.maximum(n, 1e-12)).astype(np.float32)


def softmax(x: F32) -> F32:
    z = x - x.max()
    e = np.exp(z)
    return (e / e.sum()).astype(np.float32)


class Classifier:
    def __init__(self, runner: Runner, text_embeddings: npt.NDArray[Any], size: int,
                 mean: tuple[float, float, float], std: tuple[float, float, float], logit_scale: float):
        self.runner = runner
        self.text = normalise_rows(text_embeddings)
        self.size, self.mean, self.std = size, mean, std
        self.logit_scale = float(logit_scale)

    def embed(self, crops: list[RGB], flip: bool = True) -> F32:
        """One embedding for the bird: the mean of the crops (and their mirror images), normalised."""
        views = list(crops) + ([c[:, ::-1] for c in crops] if flip else [])
        out = self.runner(clip_input(views, self.size, self.mean, self.std))
        e = normalise_rows(next(iter(out.values())) if "embeddings" not in out else out["embeddings"])
        return normalise_rows(e.mean(axis=0, keepdims=True))[0]

    def probabilities(self, embedding: F32, allowed: npt.NDArray[np.int64] | None = None,
                      prior: F32 | None = None) -> tuple[F32, npt.NDArray[np.int64]]:
        """Softmax over the allowed species (all if None). `prior` adds a log-weight per species (all species,
        not just the allowed ones): 0 for species expected at the place, negative for the rest.
        Returns (probabilities, species indices), same order."""
        idx = np.arange(len(self.text), dtype=np.int64) if allowed is None else np.asarray(allowed, dtype=np.int64)
        if idx.size == 0:
            raise ValueError("no species allowed")
        logits = (self.text[idx] @ embedding) * self.logit_scale
        if prior is not None:
            if prior.shape != (len(self.text),):
                raise ValueError(f"prior has shape {prior.shape}, expected ({len(self.text)},)")
            logits = logits + prior[idx]
        return softmax(logits.astype(np.float32)), idx
