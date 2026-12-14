# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Main window: opening folders, sessions, background scans, bursts, filters, filmstrip text."""
from __future__ import annotations

import os
import shutil

from PySide6.QtCore import QTimer, QUrl
from PySide6.QtGui import QDesktopServices
from PySide6.QtWidgets import (QFileDialog, QMessageBox)

from . import __app_name__
from .assist import BLURRY, KEEPER
from .background import CardCache, MetaScanner, group_bursts, is_removable
from .loader import THUMB
from .rawfile import (capture_ts, lens_name)
from .session import PICK, REJECT, Session, is_within
from .widgets import GREEN, RED, FilterDialog
from .xmp import LABEL_COLORS

from .ui_common import (FILTERS, scan_folder)
from .dialogs import (OutputDialog, default_cache_root)


class FoldersMixin:
    """Main window: opening folders, sessions, background scans, bursts, filters, filmstrip text. Mixed into MainWindow (see mainwindow.py)."""

    # ------------------------------------------------------------------ folders
    def open_input(self, folder=None, recursive=None):
        if folder is None:
            folder = QFileDialog.getExistingDirectory(self, "Open a folder of RAW files",
                                                      self.s.value("last_input", os.path.expanduser("~")))
            if not folder:
                return
        folder = os.path.normpath(folder)
        if recursive is None:
            recursive = self.s.value("recursive", False, type=bool)
        files, sidecars = scan_folder(folder, recursive)
        if not files:
            QMessageBox.information(self, __app_name__,
                                    "No RAW files found in this folder."
                                    + ("" if recursive else "\n\nTip: enable “Include subfolders” in Settings "
                                       "if your RAWs are in subfolders (e.g. DCIM/100NZ8_)."))
            return
        out = self._ask_output(folder)
        if not out:
            return
        if not self._start_session(folder, out):
            return
        self._stop_background()
        self.input_dir = folder
        self.s.setValue("last_input", folder)
        self.files, self.sidecars = files, sidecars
        self.store.cancel_pending()
        self.store.cancel_pending(thumbs=True)
        self._raw_for = None
        self.pinned = None
        self.compare_act.setChecked(False)
        self.meta_all, self.bursts, self.burst_index, self.quick = {}, {}, {}, {}
        self.groups, self.suggest, self.flags, self._suggest_done = [], {}, {}, False
        self.tail = {}
        self._peak_cache = {}
        if self.survey_mode:
            self.survey_act.setChecked(False)
        self._clip_cache = (None, None)
        self._update_filter_label()
        self._start_background(folder, files)
        self.filter_box.blockSignals(True)
        self.filter_box.setCurrentIndex(0)
        self.filter_box.blockSignals(False)
        self._rebuild_order(keep=False)
        self.setWindowTitle(f"{__app_name__} — {folder}")
        first = next((i for i, p in enumerate(self.order) if self._state(p) is None), 0)
        self.show_pos(first)
        if self.s.value("first_pass", "suggest") != "off":
            self._analyse_folder()

    def _start_background(self, folder, files):
        self.scanner = MetaScanner(files, self)
        self.scanner.batch.connect(self._on_meta_batch)
        self.scanner.progress.connect(self._on_scan_progress)
        self.scanner.start()
        mode = self.s.value("cache_mode", "auto")
        if mode == "always" or (mode == "auto" and is_removable(folder)):
            root = self.s.value("cache_dir", default_cache_root())
            need = sum(os.path.getsize(p) for p in files if os.path.exists(p))
            try:
                os.makedirs(root, exist_ok=True)
                free = shutil.disk_usage(root).free
            except OSError:
                free = 0
            if free < need + (2 << 30):
                self.statusBar().showMessage("Not enough free space for the card cache - reading from the card.", 8000)
            else:
                import hashlib
                tag = hashlib.sha1(folder.encode("utf-8", "replace")).hexdigest()[:12]
                cdir = os.path.join(root, tag)
                if is_within(cdir, folder):
                    return
                self.cache = CardCache(files, folder, cdir, self)
                self.cache.progress.connect(self._on_cache_progress)
                self.cache.start()
                self.store.resolver = self.cache.resolve

    def _stop_background(self):
        if self.scanner:
            self.scanner.stop()
            self.scanner.wait(3000)
            self.scanner = None
        if self.cache:
            self.store.resolver = lambda p: p
            self.cache.stop()
            self.cache.wait(15000)
            self.cache.cleanup(self.s.value("cache_dir", default_cache_root()))
            self.cache = None
        self.st_bg.setText("")

    def _src(self, path):
        return self.cache.resolve(path) if self.cache else path

    def _ask_output(self, folder):
        last = self.s.value("last_output", "")
        parent, name = os.path.split(folder.rstrip("\\/"))
        suggestion = last if last and os.path.isdir(last) and not is_within(last, folder) \
            else os.path.join(parent, f"{name} - Imai sorted")
        dlg = OutputDialog(folder, suggestion, self)
        while dlg.exec():
            out = dlg.path()
            if not out:
                continue
            if is_within(out, folder):
                QMessageBox.warning(self, __app_name__, "Please choose an output folder outside the input "
                                    "folder — Imai never writes into the input folder.")
                continue
            try:
                os.makedirs(out, exist_ok=True)
            except OSError as ex:
                QMessageBox.warning(self, __app_name__, f"Can't create the output folder:\n{ex}")
                continue
            self.s.setValue("last_output", out)
            return out
        return None

    def _start_session(self, folder, out):
        try:
            sess = Session(folder, out, self.s.value("pick_name", "Picks"), self.s.value("reject_name", "Rejects"),
                           self.s.value("sidecars", True, type=bool), self)
        except ValueError as ex:
            QMessageBox.warning(self, __app_name__, str(ex))
            return False
        if self.session:
            self.session.close()
        self.session = sess
        sess.worker.queueChanged.connect(self._on_copy_queue)
        sess.worker.failed.connect(lambda m: self.statusBar().showMessage("⚠ " + m, 8000))
        self.st_out.setText(f"Output: {out}")
        return True

    def change_output(self):
        if not self.input_dir:
            self.open_input()
            return
        out = self._ask_output(self.input_dir)
        if out and self._start_session(self.input_dir, out):
            self._refresh_entries(self.order)
            self._refresh_current_ui()

    def open_output_folder(self):
        if self.session:
            QDesktopServices.openUrl(QUrl.fromLocalFile(self.session.output_dir))

    # ------------------------------------------------------------------ metadata, bursts, filters
    def _on_meta_batch(self, batch):
        self.meta_all.update(batch)
        self._burst_timer.start()

    def _on_scan_progress(self, i, n):
        self._scan_text = "" if i >= n else f"reading details {i}/{n}"
        self._update_bg_status()
        if i >= n:
            self._regroup()
            if self.quick:
                self._rebuild_order()
            if self._suggest_after_scan is not None and not self._analysing \
                    and all(p in self.store.sharp or p in self.store.errors for p in self.files):
                ask = self._suggest_after_scan
                self._suggest_after_scan = None
                QTimer.singleShot(0, lambda: self._compute_suggestions(ask=ask))

    def _on_cache_progress(self, i, n):
        self._cache_text = "card cached ✓" if i >= n else f"caching card {i}/{n}"
        self._update_bg_status()

    def _update_bg_status(self):
        parts = [t for t in (getattr(self, "_scan_text", ""), getattr(self, "_cache_text", "") if self.cache else "",
                             self._assist_text) if t]
        self.st_bg.setText("   ·   ".join(parts))

    def _regroup(self):
        gap = float(self.s.value("burst_gap", 1.0))
        groups = group_bursts(self.files, self.meta_all, gap)
        self.bursts, self.burst_index = {}, {}
        self.groups = groups
        n = 0
        for g in groups:
            if len(g) > 1:
                n += 1
            for p in g:
                self.bursts[p] = g
                self.burst_index[p] = n if len(g) > 1 else 0
        if self._suggest_done:
            self._compute_suggestions(ask=False)
        self._refresh_entries(self.order)
        if self.cur:
            self._refresh_current_ui()
            if self.burst_mode:
                self._show_grid()

    def _burst(self, path):
        return self.bursts.get(path, [path]) if path else []

    def _meta(self, path):
        return self.store.meta.get(path) or self.meta_all.get(path)

    def _passes(self, path):
        q = self.quick
        if not q:
            return True
        rel = self._rel(path)
        if q.get("min_rating") and self.session and self.session.ratings.get(rel, 0) < q["min_rating"]:
            return False
        if q.get("label") and self.session and self.session.labels.get(rel) != q["label"]:
            return False
        m = self.meta_all.get(path)
        if m is None:
            return True
        iso = m.get("iso") or 0
        if q.get("iso_min") and iso < q["iso_min"]:
            return False
        if q.get("iso_max") and iso > q["iso_max"]:
            return False
        if q.get("lens") and lens_name(m) != q["lens"]:
            return False
        if q.get("t_from"):
            t = capture_ts(m)
            if t is None or not (q["t_from"] <= t <= q["t_to"] + 0.999):
                return False
        return True

    def open_filters(self):
        if not self.files:
            return
        lenses = {lens_name(m) for m in self.meta_all.values() if lens_name(m)}
        times = [t for t in (capture_ts(m) for m in self.meta_all.values()) if t]
        dlg = FilterDialog(self.quick, lenses, min(times) if times else None, max(times) if times else None, self)
        if dlg.exec():
            self.quick = dlg.result_filters()
            self._update_filter_label()
            self._rebuild_order()

    def clear_filters(self):
        self.quick = {}
        self._update_filter_label()
        self._rebuild_order()

    def _update_filter_label(self):
        self.filter_act.setText(f"⛃ Filters ({len(self.quick)})" if self.quick else "⛃ Filters")

    def _rebuild_order(self, keep=True):
        cur = self.cur if keep else None
        f = FILTERS[self.filter_box.currentIndex()]
        want = {"Undecided": None, "Picks": PICK, "Rejects": REJECT}
        if f.startswith("Suggested keepers"):
            base = [p for p in self.files if self.suggest.get(p) == KEEPER]
        elif f.startswith("Likely soft"):
            base = [p for p in self.files if self.suggest.get(p) == BLURRY]
        elif f.startswith("Last-pass"):
            base = [p for p in self.files if p in self.flags]
        elif f == "All photos":
            base = self.files
        else:
            base = [p for p in self.files if self._state(p) == want[f]]
        order = [p for p in base if self._passes(p)]
        if self.tail:
            inset = set(order)
            order = [p for p in order if p not in self.tail] + [p for p in self.tail if p in inset]
        self.order = order
        self.strip.populate(self.order)
        self._refresh_entries(self.order)
        for p in self.order:
            th = self.store.get(p, THUMB)
            if th:
                self.strip.set_thumb(p, th[0])
        if not self.order:
            self.pos = -1
            self._shown = (None, None)
            self.view.clear("No photos match the current filters.")
            self.panel.set_rows([])
            self._update_status()
            return
        if keep:
            self.pos = -1
            self.show_pos(self.order.index(cur) if cur in self.order else 0)

    # ------------------------------------------------------------------ text for filmstrip / grid / panel
    def _rel_sharp(self, path):
        """(percent of burst's best, is_best) or (None, False)."""
        s = self.store.sharp.get(path)
        if s is None:
            return None, False
        g = self._burst(path)
        scores = [self.store.sharp.get(p) for p in g]
        known = [x for x in scores if x is not None]
        best = max(known) if known else 0
        if best <= 0:
            return None, False
        return round(100 * s / best), (len(g) > 1 and s >= best and len(known) == len(g))

    def _entry(self, path):
        st = self._state(path)
        rel = self._rel(path) if self.session else ""
        r = self.session.ratings.get(rel, 0) if self.session else 0
        lab = self.session.labels.get(rel) if self.session else None
        name = os.path.basename(path)
        mark = {PICK: "✓ ", REJECT: "✕ "}.get(st, "")
        pct, best = self._rel_sharp(path)
        sug = {KEEPER: "◆", BLURRY: "≈soft"}.get(self.suggest.get(path), "")
        line2 = " ".join(x for x in (("★" * r) if r else "", f"◉{pct}" + ("★" if best else "") if pct is not None and len(self._burst(path)) > 1 else "",
                                      sug, "⚑" if path in self.flags else "", "●" if lab else "") if x)
        color = {PICK: GREEN, REJECT: RED}.get(st) or (LABEL_COLORS.get(lab) if lab else "#aab4be")
        moved = {"first": "⤓", "last": "⤓⚑"}.get(self.tail.get(path), "")
        if moved:
            line2 = (moved + " " + line2).strip()
        return mark + name + ("\n" + line2 if line2 else ""), color

    def _border(self, path):
        st = self._state(path)
        if self.tail.get(path) == "last" and st == PICK:
            return "culled"              # flagged by the last pass: still picked until you decide
        return {PICK: "pick", REJECT: "reject"}.get(st)

    def _refresh_entries(self, paths):
        for p in paths:
            text, color = self._entry(p)
            b = self.burst_index.get(p, 0)
            tint = ("#1c2630" if b % 2 else "#251f18") if b else None
            border = self._border(p)
            self.strip.set_entry(p, text, color, tint, border)
            if self.burst_mode:
                self.grid.set_entry(p, text, color, border)

