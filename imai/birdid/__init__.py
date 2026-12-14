# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Bird identification for Imai's Picks.

Offline and self-contained: a small animal detector finds the bird, an image encoder turns the crop
into an embedding, and that embedding is compared with precomputed embeddings of the world's bird
species. Everything here is plain functions and small classes over numpy arrays; model execution sits
behind the `Runner` protocol so the logic can be tested without any model files.

Nothing in this package writes to the photo folders. The only files it writes are the model pack in
the cache folder it is given (see pack.py).
"""
from .engine import Engine, EngineConfig, Result
from .taxonomy import Species, Taxonomy

__all__ = ["Engine", "EngineConfig", "Result", "Species", "Taxonomy"]
