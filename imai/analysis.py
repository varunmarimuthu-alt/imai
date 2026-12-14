# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Image analysis: focus sharpness score and highlight/shadow clipping overlay.
Uses NumPy (bundled with the installer through rawpy). Without NumPy these
features switch themselves off."""
from __future__ import annotations

try:
    import numpy as np
except Exception:          # noqa: BLE001
    np = None  # type: ignore[assignment]  # optional dependency

from PySide6.QtGui import QImage

AVAILABLE = np is not None


def _bytes_of(img: QImage) -> bytes:
    ptr = img.constBits()
    n = img.sizeInBytes()
    if hasattr(ptr, "setsize"):
        ptr.setsize(n)
    return bytes(ptr)[:n]


def _gray(img: QImage):
    g = img.convertToFormat(QImage.Format.Format_Grayscale8)
    w, h, bpl = g.width(), g.height(), g.bytesPerLine()
    return np.frombuffer(_bytes_of(g), dtype=np.uint8).reshape(h, bpl)[:, :w].astype(np.float32)


def laplacian_variance_map(g):
    return (4 * g[1:-1, 1:-1] - g[:-2, 1:-1] - g[2:, 1:-1] - g[1:-1, :-2] - g[1:-1, 2:])


def sharpness_info(img: QImage, af=None):
    """(score, (cx, cy)) - focus score (variance of the Laplacian) and where it was
    measured, as fractions of the image. With a focus area the score comes from around
    it; otherwise from the sharpest tiles, i.e. wherever the subject is.
    Compare scores within a burst."""
    if np is None or img.isNull():
        return None, None
    g = _gray(img)
    if g.shape[0] < 32 or g.shape[1] < 32:
        return None, None
    lap = laplacian_variance_map(g)
    H, W = lap.shape
    if af:
        cx, cy, rw, rh = af
        bw = max(rw * 1.5, 0.08) * W
        bh = max(rh * 1.5, 0.08) * H
        x0, x1 = int(max(0, cx * W - bw / 2)), int(min(W, cx * W + bw / 2))
        y0, y1 = int(max(0, cy * H - bh / 2)), int(min(H, cy * H + bh / 2))
        if x1 - x0 >= 16 and y1 - y0 >= 16:
            return float(lap[y0:y1, x0:x1].var()), (cx, cy)
    ty, tx = 6, 8
    hs, ws = H // ty, W // tx
    tiles = lap[:hs * ty, :ws * tx].reshape(ty, hs, tx, ws).var(axis=(1, 3))
    flat = np.sort(tiles.ravel())
    iy, ix = np.unravel_index(int(np.argmax(tiles)), tiles.shape)
    return float(flat[-3:].mean()), ((ix + 0.5) / tx, (iy + 0.5) / ty)


def sharpness(img: QImage, af=None) -> float | None:
    return sharpness_info(img, af)[0]


PEAK_LEVELS = {"low": 1.0, "medium": 2.5, "high": 5.0}     # % of pixels highlighted (at most)


def peaking_overlay(img: QImage, level="medium", color=(60, 255, 90)) -> QImage | None:
    """Focus peaking: colour the strongest edges (in-focus detail)."""
    if np is None or img.isNull():
        return None
    g = _gray(img)
    H, W = g.shape
    if H < 8 or W < 8:
        return None
    gx = g[1:-1, 2:] - g[1:-1, :-2]
    gy = g[2:, 1:-1] - g[:-2, 1:-1]
    mag = np.abs(gx) + np.abs(gy)
    pct = PEAK_LEVELS.get(level, 2.5)
    thr = max(float(np.percentile(mag, 100 - pct)), 45.0)
    m = mag >= thr
    m[1:, :] |= m[:-1, :]          # thicken by one pixel so it reads on screen
    m[:, 1:] |= m[:, :-1]
    out = np.zeros((H, W, 4), dtype=np.uint8)
    out[1:-1, 1:-1][m] = (*color, 235)
    return QImage(out.tobytes(), W, H, 4 * W, QImage.Format.Format_RGBA8888).copy()


def raw_stats(path, max_edge=2048, hi=0.98, lo_ev=-11):
    """Histogram (in EV below clipping) and clipping straight from the RAW sensor data
    via LibRaw. Returns dict with r/g/b histograms (256 bins, -12..0 EV), clip
    percentages per channel and an unrotated RGBA clipping mask (QImage)."""
    import rawpy
    with rawpy.imread(path) as r:
        raw = r.raw_image_visible
        cols = r.raw_colors_visible
        desc = r.color_desc.decode("ascii", "replace") if isinstance(r.color_desc, bytes) else str(r.color_desc)
        bl = np.array(r.black_level_per_channel, dtype=np.float32)
        wl = float(r.white_level)
        if getattr(r, "camera_white_level_per_channel", None) is not None:
            cw = [x for x in r.camera_white_level_per_channel if x]
            if cw:
                wl = float(min(cw))
        H, W = raw.shape
        nch = len(bl)
        cols = np.minimum(cols, nch - 1)
        rng = np.maximum(wl - bl, 1.0)
        hi_lut = (bl + hi * rng).astype(np.float32)
        lo_lut = (bl + (2.0 ** lo_ev) * rng).astype(np.float32)
        # histogram on a subsample (keeps the CFA colours via the colour index array)
        sub = raw[::3, ::3].astype(np.float32)
        sc = cols[::3, ::3]
        norm = (sub - bl[sc]) / rng[sc]
        ev = np.log2(np.clip(norm, 2.0 ** -12, 1.0))
        idx = np.clip(((ev + 12.0) / 12.0 * 255).astype(np.int32), 0, 255)
        hists = {"r": np.zeros(256, np.int64), "g": np.zeros(256, np.int64), "b": np.zeros(256, np.int64)}
        counts = {"r": 0, "g": 0, "b": 0}
        clipped = {"r": 0, "g": 0, "b": 0}
        for ci, letter in enumerate(desc[:nch]):
            key = {"R": "r", "G": "g", "B": "b"}.get(letter.upper())
            if key is None:
                continue
            sel = sc == ci
            hists[key] += np.bincount(idx[sel], minlength=256)
            counts[key] += int(sel.sum())
            clipped[key] += int((norm[sel] >= hi).sum())
        chan = {k: [int(x) for x in v] for k, v in hists.items()}
        clip = {k: (100.0 * clipped[k] / counts[k] if counts[k] else 0.0) for k in hists}
        # clipping mask at reduced size
        f = max(1, int(np.ceil(max(H, W) / max_edge)))
        Hc, Wc = (H // f) * f, (W // f) * f
        rr = raw[:Hc, :Wc]
        cc = cols[:Hc, :Wc]
        sat = rr >= hi_lut[cc]
        dark = rr <= lo_lut[cc]
        sat_b = sat.reshape(Hc // f, f, Wc // f, f).any(axis=(1, 3))
        dark_b = dark.reshape(Hc // f, f, Wc // f, f).all(axis=(1, 3))
    h2, w2 = sat_b.shape
    out = np.zeros((h2, w2, 4), dtype=np.uint8)
    out[dark_b] = (40, 120, 255, 200)
    out[sat_b] = (255, 40, 40, 210)
    mask = QImage(out.tobytes(), w2, h2, 4 * w2, QImage.Format.Format_RGBA8888).copy()
    return {"r": chan["r"], "g": chan["g"], "b": chan["b"], "clip": clip,
            "clip_hi": max(clip.values()) / 100 if clip else 0, "clip_lo": float(dark_b.mean()),
            "mask": mask, "raw": True}


def clipping_overlay(img: QImage, hi=252, lo=3) -> QImage | None:
    """Transparent overlay: red where a channel is blown, blue where all channels are black."""
    if np is None or img.isNull():
        return None
    im = img.convertToFormat(QImage.Format.Format_RGB888)
    w, h, bpl = im.width(), im.height(), im.bytesPerLine()
    a = np.frombuffer(_bytes_of(im), dtype=np.uint8).reshape(h, bpl)[:, :w * 3].reshape(h, w, 3)
    mx = a.max(axis=2)
    out = np.zeros((h, w, 4), dtype=np.uint8)
    blown = mx >= hi
    black = mx <= lo
    out[blown] = (255, 40, 40, 200)
    out[black] = (40, 120, 255, 200)
    return QImage(out.tobytes(), w, h, 4 * w, QImage.Format.Format_RGBA8888).copy()
