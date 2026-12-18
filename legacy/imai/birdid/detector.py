# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Finding animals in the frame.

Input: float32 [1, 3, S, S], 0..1, letterboxed with grey padding, RGB or BGR as the model expects.
Two output layouts are understood (box coordinates are always in the S x S input's pixels):
  "e2e"          one output [1, K, 6]: x1 y1 x2 y2 score class (NMS already done inside the model)
  "boxes_scores" outputs `boxes` [1, K, 4] and `scores` [1, K, C]; NMS is done here
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

import numpy as np
import numpy.typing as npt

from .imageprep import RGB, Box, letterbox
from .runtime import Runner

ANIMAL = 0


@dataclass(frozen=True)
class DetectorSpec:
    size: int = 640
    layout: Literal["e2e", "boxes_scores"] = "e2e"
    channels: Literal["RGB", "BGR"] = "RGB"
    pad: int = 114
    animal_class: int = ANIMAL


@dataclass(frozen=True)
class Detection:
    box: Box            # in the photo's pixels
    score: float


def nms(boxes: npt.NDArray[np.float32], scores: npt.NDArray[np.float32], iou: float) -> list[int]:
    """Greedy non-maximum suppression. Returns kept indices, best first."""
    order = list(np.argsort(-scores))
    keep: list[int] = []
    area = (boxes[:, 2] - boxes[:, 0]).clip(0) * (boxes[:, 3] - boxes[:, 1]).clip(0)
    while order:
        i = int(order.pop(0))
        keep.append(i)
        if not order:
            break
        rest = np.asarray(order)
        xx1 = np.maximum(boxes[i, 0], boxes[rest, 0])
        yy1 = np.maximum(boxes[i, 1], boxes[rest, 1])
        xx2 = np.minimum(boxes[i, 2], boxes[rest, 2])
        yy2 = np.minimum(boxes[i, 3], boxes[rest, 3])
        inter = (xx2 - xx1).clip(0) * (yy2 - yy1).clip(0)
        union = area[i] + area[rest] - inter
        overlap = np.where(union > 0, inter / np.maximum(union, 1e-9), 0.0)
        order = [int(j) for j, o in zip(rest, overlap, strict=True) if o <= iou]
    return keep


def _candidates(out: dict[str, npt.NDArray[np.float32]], spec: DetectorSpec,
                threshold: float, iou: float) -> tuple[npt.NDArray[np.float32], npt.NDArray[np.float32]]:
    if spec.layout == "e2e":
        rows = np.asarray(next(iter(out.values())), dtype=np.float32).reshape(-1, 6)
        rows = rows[np.isfinite(rows).all(axis=1)]
        keep = (rows[:, 4] >= threshold) & (np.round(rows[:, 5]) == spec.animal_class)
        rows = rows[keep]
        order = np.argsort(-rows[:, 4])
        return rows[order, :4], rows[order, 4]
    boxes = np.asarray(out["boxes"], dtype=np.float32).reshape(-1, 4)
    scores = np.asarray(out["scores"], dtype=np.float32).reshape(boxes.shape[0], -1)[:, spec.animal_class]
    sel = scores >= threshold
    boxes, scores = boxes[sel], scores[sel]
    k = nms(boxes, scores, iou)
    return boxes[k], scores[k]


def detect(runner: Runner, img: RGB, spec: DetectorSpec, threshold: float = 0.2,
           iou: float = 0.5) -> list[Detection]:
    """Animals in the photo, most confident first, boxes in the photo's pixels."""
    x, scale, (px, py) = letterbox(img, spec.size, spec.pad)
    if spec.channels == "BGR":
        x = np.ascontiguousarray(x[:, ::-1])
    boxes, scores = _candidates(runner(x), spec, threshold, iou)
    h, w = img.shape[:2]
    result = []
    for (x1, y1, x2, y2), sc in zip(boxes, scores, strict=True):
        b = (float(np.clip((x1 - px) / scale, 0, w)), float(np.clip((y1 - py) / scale, 0, h)),
             float(np.clip((x2 - px) / scale, 0, w)), float(np.clip((y2 - py) / scale, 0, h)))
        if b[2] - b[0] >= 2 and b[3] - b[1] >= 2:
            result.append(Detection(b, float(sc)))
    return result
