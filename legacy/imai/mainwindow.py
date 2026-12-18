# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Imai main window: big viewer (or burst grid / compare), info panel on the right, filmstrip below."""
from __future__ import annotations

import os

from PySide6.QtCore import QSettings, Qt, QTimer
from PySide6.QtGui import QGuiApplication
from PySide6.QtWidgets import (QMainWindow,
                               QSplitter, QStackedWidget, QVBoxLayout, QWidget)

from . import __app_name__
from .assist import KEEPER
from .loader import PreviewStore
from .rawfile import (describe)
from .session import PICK, REJECT, Session
from .survey import SurveyView
from .viewer import ImageView
from .widgets import GREEN, RED, BurstGrid, Filmstrip, InfoPanel

from .ui_common import (FILTERS, PEAK_COLORS, SHORTCUTS, analysis_available, natural_key, scan_folder, stars)
from .dialogs import (ImportDialog, OutputDialog, SettingsDialog, default_cache_root)
from .mw_actions import ActionsMixin
from .mw_assist import AssistMixin
from .mw_cull import CullMixin
from .mw_display import DisplayMixin
from .mw_folders import FoldersMixin
from .mw_viewaids import ViewAidsMixin

# re-exported for tests and older imports
__all__ = ['MainWindow', 'FILTERS', 'PEAK_COLORS', 'SHORTCUTS', 'analysis_available', 'natural_key', 'scan_folder',
           'stars', 'ImportDialog', 'OutputDialog', 'SettingsDialog', 'default_cache_root']


