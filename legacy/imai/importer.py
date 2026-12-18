# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Card import: copy a memory card to a working folder and (optionally) a backup
folder at the same time, renaming on the way. The card is only ever read."""
from __future__ import annotations

import hashlib
import os
import re
import shutil
import time

from PySide6.QtCore import QThread, Signal

from .util import natural_key
from .rawfile import RAW_EXTENSIONS, SIDECAR_EXTENSIONS, capture_ts, read_meta

MEDIA_EXTRA = {".jpg", ".jpeg", ".heic", ".hif", ".tif", ".tiff", ".mov", ".mp4", ".wav", ".nev"}
TOKENS_HELP = ("{name} original name · {date} 20261208 · {time} 071532 · {seq} 0001 · "
               "{camera} Z8 · {year} {month} {day}")


def _clean(s):
    return re.sub(r'[<>:"/\\|?*\x00-\x1f]', "", str(s)).strip() or "x"


def render_name(template, src, meta, seq):
    stem, ext = os.path.splitext(os.path.basename(src))
    t = capture_ts(meta) if meta else None
    tm = time.gmtime(t) if t is not None else time.localtime(os.path.getmtime(src))
    cam = (meta or {}).get("model", "") or ""
    cam = cam.replace("NIKON ", "").replace("Canon EOS ", "").replace(" ", "") or "cam"
    vals = {"name": stem, "date": time.strftime("%Y%m%d", tm), "time": time.strftime("%H%M%S", tm),
            "year": time.strftime("%Y", tm), "month": time.strftime("%m", tm), "day": time.strftime("%d", tm),
            "seq": f"{seq:04d}", "camera": cam}
    try:
        out = (template or "{name}").format(**vals)
    except (KeyError, IndexError, ValueError):
        out = stem
    return _clean(out) + ext, time.strftime("%Y-%m-%d", tm)


def _md5(path):
    h = hashlib.md5()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def list_card(src, include_all=False):
    out = []
    for d, _dirs, files in os.walk(src):
        for n in files:
            if n.startswith("."):
                continue
            ext = os.path.splitext(n)[1].lower()
            if ext in RAW_EXTENSIONS or (include_all and ext in MEDIA_EXTRA):
                out.append(os.path.join(d, n))
    out.sort(key=natural_key)
    return out


class ImportWorker(QThread):
    progress = Signal(int, int, str)
    done = Signal(object)

    def __init__(self, src, dest, backup=None, template="{name}", date_folders=True,
                 include_all=False, verify=False, parent=None):
        super().__init__(parent)
        self.src, self.dest, self.backup = src, dest, backup
        self.template, self.date_folders = template, date_folders
        self.include_all, self.verify = include_all, verify
        self._stop = False

    def stop(self):
        self._stop = True

    def _guard(self, target):
        s = os.path.normcase(os.path.abspath(self.src)).rstrip("\\/") + os.sep
        if os.path.normcase(os.path.abspath(target)).startswith(s):
            raise PermissionError("refusing to write onto the card")

    def _copy(self, src, dst):
        self._guard(dst)
        if os.path.exists(dst):
            a, b = os.stat(src), os.stat(dst)
            if a.st_size == b.st_size and abs(a.st_mtime - b.st_mtime) < 2.1:
                return "skipped"
            stem, ext = os.path.splitext(dst)
            i = 1
            while os.path.exists(f"{stem}-{i}{ext}"):
                i += 1
            dst = f"{stem}-{i}{ext}"
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        tmp = dst + ".imai-part"
        shutil.copy2(src, tmp)
        if os.path.getsize(tmp) != os.path.getsize(src) or (self.verify and _md5(tmp) != _md5(src)):
            os.remove(tmp)
            raise OSError(f"verification failed for {os.path.basename(src)}")
        os.replace(tmp, dst)
        return "copied"

    def run(self):
        files = list_card(self.src, self.include_all)
        side: dict[tuple[str, str], list[str]] = {}
        for d, _dirs, fs in os.walk(self.src):
            for n in fs:
                if os.path.splitext(n)[1].lower() in SIDECAR_EXTENSIONS:
                    side.setdefault((d, n.lower().split(".")[0]), []).append(os.path.join(d, n))
        res = {"copied": 0, "skipped": 0, "errors": [], "dest": self.dest, "backup": self.backup,
               "folders": set()}
        n = len(files)
        for i, f in enumerate(files):
            if self._stop:
                res["errors"].append("cancelled")
                break
            try:
                meta = read_meta(f) if os.path.splitext(f)[1].lower() in RAW_EXTENSIONS else {}
            except Exception:                              # noqa: BLE001
                meta = {}
            name, day = render_name(self.template, f, meta, i + 1)
            sub = day if self.date_folders else ""
            for root in [self.dest] + ([self.backup] if self.backup else []):
                folder = os.path.join(root, sub)
                try:
                    r = self._copy(f, os.path.join(folder, name))
                    if root == self.dest:
                        res[r] += 1
                        res["folders"].add(folder)
                    d, base = os.path.split(f)
                    for sc in side.get((d, base.lower().split(".")[0]), []):
                        scn = os.path.basename(sc)
                        suffix = scn[len(base):] if scn.lower().startswith(base.lower()) else os.path.splitext(scn)[1]
                        target = (os.path.join(folder, name) + suffix) if scn.lower().startswith(base.lower()) \
                            else os.path.join(folder, os.path.splitext(name)[0] + suffix)
                        self._copy(sc, target)
                except Exception as ex:                    # noqa: BLE001
                    res["errors"].append(f"{os.path.basename(f)} → {root}: {ex}")
            self.progress.emit(i + 1, n, os.path.basename(f))
        res["folders"] = sorted(res["folders"])
        self.done.emit(res)
