# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""
Background preview pipeline: extraction + JPEG decode on a thread pool,
with multi-level caches so flipping between frames is instant.

Levels
  THUMB  ~180 px, for the filmstrip (separate low-priority pool)
  SCREEN fits the monitor; decoded with libjpeg DCT scaling (very fast)
  FULL   the embedded preview at its native resolution (for 100 % zoom)
  RAW    true demosaic through LibRaw (rawpy), on request only
"""
from __future__ import annotations

import os
import threading
from collections import OrderedDict, deque

from PySide6.QtCore import (QBuffer, QByteArray, QIODevice, QObject, QRunnable, QSize,
                            QThreadPool, Qt, Signal)
from PySide6.QtGui import QImage, QImageReader, QTransform

from . import analysis
from .rawfile import af_rect, load_preview, render_raw

THUMB, SCREEN, FULL, RAW = 0, 1, 2, 3
ANALYZE = 4          # background job: thumbnail + sharpness score
RAWSTATS = 5         # background job: histogram + clipping from the RAW sensor data
LEVEL_NAMES = {THUMB: "thumbnail", SCREEN: "preview", FULL: "full preview", RAW: "RAW render"}


def apply_orientation(img: QImage, o: int) -> QImage:
    if o in (None, 1) or img.isNull():
        return img
    tr = QTransform()
    if o == 2:
        tr.scale(-1, 1)
    elif o == 3:
        tr.rotate(180)
    elif o == 4:
        tr.scale(1, -1)
    elif o == 5:
        tr.rotate(90)
        tr.scale(1, -1)
    elif o == 6:
        tr.rotate(90)
    elif o == 7:
        tr.rotate(-90)
        tr.scale(1, -1)
    elif o == 8:
        tr.rotate(-90)
    return img.transformed(tr, Qt.TransformationMode.FastTransformation)


def _bytes_of(img: QImage) -> bytes:
    ptr = img.constBits()
    n = img.sizeInBytes()
    if hasattr(ptr, "setsize"):
        ptr.setsize(n)
    return bytes(ptr)[:n]


def compute_histogram(img: QImage):
    """RGB histograms (256 bins each) + highlight/shadow clipping fractions."""
    small = img.scaled(256, 160, Qt.AspectRatioMode.IgnoreAspectRatio,
                       Qt.TransformationMode.FastTransformation)
    small = small.convertToFormat(QImage.Format.Format_RGB888)
    data = _bytes_of(small)
    total = 256 * 160
    hists = []
    for c in range(3):
        ch = data[c::3][:total]
        hists.append([ch.count(v) for v in range(256)])
    hi = max(h[255] + h[254] for h in hists) / total
    lo = max(h[0] for h in hists) / total
    return {"r": hists[0], "g": hists[1], "b": hists[2], "clip_hi": hi, "clip_lo": lo}


def decode_preview(pv, level: int, target_edge: int):
    """Decode a RawPreview to a QImage. Returns (image, logical_w, logical_h)."""
    if pv.jpeg is not None:
        ba = QByteArray(pv.jpeg)
        buf = QBuffer(ba)
        buf.open(QIODevice.OpenModeFlag.ReadOnly)
        reader = QImageReader(buf, b"jpeg")
        reader.setAutoTransform(False)
        sz = reader.size()
        w, h = sz.width(), sz.height()
        if w <= 0 or h <= 0:
            raise RuntimeError("unreadable embedded JPEG")
        if level in (THUMB, SCREEN) and target_edge and max(w, h) > target_edge:
            s = target_edge / max(w, h)
            reader.setScaledSize(QSize(max(1, round(w * s)), max(1, round(h * s))))
        img = reader.read()
        if img.isNull():
            raise RuntimeError(reader.errorString())
        buf.close()
    elif pv.rgb is not None:
        data, w, h = pv.rgb
        img = QImage(data, w, h, 3 * w, QImage.Format.Format_RGB888).copy()
        if level in (THUMB, SCREEN) and target_edge and max(w, h) > target_edge:
            img = img.scaled(target_edge, target_edge, Qt.AspectRatioMode.KeepAspectRatio,
                             Qt.TransformationMode.SmoothTransformation)
    else:
        raise RuntimeError("nothing to decode")
    o = pv.orientation
    img = apply_orientation(img, o)
    if o in (5, 6, 7, 8):
        w, h = h, w
    return img, w, h


class _Signals(QObject):
    image = Signal(str, int, QImage, int, int)
    info = Signal(str, object, object)          # path, meta, preview size
    hist = Signal(str, object)
    sharp = Signal(str, object, object)
    rawstats = Signal(str, object)
    failed = Signal(str, int, str)


class _Job(QRunnable):
    def __init__(self, store: PreviewStore, path: str, level: int, priority=0, sticky=False):
        super().__init__()
        self.setAutoDelete(False)
        self.store, self.path, self.level = store, path, level
        self.priority, self.sticky = priority, sticky
        self.started = False

    def run(self):
        self.started = True
        try:
            self.store._work(self.path, self.level)
        except Exception as ex:                      # noqa: BLE001
            self.store._sig.failed.emit(self.path, self.level, str(ex) or ex.__class__.__name__)


class PreviewStore(QObject):
    imageReady = Signal(str, int)        # path, level
    infoReady = Signal(str)
    histReady = Signal(str)
    sharpReady = Signal(str)
    rawStatsReady = Signal(str)
    loadFailed = Signal(str, int, str)

    LIMITS = {THUMB: 600, SCREEN: 10, FULL: 4, RAW: 2}

    def __init__(self, parent=None):
        super().__init__(parent)
        self._sig = _Signals()
        self._sig.image.connect(self._on_image)
        self._sig.info.connect(self._on_info)
        self._sig.hist.connect(self._on_hist)
        self._sig.sharp.connect(self._on_sharp)
        self._sig.rawstats.connect(self._on_rawstats)
        self._sig.failed.connect(self._on_failed)
        self.pool = QThreadPool(self)
        self.pool.setMaxThreadCount(max(2, min(6, (os.cpu_count() or 4) - 1)))
        self.thumb_pool = QThreadPool(self)
        self.thumb_pool.setMaxThreadCount(2)
        self.screen_edge = 2560
        self.analysis_edge = 1600
        self.resolver = lambda p: p          # card cache can redirect reads to a local copy
        self.sharp: dict = {}
        self.sharp_loc: dict = {}
        self.rawstats: OrderedDict = OrderedDict()
        self.rawstats_err: dict = {}
        self._images: dict[int, OrderedDict] = {lvl: OrderedDict() for lvl in (THUMB, SCREEN, FULL, RAW)}
        self._jobs: dict = {}
        self._graveyard: deque = deque(maxlen=1024)       # keeps finished/cancelled runnables alive safely
        self._pv_cache: OrderedDict = OrderedDict()
        self._pv_lock = threading.Lock()
        self._path_locks: dict = {}
        self.meta: dict = {}
        self.preview_size: dict = {}
        self.hist: dict = {}
        self.errors: dict = {}

    # ---- public API (main thread) -------------------------------------------
    def get(self, path, level):
        c = self._images[level]
        if path in c:
            c.move_to_end(path)
            return c[path]
        return None

    def has(self, path, level):
        return path in self._images[level]

    def pending(self, path, level):
        return (path, level) in self._jobs

    def request(self, path: str, level: int, priority: int = 0, sticky: bool = False) -> bool:
        """Queue a job. Returns True if the result is already available.
        sticky jobs (whole-folder analysis) survive cancel_pending()."""
        if level == ANALYZE:
            if path in self.sharp or path in self.errors:
                return True
        elif level == RAWSTATS:
            if path in self.rawstats:
                return True
        elif path in self._images[level]:
            self._images[level].move_to_end(path)
            return True
        key = (path, level)
        pool = self.thumb_pool if level == ANALYZE else self.pool
        old = self._jobs.get(key)
        if old is not None:
            if not old.started and priority > old.priority and pool.tryTake(old):
                old.priority = priority          # bump a queued background job
                old.sticky = old.sticky or sticky
                pool.start(old, priority)
            return False
        job = _Job(self, path, level, priority, sticky)
        self._jobs[key] = job
        pool.start(job, priority)
        return False

    def pending_count(self, level):
        return sum(1 for k in self._jobs if k[1] == level)

    def cancel_pending(self, thumbs: bool = False):
        pool = self.thumb_pool if thumbs else self.pool
        for key, job in list(self._jobs.items()):
            if (key[1] == ANALYZE) == thumbs and not job.started and not job.sticky and pool.tryTake(job):
                self._graveyard.append(self._jobs.pop(key))

    def put(self, path, level, img, w, h):
        c = self._images[level]
        c[path] = (img, w, h)
        while len(c) > self.LIMITS[level]:
            c.popitem(last=False)

    def shutdown(self):
        for key, job in list(self._jobs.items()):
            (self.thumb_pool if key[1] == ANALYZE else self.pool).tryTake(job)
        self.pool.clear()
        self.thumb_pool.clear()
        self.pool.waitForDone(3000)
        self.thumb_pool.waitForDone(3000)

    # ---- worker side ----------------------------------------------------------
    def _get_preview(self, path, cache=True):
        with self._pv_lock:
            pv = self._pv_cache.get(path)
            if pv is not None:
                self._pv_cache.move_to_end(path)
                return pv
            lock = self._path_locks.setdefault(path, threading.Lock())
        with lock:
            with self._pv_lock:
                pv = self._pv_cache.get(path)
            if pv is not None:
                return pv
            pv = load_preview(self.resolver(path))
            pv.path = path
            if cache:
                with self._pv_lock:
                    self._pv_cache[path] = pv
                    while len(self._pv_cache) > 14:
                        self._pv_cache.popitem(last=False)
            return pv

    def _work(self, path, level):
        if level == RAWSTATS:
            self._sig.rawstats.emit(path, analysis.raw_stats(self.resolver(path)))
            return
        if level == RAW:
            data, w, h = render_raw(self.resolver(path))
            img = QImage(data, w, h, 3 * w, QImage.Format.Format_RGB888).copy()
            self._sig.image.emit(path, level, img, w, h)
            return
        pv = self._get_preview(path, cache=(level != ANALYZE))
        if path not in self.meta:
            self._sig.info.emit(path, pv.meta, pv.jpeg_size if pv.jpeg else (pv.rgb[1], pv.rgb[2]))
        if level == ANALYZE:
            img, w, h = decode_preview(pv, THUMB, self.analysis_edge)
            score = loc = None
            try:
                score, loc = analysis.sharpness_info(img, af_rect(pv.meta))
            except Exception:                         # noqa: BLE001
                pass
            thumb = img.scaled(320, 320, Qt.AspectRatioMode.KeepAspectRatio,
                               Qt.TransformationMode.SmoothTransformation)
            self._sig.image.emit(path, THUMB, thumb, w, h)
            self._sig.sharp.emit(path, score, loc)
            return
        img, w, h = decode_preview(pv, level, self.screen_edge)
        if level == SCREEN and path not in self.hist:
            try:
                self._sig.hist.emit(path, compute_histogram(img))
            except Exception:                         # noqa: BLE001
                pass
        self._sig.image.emit(path, level, img, w, h)

    # ---- main-thread slots ----------------------------------------------------
    def _finish(self, path, level):
        job = self._jobs.pop((path, level), None)
        if job is not None:
            self._graveyard.append(job)

    def _on_image(self, path, level, img, w, h):
        if level != THUMB:
            self._finish(path, level)
        c = self._images[level]
        c[path] = (img, w, h)
        c.move_to_end(path)
        while len(c) > self.LIMITS[level]:
            c.popitem(last=False)
        self.errors.pop(path, None)
        self.imageReady.emit(path, level)

    def _on_info(self, path, meta, size):
        self.meta[path] = meta
        self.preview_size[path] = tuple(size) if size else (0, 0)
        self.infoReady.emit(path)

    def _on_sharp(self, path, score, loc):
        self._finish(path, ANALYZE)
        self.sharp[path] = score
        self.sharp_loc[path] = loc
        self.sharpReady.emit(path)

    def _on_rawstats(self, path, st):
        self._finish(path, RAWSTATS)
        self.rawstats[path] = st
        while len(self.rawstats) > 8:
            self.rawstats.popitem(last=False)
        self.rawStatsReady.emit(path)

    def _on_hist(self, path, hist):
        self.hist[path] = hist
        self.histReady.emit(path)

    def _on_failed(self, path, level, msg):
        self._finish(path, level)
        if level == RAWSTATS:
            self.rawstats[path] = None          # don't retry; fall back to the JPEG histogram
            self.rawstats_err[path] = msg
            self.rawStatsReady.emit(path)
        elif level != RAW:
            self.errors[path] = msg
        self.loadFailed.emit(path, level, msg)
