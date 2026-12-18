# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""
Culling session: remembers decisions and mirrors them as COPIES in the output
folder. The input folder is never written to — every file operation is
checked to land inside the output folder.
"""
from __future__ import annotations

import json
import os
import queue
import shutil
import threading
import time

from PySide6.QtCore import QObject, QThread, QTimer, Signal

from . import xmp

PICK, REJECT = "pick", "reject"
SESSION_FILE = ".imai-session.json"


def norm(p):
    return os.path.normcase(os.path.abspath(p))


def is_within(child, parent):
    c, p = norm(child), norm(parent)
    return c == p or c.startswith(p.rstrip("\\/") + os.sep)


class CopyWorker(QThread):
    """Serial file copier: one disk stream at a time is fastest on cards and HDDs."""
    queueChanged = Signal(int)
    failed = Signal(str)

    def __init__(self, output_root, forbidden_root, parent=None):
        super().__init__(parent)
        self.output_root = output_root
        self.forbidden_root = forbidden_root
        self.q: queue.Queue = queue.Queue()
        self._pending = 0
        self._lock = threading.Lock()

    def pending(self):
        with self._lock:
            return self._pending

    def submit(self, op):
        with self._lock:
            self._pending += 1
        self.q.put(op)
        self.queueChanged.emit(self.pending())

    def finish(self):
        self.q.put(None)

    def _guard(self, path):
        if not is_within(path, self.output_root) or is_within(path, self.forbidden_root):
            raise PermissionError(f"refusing to write outside the output folder: {path}")

    def run(self):
        while True:
            op = self.q.get()
            if op is None:
                return
            try:
                kind = op[0]
                if kind == "copy":
                    _, src, dst = op
                    self._guard(dst)
                    if os.path.exists(dst) and _same_file(src, dst):
                        pass
                    else:
                        os.makedirs(os.path.dirname(dst), exist_ok=True)
                        tmp = dst + ".imai-part"
                        shutil.copy2(src, tmp)
                        os.replace(tmp, dst)
                elif kind == "xmp":
                    _, path, rating, label = op
                    self._guard(path)
                    xmp.write(path, rating, label)
                elif kind == "delete":
                    _, path = op
                    self._guard(path)
                    if os.path.isfile(path):
                        os.remove(path)
            except Exception as ex:                        # noqa: BLE001
                self.failed.emit(f"{op[0]} failed: {ex}")
            finally:
                with self._lock:
                    self._pending -= 1
                self.queueChanged.emit(self.pending())


def _same_file(a, b):
    try:
        sa, sb = os.stat(a), os.stat(b)
        return sa.st_size == sb.st_size and abs(sa.st_mtime - sb.st_mtime) < 2.1
    except OSError:
        return False


class Session(QObject):
    changed = Signal(str)            # relative path

    def __init__(self, input_dir, output_dir, pick_name="Picks", reject_name="Rejects",
                 copy_sidecars=True, parent=None):
        super().__init__(parent)
        self.input_dir = os.path.abspath(input_dir)
        self.output_dir = os.path.abspath(output_dir)
        self.pick_dir = os.path.join(self.output_dir, pick_name)
        self.reject_dir = os.path.join(self.output_dir, reject_name)
        self.copy_sidecars = copy_sidecars
        for d in (self.output_dir, self.pick_dir, self.reject_dir):
            if is_within(d, self.input_dir):
                raise ValueError("The output folder can't be inside the input folder — "
                                 "Imai never writes into your input folder.")
        if is_within(self.input_dir, self.pick_dir) or is_within(self.input_dir, self.reject_dir):
            raise ValueError("The input folder can't be one of the output's Picks/Rejects folders.")
        self.states: dict = {}
        self.dests: dict = {}
        self.ratings: dict = {}
        self.labels: dict = {}
        self._batch = 0
        self.undo_stack: list = []
        self.worker = CopyWorker(self.output_dir, self.input_dir, self)
        self.worker.start()
        self._save_timer = QTimer(self)
        self._save_timer.setSingleShot(True)
        self._save_timer.setInterval(600)
        self._save_timer.timeout.connect(self.save)
        self._load()

    # ---- persistence -------------------------------------------------------
    @property
    def session_path(self):
        return os.path.join(self.output_dir, SESSION_FILE)

    def _read_all(self):
        try:
            with open(self.session_path, encoding="utf-8") as f:
                data = json.load(f)
            if isinstance(data, dict) and isinstance(data.get("sessions"), dict):
                return data
        except (OSError, ValueError):
            pass
        return {"version": 1, "sessions": {}}

    def _load(self):
        s = self._read_all()["sessions"].get(norm(self.input_dir), {})
        for rel, rec in s.get("files", {}).items():
            if rec.get("s") in (PICK, REJECT):
                self.states[rel] = rec["s"]
                self.dests[rel] = list(rec.get("d", []))
            if rec.get("r"):
                self.ratings[rel] = int(rec["r"])
            if rec.get("l"):
                self.labels[rel] = rec["l"]

    def save(self):
        data = self._read_all()
        data["sessions"][norm(self.input_dir)] = {
            "input": self.input_dir,
            "updated": time.strftime("%Y-%m-%d %H:%M:%S"),
            "files": {rel: {"s": self.states.get(rel), "d": self.dests.get(rel, []),
                            "r": self.ratings.get(rel, 0), "l": self.labels.get(rel)}
                      for rel in set(self.states) | set(self.ratings) | set(self.labels)},
        }
        os.makedirs(self.output_dir, exist_ok=True)
        tmp = self.session_path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(data, f, indent=1)
        os.replace(tmp, self.session_path)

    # ---- decisions -----------------------------------------------------------
    def counts(self):
        p = sum(1 for s in self.states.values() if s == PICK)
        return p, len(self.states) - p

    def _reserved(self):
        r: set[str] = set()
        for lst in self.dests.values():
            r.update(norm(d) for d in lst)
        return r

    def _dest_for(self, src, folder, reserved):
        name = os.path.basename(src)
        stem, ext = os.path.splitext(name)
        cand = os.path.join(folder, name)
        i = 2
        while True:
            n = norm(cand)
            if n not in reserved and (not os.path.exists(cand) or _same_file(src, cand)):
                return cand
            cand = os.path.join(folder, f"{stem} ({i}){ext}")
            i += 1

    def new_batch(self):
        self._batch += 1
        return self._batch

    def set_state(self, rel, src, sidecars=(), new=None, record_undo=True, batch=None):
        old = self.states.get(rel)
        if old == new:
            return False
        if record_undo:
            self.undo_stack.append((rel, src, tuple(sidecars), old, batch))
            del self.undo_stack[:-1000]
        for d in self.dests.pop(rel, []):
            self.worker.submit(("delete", d))
        if new in (PICK, REJECT):
            folder = self.pick_dir if new == PICK else self.reject_dir
            reserved = self._reserved()
            main = self._dest_for(src, folder, reserved)
            dests = [main]
            self.worker.submit(("copy", src, main))
            if self.copy_sidecars:
                raw_name = os.path.basename(src)
                main_stem, _ = os.path.splitext(main)
                for sc in sidecars:
                    sc_name = os.path.basename(sc)
                    if sc_name.lower().startswith(raw_name.lower()):        # DSC_1.NEF.xmp
                        d = main + sc_name[len(raw_name):]
                    else:                                                     # DSC_1.xmp
                        d = main_stem + os.path.splitext(sc_name)[1]
                    dests.append(d)
                    self.worker.submit(("copy", sc, d))
            self.dests[rel] = dests
            self.states[rel] = new
            if self.ratings.get(rel) or self.labels.get(rel):
                self._queue_xmp(rel)
        else:
            self.states.pop(rel, None)
        self._save_timer.start()
        self.changed.emit(rel)
        return True

    def undo(self):
        """Undo the last decision (or the whole group from a 'keep best, reject rest')."""
        if not self.undo_stack:
            return None
        rel, src, sidecars, old, batch = self.undo_stack.pop()
        self.set_state(rel, src, sidecars, old, record_undo=False)
        first = rel
        while batch is not None and self.undo_stack and self.undo_stack[-1][4] == batch:
            rel, src, sidecars, old, _ = self.undo_stack.pop()
            self.set_state(rel, src, sidecars, old, record_undo=False)
            first = rel
        return first

    # ---- ratings / labels --------------------------------------------------------
    def _xmp_path(self, rel):
        return os.path.splitext(self.dests[rel][0])[0] + ".xmp"

    def _queue_xmp(self, rel):
        if not self.dests.get(rel):
            return
        xp = self._xmp_path(rel)
        if norm(xp) not in {norm(d) for d in self.dests[rel]}:
            self.dests[rel].append(xp)
        self.worker.submit(("xmp", xp, self.ratings.get(rel, 0), self.labels.get(rel)))

    def set_rating(self, rel, rating):
        if rating:
            self.ratings[rel] = int(rating)
        else:
            self.ratings.pop(rel, None)
        self._queue_xmp(rel)
        self._save_timer.start()
        self.changed.emit(rel)

    def set_label(self, rel, label):
        if label:
            self.labels[rel] = label
        else:
            self.labels.pop(rel, None)
        self._queue_xmp(rel)
        self._save_timer.start()
        self.changed.emit(rel)

    def close(self):
        self._save_timer.stop()
        try:
            self.save()
        except OSError:
            pass
        self.worker.finish()
        self.worker.wait()
