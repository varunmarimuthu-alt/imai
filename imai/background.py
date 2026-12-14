# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Background services: metadata scanner (for bursts and filters) and the
local card cache (copies RAWs from a slow card to a fast disk ahead of you)."""
from __future__ import annotations

import os
import shutil
import sys
import threading

from PySide6.QtCore import QThread, Signal

from .rawfile import capture_ts, read_meta


# ---------------------------------------------------------------- metadata scan
class MetaScanner(QThread):
    batch = Signal(object)          # {path: meta}
    progress = Signal(int, int)

    def __init__(self, paths, parent=None):
        super().__init__(parent)
        self.paths = list(paths)
        self._stop = False

    def stop(self):
        self._stop = True

    def run(self):
        out, n = {}, len(self.paths)
        for i, p in enumerate(self.paths):
            if self._stop:
                return
            try:
                m = read_meta(p)
            except Exception:                          # noqa: BLE001
                m = {}
            out[p] = m
            if len(out) >= 40 or i == n - 1:
                self.batch.emit(out)
                self.progress.emit(i + 1, n)
                out = {}


def group_bursts(paths, metas, gap=1.0):
    """Consecutive frames from the same body, each within `gap` s of the previous."""
    groups: list[list[str]] = []
    cur: list[str] = []
    last_t = last_body = None
    for p in paths:
        m = metas.get(p) or {}
        t = capture_ts(m)
        body = m.get("body_serial") or m.get("model")
        if cur and t is not None and last_t is not None and 0 <= t - last_t <= gap and body == last_body:
            cur.append(p)
        else:
            if cur:
                groups.append(cur)
            cur = [p]
        last_t, last_body = t, body
    if cur:
        groups.append(cur)
    return groups


# ---------------------------------------------------------------- card cache
def is_removable(path) -> bool:
    p = os.path.abspath(path)
    if sys.platform == "win32":
        try:
            import ctypes
            root = os.path.splitdrive(p)[0] + "\\"
            return ctypes.windll.kernel32.GetDriveTypeW(root) == 2      # DRIVE_REMOVABLE
        except Exception:                               # noqa: BLE001
            return False
    if sys.platform == "darwin":
        return p.startswith("/Volumes/")
    return p.startswith(("/media/", "/run/media/", "/mnt/"))


class CardCache(QThread):
    """Copies the input RAWs to a local folder, nearest-to-you first."""
    progress = Signal(int, int)

    def __init__(self, paths, input_dir, cache_dir, parent=None):
        super().__init__(parent)
        self.paths = list(paths)
        self.index = {p: i for i, p in enumerate(self.paths)}
        self.input_dir = input_dir
        self.cache_dir = cache_dir
        self.done: dict = {}
        self.lock = threading.Lock()
        self.focus = 0
        self._stop = False

    def set_focus(self, path):
        i = self.index.get(path)
        if i is not None:
            with self.lock:
                self.focus = i

    def resolve(self, path):
        with self.lock:
            return self.done.get(path, path)

    def stop(self):
        self._stop = True

    def run(self):
        n = len(self.paths)
        while not self._stop:
            with self.lock:
                f = self.focus
                nxt = next((j for j in ((f + k) % n for k in range(n)) if self.paths[j] not in self.done), None)
            if nxt is None:
                return
            src = self.paths[nxt]
            dst = os.path.join(self.cache_dir, os.path.relpath(src, self.input_dir))
            result = src
            try:
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                if not (os.path.exists(dst) and os.path.getsize(dst) == os.path.getsize(src)):
                    tmp = dst + ".part"
                    shutil.copy2(src, tmp)
                    os.replace(tmp, dst)
                result = dst
            except OSError:
                pass
            with self.lock:
                self.done[src] = result
                count = len(self.done)
            self.progress.emit(count, n)

    def cleanup(self, cache_root):
        c, r = os.path.normcase(os.path.abspath(self.cache_dir)), os.path.normcase(os.path.abspath(cache_root))
        if c.startswith(r.rstrip("\\/") + os.sep):
            shutil.rmtree(self.cache_dir, ignore_errors=True)