class MainWindow(ActionsMixin, FoldersMixin, DisplayMixin, CullMixin, ViewAidsMixin, AssistMixin, QMainWindow):
    """The application window. Behaviour is split across the mixins by topic; state lives here."""

    def __init__(self, initial_folder=None):
        super().__init__()
        self.s = QSettings("Imai", "Imai")
        self.setWindowTitle(__app_name__)
        self.setAcceptDrops(True)
        self.input_dir = None
        self.session: Session | None = None
        self.files: list = []
        self.sidecars: dict = {}
        self.order: list = []
        self.pos = -1
        self._dir = 1
        self._shown = (None, None)
        self._shown2 = (None, None)
        self._raw_for = None
        self._in_display = False
        self._syncing = False
        self.meta_all: dict = {}
        self.bursts: dict = {}           # path -> group list
        self.burst_index: dict = {}      # path -> burst number
        self.quick: dict = {}            # quick filters
        self.scanner = None
        self.cache = None
        self.pinned = None               # compare mode: frame pinned on the left
        self.compare_burst = None        # burst being compared (None = single-frame compare)
        self._pin_auto = False           # re-pin to the sharpest once scores arrive
        self.burst_mode = False
        self.show_af = self.s.value("show_af", False, type=bool)
        self.show_clip = False
        self.show_peak = False
        self._clip_cache = (None, None)
        self._peak_cache = {}
        self.survey_mode = False
        self._survey_start = 0
        self.groups: list = []
        self.suggest: dict = {}          # first pass: path -> keeper / blurry
        self.flags: dict = {}            # last pass: path -> [issues]
        self.tail: dict = {}             # moved to the end of the filmstrip: path -> "first" | "last"
        self._suggest_done = False
        self._analysing = False
        self._suggest_after_scan = None
        self._assist_text = ""
        self._peek_state = None
        self.importer = None

        self.store = PreviewStore(self)
        scr = QGuiApplication.primaryScreen()
        if scr:
            g = scr.size() * scr.devicePixelRatio()
            self.store.screen_edge = int(min(4096, max(1600, max(g.width(), g.height()))))
        self.store.imageReady.connect(self._on_image)
        self.store.infoReady.connect(self._on_info)
        self.store.histReady.connect(self._on_hist)
        self.store.sharpReady.connect(self._on_sharp)
        self.store.rawStatsReady.connect(self._on_rawstats)
        self.store.loadFailed.connect(self._on_failed)

        # ---- layout ----
        self.view = ImageView()
        self.view.keep_zoom = self.s.value("keep_zoom", False, type=bool)
        self.view.zoomChanged.connect(self._on_zoom)
        self.view.viewChanged.connect(lambda: self._sync(self.view, self.view2))
        self.view2 = ImageView()
        self.view2.zoomChanged.connect(lambda: self._sync(self.view2, self.view))
        self.view2.viewChanged.connect(lambda: self._sync(self.view2, self.view))
        self.view2.hide()
        self.views = QSplitter(Qt.Orientation.Horizontal)
        self.views.addWidget(self.view2)
        self.views.addWidget(self.view)
        self.grid = BurstGrid()
        self.grid.itemClicked.connect(self._grid_clicked)
        self.grid.itemDoubleClicked.connect(self._grid_double_clicked)
        self.stack = QStackedWidget()
        self.stack.addWidget(self.views)
        self.stack.addWidget(self.grid)
        self.survey = SurveyView()
        self.survey.activated.connect(self._survey_clicked)
        self.survey.zoomed.connect(self._survey_zoomed)
        self.stack.addWidget(self.survey)

        self.panel = InfoPanel()
        self.panel.pickClicked.connect(lambda: self.decide(PICK))
        self.panel.rejectClicked.connect(lambda: self.decide(REJECT))
        self.panel.clearClicked.connect(lambda: self.decide(None))
        self.strip = Filmstrip()
        self.strip.itemClicked.connect(lambda it: self.show_pos(self.strip.row(it)))
        self.strip.horizontalScrollBar().valueChanged.connect(lambda _: self._thumb_timer.start())

        left = QWidget()
        lv = QVBoxLayout(left)
        lv.setContentsMargins(0, 0, 0, 0)
        lv.setSpacing(0)
        lv.addWidget(self.stack, 1)
        lv.addWidget(self.strip)
        split = QSplitter(Qt.Orientation.Horizontal)
        split.addWidget(left)
        split.addWidget(self.panel)
        split.setStretchFactor(0, 1)
        split.setStretchFactor(1, 0)
        split.setCollapsible(0, False)
        self.setCentralWidget(split)
        self.panel.setVisible(self.s.value("show_info", True, type=bool))
        self.strip.setVisible(self.s.value("show_strip", True, type=bool))

        self._full_timer = QTimer(self)
        self._full_timer.setSingleShot(True)
        self._full_timer.setInterval(350)
        self._full_timer.timeout.connect(self._preload_full)
        self._thumb_timer = QTimer(self)
        self._thumb_timer.setSingleShot(True)
        self._thumb_timer.setInterval(120)
        self._thumb_timer.timeout.connect(self._request_thumbs)
        self._burst_timer = QTimer(self)
        self._burst_timer.setSingleShot(True)
        self._burst_timer.setInterval(400)
        self._burst_timer.timeout.connect(self._regroup)

        self._build_actions()
        self._build_status()
        self._apply_settings()
        from PySide6.QtWidgets import QApplication
        QApplication.instance().installEventFilter(self)

        geo = self.s.value("geometry")
        if geo:
            self.restoreGeometry(geo)
        else:
            self.resize(1500, 950)
        self.view.show_message("Open a folder of RAW files  (Ctrl+O)\nor drop a folder onto this window")
        if initial_folder and os.path.isdir(initial_folder):
            QTimer.singleShot(0, lambda: self.open_input(initial_folder))

    # ------------------------------------------------------------------ navigation
    @property
    def cur(self):
        return self.order[self.pos] if 0 <= self.pos < len(self.order) else None

    def _rel(self, path):
        return os.path.relpath(path, self.input_dir)

    def _state(self, path):
        return self.session.states.get(self._rel(path)) if self.session else None

    def go(self, delta):
        if not self.order:
            return
        n = self.pos + delta
        if self.pinned and self.compare_burst is not None and 0 <= n < len(self.order) \
                and self.order[n] == self.pinned:
            n += delta                    # don't compare the pinned frame with itself
        if n >= len(self.order):
            self._end_of_list()
            return
        self.show_pos(max(0, n))

    def next_undecided(self):
        if not self.order:
            return
        n = len(self.order)
        for k in range(1, n + 1):
            j = (self.pos + k) % n
            if self._state(self.order[j]) is None:
                self.show_pos(j)
                return
        self.statusBar().showMessage("Every photo has a decision 🎉", 4000)

    def show_pos(self, pos):
        if not self.order:
            return
        pos = max(0, min(len(self.order) - 1, pos))
        self._dir = 1 if pos >= self.pos else -1
        self.pos = pos
        path = self.cur
        if self.pinned and self.compare_burst is not None and path not in self.compare_burst:
            left = self.pinned
            note = "" if self._state(left) else f"  ({os.path.basename(left)}, the pinned frame, is still undecided.)"
            self._leave_compare("New burst — compare closed." + note)
        if self._raw_for != path:
            self._raw_for = None
        if self.cache:
            self.cache.set_focus(path)
        self._display_best(new_photo=True)
        self._prefetch()
        self._refresh_current_ui()
        self.strip.blockSignals(True)
        self.strip.setCurrentRow(pos)
        self.strip.blockSignals(False)
        self.strip.center_on(pos)
        if self.burst_mode:
            self._show_grid()
        if self.survey_mode:
            self._survey_refresh()
        self._thumb_timer.start()

    def _refresh_current_ui(self):
        path = self.cur
        if not path:
            return
        self.panel.name.setText(os.path.basename(path))
        sub = os.path.dirname(self._rel(path))
        self.panel.position.setText(f"{self.pos + 1} of {len(self.order)}" + (f"   ·   {sub}" if sub not in ("", ".") else ""))
        self._update_info(path)
        self._update_hist(path)
        self._update_closeup()
        st = self._state(path)
        self.panel.set_state(st)
        self.view.set_badge({PICK: "✓ PICK", REJECT: "✕ REJECT"}.get(st, ""), {PICK: GREEN, REJECT: RED}.get(st, ""))
        self.view.set_info(self._overlay_text(path))
        if self.pinned:
            pst = self._state(self.pinned)
            self.view2.set_info({PICK: "✓ PICK  ·  ", REJECT: "✕ REJECT  ·  "}.get(pst, "") + "PINNED  ·  "
                                + self._overlay_text(self.pinned))
        self._update_status()

    def _overlay_text(self, path):
        parts = [os.path.basename(path)]
        g = self._burst(path)
        if len(g) > 1:
            parts.append(f"burst {self.burst_index.get(path, 0)} · {g.index(path) + 1}/{len(g)}")
        pct, best = self._rel_sharp(path)
        if pct is not None and len(g) > 1:
            parts.append(f"sharpness {pct}%" + ("  ★ sharpest" if best else ""))
        if self.session:
            r = self.session.ratings.get(self._rel(path), 0)
            if r:
                parts.append("★" * r)
            lab = self.session.labels.get(self._rel(path))
            if lab:
                parts.append(lab)
        return "   ·   ".join(parts)

    def _update_info(self, path):
        meta = self._meta(path)
        rows = []
        if self.session:
            rel = self._rel(path)
            r = self.session.ratings.get(rel, 0)
            rows.append(("Rating", stars(r) or "–  (keys 1-5)"))
            lab = self.session.labels.get(rel)
            if lab:
                rows.append(("Label", lab))
        g = self._burst(path)
        if len(g) > 1:
            rows.append(("Burst", f"#{self.burst_index.get(path, 0)}, frame {g.index(path) + 1} of {len(g)}"))
        pct, best = self._rel_sharp(path)
        if pct is not None:
            rows.append(("Sharpness", (f"{pct}% of burst best" + ("  ★" if best else "")) if len(g) > 1
                         else f"{self.store.sharp.get(path):.0f}"))
        sug = self.suggest.get(path)
        if sug:
            rows.append(("First pass", "◆ suggested keeper" if sug == KEEPER else "≈ looks soft"))
        for msg in self.flags.get(path, []):
            rows.append(("Last pass ⚑", msg))
        if meta is None:
            rows.append(("", "reading…"))
        else:
            rows += describe(meta, self.store.preview_size.get(path))
        self.panel.set_rows(rows)

    def _update_status(self):
        self.st_pos.setText(f"  {self.pos + 1} / {len(self.order)}  " if self.order else "")
        if self.session:
            p, r = self.session.counts()
            und = len(self.files) - p - r
            txt = f"Picks {p}   ·   Rejects {r}   ·   Undecided {und}   (of {len(self.files)})"
            self.st_counts.setText(txt)


    def _on_copy_queue(self, n):
        self.st_copy.setText(f"   copying {n}…" if n else "   ✓ all copies written")

    # ------------------------------------------------------------------ window events
    def dragEnterEvent(self, e):
        if e.mimeData().hasUrls():
            e.acceptProposedAction()

    def dropEvent(self, e):
        for u in e.mimeData().urls():
            p = u.toLocalFile()
            if os.path.isdir(p):
                self.open_input(p)
                return
            if os.path.isfile(p):
                self.open_input(os.path.dirname(p))
                return

    def closeEvent(self, e):
        self.s.setValue("geometry", self.saveGeometry())
        if self.importer and self.importer.isRunning():
            self.importer.stop()
            self.importer.wait(10000)
        if self.session:
            n = self.session.worker.pending()
            if n:
                self.statusBar().showMessage(f"Finishing {n} copies…")
                QGuiApplication.processEvents()
            self.session.close()
        self._stop_background()
        self.store.shutdown()
        super().closeEvent(e)
