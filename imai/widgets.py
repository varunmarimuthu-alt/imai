"""Side panel (metadata + histogram + decision buttons) and filmstrip."""
from __future__ import annotations

import os

from PySide6.QtCore import QPointF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QIcon, QPainter, QPainterPath, QPen, QPixmap
from PySide6.QtWidgets import (QFrame, QGridLayout, QHBoxLayout, QLabel, QListView, QListWidget,
                               QListWidgetItem, QPushButton, QScrollArea, QSizePolicy, QVBoxLayout,
                               QWidget)

from .session import PICK, REJECT

GREEN, RED, AMBER = "#2fae66", "#d9473f", "#ffb547"


class Histogram(QWidget):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setMinimumHeight(110)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        self.data = None

    def set_data(self, data):
        self.data = data
        self.update()

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        r = self.rect().adjusted(1, 1, -1, -1)
        p.fillRect(r, QColor(12, 14, 17))
        p.setPen(QPen(QColor(45, 50, 58)))
        p.drawRect(r)
        if not self.data:
            return
        peak = max(max(self.data[c][1:255]) for c in "rgb") or 1
        w, h = r.width(), r.height() - 4
        p.setCompositionMode(QPainter.CompositionMode.CompositionMode_Plus)
        for c, col in (("r", QColor(220, 60, 60, 170)), ("g", QColor(60, 200, 90, 170)),
                       ("b", QColor(70, 120, 240, 170))):
            path = QPainterPath(QPointF(r.left(), r.bottom()))
            for i, v in enumerate(self.data[c]):
                y = r.bottom() - min(1.0, v / peak) * h
                path.lineTo(r.left() + i * w / 255, y)
            path.lineTo(r.right(), r.bottom())
            path.closeSubpath()
            p.fillPath(path, col)
        p.setCompositionMode(QPainter.CompositionMode.CompositionMode_SourceOver)
        if self.data.get("clip_hi", 0) > 0.002:
            p.fillRect(r.right() - 6, r.top() + 2, 5, 5, QColor(255, 60, 60))
        if self.data.get("clip_lo", 0) > 0.01:
            p.fillRect(r.left() + 2, r.top() + 2, 5, 5, QColor(80, 140, 255))


class InfoPanel(QWidget):
    pickClicked = Signal()
    rejectClicked = Signal()
    clearClicked = Signal()

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setMinimumWidth(270)
        self.setMaximumWidth(380)
        outer = QVBoxLayout(self)
        outer.setContentsMargins(12, 12, 12, 12)
        outer.setSpacing(10)

        self.name = QLabel("—")
        self.name.setStyleSheet("font-size:16px;font-weight:600;color:#eef2f5;")
        self.name.setWordWrap(True)
        self.position = QLabel("")
        self.position.setStyleSheet("color:#8a96a3;")
        self.state = QLabel("")
        self.state.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.state.setFixedHeight(30)
        outer.addWidget(self.name)
        outer.addWidget(self.position)
        outer.addWidget(self.state)

        btns = QHBoxLayout()
        self.pick_btn = QPushButton("✓  Pick  (P)")
        self.reject_btn = QPushButton("✕  Reject  (X)")
        for b, col in ((self.pick_btn, GREEN), (self.reject_btn, RED)):
            b.setCursor(Qt.CursorShape.PointingHandCursor)
            b.setFocusPolicy(Qt.FocusPolicy.NoFocus)
            b.setMinimumHeight(38)
            b.setStyleSheet(f"QPushButton{{background:{col};color:white;border:none;border-radius:6px;"
                            f"font-weight:600;font-size:13px}} QPushButton:hover{{background:{col}cc}}")
            btns.addWidget(b)
        outer.addLayout(btns)
        self.clear_btn = QPushButton("Clear decision  (U)")
        self.clear_btn.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        outer.addWidget(self.clear_btn)
        self.pick_btn.clicked.connect(lambda: self.pickClicked.emit())
        self.reject_btn.clicked.connect(lambda: self.rejectClicked.emit())
        self.clear_btn.clicked.connect(lambda: self.clearClicked.emit())

        self.hist = Histogram()
        outer.addWidget(self.hist)

        self.grid_host = QWidget()
        self.grid = QGridLayout(self.grid_host)
        self.grid.setContentsMargins(0, 0, 0, 0)
        self.grid.setHorizontalSpacing(10)
        self.grid.setVerticalSpacing(5)
        self.grid.setColumnStretch(1, 1)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setFrameShape(QFrame.Shape.NoFrame)
        scroll.setWidget(self.grid_host)
        outer.addWidget(scroll, 1)

        self.counts = QLabel("")
        self.counts.setStyleSheet("color:#aab4be;")
        self.counts.setWordWrap(True)
        outer.addWidget(self.counts)

    def set_rows(self, rows):
        while self.grid.count():
            w = self.grid.takeAt(0).widget()
            if w:
                w.deleteLater()
        for i, (k, v) in enumerate(rows):
            kl = QLabel(k)
            kl.setStyleSheet("color:#8a96a3;")
            kl.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignTop)
            vl = QLabel(v)
            vl.setWordWrap(True)
            vl.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
            vl.setStyleSheet("color:#e6ebef;")
            self.grid.addWidget(kl, i, 0)
            self.grid.addWidget(vl, i, 1)
        self.grid.setRowStretch(len(rows), 1)

    def set_state(self, state):
        if state == PICK:
            self.state.setText("PICKED → copied to Picks")
            self.state.setStyleSheet(f"background:{GREEN};color:white;border-radius:5px;font-weight:600;")
        elif state == REJECT:
            self.state.setText("REJECTED → copied to Rejects")
            self.state.setStyleSheet(f"background:{RED};color:white;border-radius:5px;font-weight:600;")
        else:
            self.state.setText("Undecided")
            self.state.setStyleSheet("background:#2a3038;color:#aab4be;border-radius:5px;")


