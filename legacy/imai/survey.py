# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Survey: 2-4 frames side by side at the same zoom, panning together."""
from __future__ import annotations

from PySide6.QtCore import Signal
from PySide6.QtWidgets import QGridLayout, QWidget

from .viewer import ImageView

ACTIVE = "#ffb547"


class SurveyView(QWidget):
    activated = Signal(int)          # index of the clicked frame
    zoomed = Signal()

    def __init__(self, parent=None):
        super().__init__(parent)
        self.grid = QGridLayout(self)
        self.grid.setContentsMargins(2, 2, 2, 2)
        self.grid.setSpacing(4)
        self.views: list[ImageView] = []
        self.paths: list = []
        self.shown: list = []
        self._syncing = False
        self.set_count(3)

    def set_count(self, n):
        n = max(2, min(4, int(n)))
        if len(self.views) == n:
            return
        for v in self.views:
            self.grid.removeWidget(v)
            v.deleteLater()
        self.views, self.paths, self.shown = [], [None] * n, [None] * n
        cols = 2 if n == 4 else n
        for i in range(n):
            v = ImageView()
            v.zoomChanged.connect(lambda v=v: self._sync(v))
            v.viewChanged.connect(lambda v=v: self._sync(v))
            v.clicked.connect(lambda i=i: self.activated.emit(i))
            self.grid.addWidget(v, i // cols, i % cols)
            self.views.append(v)

    def count(self):
        return len(self.views)

    def _sync(self, src):
        if self._syncing:
            return
        self._syncing = True
        try:
            st = src.view_state()
            for v in self.views:
                if v is not src and v.has_image():
                    v.apply_state(st)
        finally:
            self._syncing = False
        self.zoomed.emit()

    def each(self, fn):
        """Run fn(view) on every view without syncing (e.g. zoom each to its own focus point)."""
        self._syncing = True
        try:
            for v in self.views:
                if v.has_image():
                    fn(v)
        finally:
            self._syncing = False
        self.zoomed.emit()

    def set_active(self, i):
        for k, v in enumerate(self.views):
            v.set_frame(ACTIVE if k == i else "#1d2126")
