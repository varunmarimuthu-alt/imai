# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Turning a RAW's embedded JPEG into pixels, crops and model inputs. numpy + Pillow only."""
from __future__ import annotations

import io

import numpy as np
import numpy.typing as npt
from PIL import Image

RGB = npt.NDArray[np.uint8]                 # H x W x 3
Box = tuple[float, float, float, float]     # x1, y1, x2, y2 in image pixels

# EXIF orientation -> the PIL transpose that shows the photo upright
_TRANSPOSE = {2: Image.Transpose.FLIP_LEFT_RIGHT, 3: Image.Transpose.ROTATE_180,
              4: Image.Transpose.FLIP_TOP_BOTTOM, 5: Image.Transpose.TRANSPOSE,
              6: Image.Transpose.ROTATE_270, 7: Image.Transpose.TRANSVERSE, 8: Image.Transpose.ROTATE_90}


def decode_jpeg(data: bytes, orientation: int = 1, max_edge: int = 3000) -> RGB:
    """Decode upright. JPEG DCT scaling (draft) makes big previews quick to decode at a smaller size."""
    with Image.open(io.BytesIO(data)) as im:
        if max(im.size) > max_edge:
            im.draft("RGB", (max_edge, max_edge))
        img = im.convert("RGB")
    if max(img.size) > max_edge:
        img.thumbnail((max_edge, max_edge), Image.Resampling.BILINEAR)
    t = _TRANSPOSE.get(orientation)
    if t is not None:
        img = img.transpose(t)
    return np.asarray(img, dtype=np.uint8)


def letterbox(img: RGB, size: int, pad: int = 114) -> tuple[npt.NDArray[np.float32], float, tuple[float, float]]:
    """Fit into size x size with grey padding. Returns NCHW float 0..1, the scale and the (x, y) padding."""
    h, w = img.shape[:2]
    scale = size / max(h, w)
    nw, nh = max(1, round(w * scale)), max(1, round(h * scale))
    resized = np.asarray(Image.fromarray(img).resize((nw, nh), Image.Resampling.BILINEAR))
    canvas = np.full((size, size, 3), pad, dtype=np.uint8)
    px, py = (size - nw) // 2, (size - nh) // 2
    canvas[py:py + nh, px:px + nw] = resized
    x = canvas.astype(np.float32).transpose(2, 0, 1)[None] / 255.0
    return x, scale, (float(px), float(py))


def square_around(box: Box, w: int, h: int, pad: float = 0.2, min_side: float = 64.0) -> Box:
    """A square crop around a box, grown by `pad` on each side and moved (not squashed) to stay inside the photo."""
    x1, y1, x2, y2 = box
    cx, cy = (x1 + x2) / 2, (y1 + y2) / 2
    side = max(x2 - x1, y2 - y1) * (1 + 2 * pad)
    side = min(max(side, min_side), float(min(w, h)))
    nx1 = min(max(cx - side / 2, 0.0), w - side)
    ny1 = min(max(cy - side / 2, 0.0), h - side)
    return nx1, ny1, nx1 + side, ny1 + side


def crop(img: RGB, box: Box) -> RGB:
    x1, y1, x2, y2 = (int(round(v)) for v in box)
    h, w = img.shape[:2]
    x1, y1 = max(0, min(x1, w - 1)), max(0, min(y1, h - 1))
    x2, y2 = max(x1 + 1, min(x2, w)), max(y1 + 1, min(y2, h))
    return img[y1:y2, x1:x2]


def clip_input(crops: list[RGB], size: int, mean: tuple[float, float, float],
               std: tuple[float, float, float]) -> npt.NDArray[np.float32]:
    """CLIP-style input: resize the short side to `size` (bicubic), centre-crop, normalise. Returns NCHW."""
    out = []
    m = np.asarray(mean, dtype=np.float32)[:, None, None]
    s = np.asarray(std, dtype=np.float32)[:, None, None]
    for c in crops:
        im = Image.fromarray(c)
        w, h = im.size
        k = size / min(w, h)
        im = im.resize((max(size, round(w * k)), max(size, round(h * k))), Image.Resampling.BICUBIC)
        w, h = im.size
        left, top = (w - size) // 2, (h - size) // 2
        im = im.crop((left, top, left + size, top + size))
        a = np.asarray(im, dtype=np.float32).transpose(2, 0, 1) / 255.0
        out.append((a - m) / s)
    return np.stack(out).astype(np.float32)