class Filmstrip(QListWidget):
    """Horizontal strip; thumbnails are filled in lazily."""
    THUMB = QSize(132, 88)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setViewMode(QListView.ViewMode.IconMode)
        self.setFlow(QListView.Flow.LeftToRight)
        self.setWrapping(False)
        self.setMovement(QListView.Movement.Static)
        self.setResizeMode(QListView.ResizeMode.Adjust)
        self.setUniformItemSizes(True)
        self.setIconSize(self.THUMB)
        self.setGridSize(QSize(self.THUMB.width() + 12, self.THUMB.height() + 26))
        self.setFixedHeight(self.THUMB.height() + 46)
        self.setHorizontalScrollMode(QListView.ScrollMode.ScrollPerPixel)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setStyleSheet("QListWidget{background:#0f1114;border:none;border-top:1px solid #23272e;}"
                           "QListWidget::item{color:#aab4be;border-radius:4px;}"
                           "QListWidget::item:selected{background:#2d5a7a;color:white;border:2px solid #ffb547;}")
        self._placeholder = QIcon(self._blank())
        self._rows = {}

    def _blank(self):
        pm = QPixmap(self.THUMB)
        pm.fill(QColor(30, 34, 40))
        return pm

    def populate(self, paths):
        self.clear()
        self._rows = {}
        self.setUpdatesEnabled(False)
        for i, p in enumerate(paths):
            it = QListWidgetItem(self._placeholder, os.path.basename(p))
            it.setData(Qt.ItemDataRole.UserRole, p)
            it.setSizeHint(self.gridSize())
            self.addItem(it)
            self._rows[p] = i
        self.setUpdatesEnabled(True)

    def center_on(self, row):
        """Keep the current frame in the middle so upcoming frames are visible on the right."""
        it = self.item(row)
        if it is None:
            return
        rect = self.visualItemRect(it)
        sb = self.horizontalScrollBar()
        sb.setValue(sb.value() + rect.center().x() - self.viewport().width() // 2)

    def row_of(self, path):
        return self._rows.get(path, -1)

    def set_thumb(self, path, img):
        r = self._rows.get(path)
        if r is None:
            return
        pm = QPixmap.fromImage(img).scaled(self.THUMB, Qt.AspectRatioMode.KeepAspectRatio,
                                           Qt.TransformationMode.SmoothTransformation)
        self.item(r).setIcon(QIcon(pm))

    def set_state(self, path, state):
        r = self._rows.get(path)
        if r is None:
            return
        it = self.item(r)
        name = os.path.basename(path)
        if state == PICK:
            it.setText("✓ " + name)
            it.setForeground(QColor(GREEN))
        elif state == REJECT:
            it.setText("✕ " + name)
            it.setForeground(QColor(RED))
        else:
            it.setText(name)
            it.setForeground(QColor("#aab4be"))

    def visible_rows(self):
        vr = self.viewport().rect()
        first = self.indexAt(vr.topLeft() + QPointF(5, 5).toPoint())
        last = self.indexAt(vr.topRight() + QPointF(-5, 5).toPoint())
        a = first.row() if first.isValid() else 0
        b = last.row() if last.isValid() else min(self.count() - 1, a + 20)
        return range(max(0, a - 3), min(self.count(), b + 4))
