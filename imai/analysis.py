"""Image analysis: focus sharpness score and highlight/shadow clipping overlay.
Uses NumPy (bundled with the installer through rawpy). Without NumPy these
features switch themselves off."""
from __future__ import annotations

try:
    import numpy as np
except Exception:          # noqa: BLE001
    np = None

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


def sharpness(img: QImage, af=None) -> float | None:
    """Focus score (variance of the Laplacian). With a focus area (cx, cy, w, h as
    fractions of the image) the score comes from around it; otherwise from the
    sharpest tiles, i.e. wherever the subject is. Compare scores within a burst."""
    if np is None or img.isNull():
        return None
    g = _gray(img)
    if g.shape[0] < 32 or g.shape[1] < 32:
        return None
    lap = laplacian_variance_map(g)
    H, W = lap.shape
    if af:
        cx, cy, rw, rh = af
        bw = max(rw * 1.5, 0.08) * W
        bh = max(rh * 1.5, 0.08) * H
        x0, x1 = int(max(0, cx * W - bw / 2)), int(min(W, cx * W + bw / 2))
        y0, y1 = int(max(0, cy * H - bh / 2)), int(min(H, cy * H + bh / 2))
        if x1 - x0 >= 16 and y1 - y0 >= 16:
            return float(lap[y0:y1, x0:x1].var())
    ty, tx = 6, 8
    hs, ws = H // ty, W // tx
    tiles = lap[:hs * ty, :ws * tx].reshape(ty, hs, tx, ws).var(axis=(1, 3)).ravel()
    tiles.sort()
    return float(tiles[-3:].mean())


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
