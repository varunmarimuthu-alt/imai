# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""The identification pipeline for one photo: find the bird, crop it, name it, and say how sure we are."""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Literal

import numpy as np
import numpy.typing as npt

from .classifier import Classifier
from .detector import Detection, DetectorSpec, detect
from .imageprep import RGB, Box, crop, square_around
from .runtime import Runner
from .taxonomy import Species, Taxonomy

Status = Literal["identified", "check", "no_bird"]


@dataclass(frozen=True)
class EngineConfig:
    detector_threshold: float = 0.2
    crop_padding: float = 0.2          # context around the bird, as a fraction of its size, each side
    top_k: int = 3
    sure_probability: float = 0.60     # below this the photo goes to "Check these"
    sure_margin: float = 0.20          # ... or if the runner-up is this close
    focus_fallback: bool = True        # no detection: try the camera's focus point before saying "no bird"
    focus_crop: float = 0.30           # that crop's side, as a fraction of the photo's short side


@dataclass(frozen=True)
class Guess:
    species: Species
    index: int
    probability: float


@dataclass
class Result:
    status: Status
    guesses: list[Guess] = field(default_factory=list)
    box: Box | None = None              # the bird, in the photo's pixels
    found_by: Literal["detector", "focus point", ""] = ""
    birds_in_frame: int = 0
    note: str = ""
    expected_here: bool | None = None   # is the best guess on the place's list? None when no place was given
    embedding: npt.NDArray[np.float32] | None = None   # kept so a result can be re-scored for another place

    @property
    def best(self) -> Guess | None:
        return self.guesses[0] if self.guesses else None


def choose_subject(dets: list[Detection], focus: tuple[float, float] | None) -> Detection:
    """The bird the photographer meant: one under the focus point if any (most confident), else the most confident."""
    if focus is not None:
        fx, fy = focus
        under = [d for d in dets if d.box[0] <= fx <= d.box[2] and d.box[1] <= fy <= d.box[3]]
        if under:
            return max(under, key=lambda d: d.score)
    return max(dets, key=lambda d: d.score)


class Engine:
    def __init__(self, taxonomy: Taxonomy, classifier: Classifier, detector: Runner | None,
                 config: EngineConfig | None = None, detector_spec: DetectorSpec | None = None):
        if len(taxonomy) != len(classifier.text):
            raise ValueError(f"species list has {len(taxonomy)} rows but there are {len(classifier.text)} embeddings")
        self.taxonomy = taxonomy
        self.classifier = classifier
        self.detector = detector
        self.detector_spec = detector_spec or DetectorSpec()
        self.config = config or EngineConfig()

    def identify(self, img: RGB, focus: tuple[float, float] | None = None,
                 allowed: npt.NDArray[np.int64] | None = None, prior: npt.NDArray[np.float32] | None = None) -> Result:
        """`focus`: the camera's focus point as fractions (0..1) of width and height, if known.
        `allowed`: species indices to choose from (a hard limit); None means the whole world.
        `prior`: soft place weights from lists.place_prior (0 = expected here, negative = unusual here)."""
        cfg = self.config
        h, w = img.shape[:2]
        fpx = (focus[0] * w, focus[1] * h) if focus is not None else None

        dets = detect(self.detector, img, self.detector_spec, cfg.detector_threshold) if self.detector else []
        if dets:
            subject = choose_subject(dets, fpx)
            box: Box = subject.box
            region = square_around(box, w, h, cfg.crop_padding)
            found: Literal["detector", "focus point", ""] = "detector"
        elif fpx is not None and cfg.focus_fallback:
            side = cfg.focus_crop * min(w, h)
            box = (fpx[0] - side / 2, fpx[1] - side / 2, fpx[0] + side / 2, fpx[1] + side / 2)
            region = square_around(box, w, h, 0.0)
            found = "focus point"
        else:
            return Result("no_bird", note="no animal found" if self.detector else "no detector and no focus point")

        emb = self.classifier.embed([crop(img, region)])
        result = self.score(emb, allowed, prior)
        result.box, result.found_by, result.birds_in_frame = box, found, len(dets)
        if found == "focus point":
            result.status, result.note = "check", "found only by the focus point"
        return result

    def score(self, emb: npt.NDArray[np.float32], allowed: npt.NDArray[np.int64] | None = None,
              prior: npt.NDArray[np.float32] | None = None) -> Result:
        """Name the bird from its embedding. Separate from identify() so one photo can be scored for several places."""
        cfg = self.config
        probs, idx = self.classifier.probabilities(emb, allowed, prior)
        order = np.argsort(-probs)[: cfg.top_k]
        guesses = [Guess(self.taxonomy.species[int(idx[o])], int(idx[o]), float(probs[o])) for o in order]
        p1 = guesses[0].probability
        p2 = guesses[1].probability if len(guesses) > 1 else 0.0
        expected = None if prior is None else bool(prior[guesses[0].index] >= 0)
        sure = p1 >= cfg.sure_probability and (p1 - p2) >= cfg.sure_margin and expected is not False
        note = "" if sure else ("not usually seen here" if expected is False else "not sure")
        return Result("identified" if sure else "check", guesses, None, "detector", 0, note, expected, emb)
