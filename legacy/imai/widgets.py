# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Side panel (metadata + histogram + decision buttons) and filmstrip."""
from __future__ import annotations

import os

from PySide6.QtCore import QDateTime, QPointF, QSize, Qt, Signal
from PySide6.QtGui import QBrush, QColor, QIcon, QPainter, QPainterPath, QPen, QPixmap
from PySide6.QtWidgets import (QStyle, QStyledItemDelegate)
from PySide6.QtWidgets import (QCheckBox, QComboBox, QDateTimeEdit, QDialog, QDialogButtonBox,
                               QFormLayout, QFrame, QGridLayout, QHBoxLayout, QLabel, QListView,
                               QListWidget, QListWidgetItem, QPushButton, QScrollArea, QSizePolicy,
                               QSpinBox, QVBoxLayout, QWidget)

from .session import PICK, REJECT

GREEN, RED, AMBER = "#2fae66", "#d9473f", "#ffb547"


class Histogram(QWidget):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setFixedHeight(84)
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


class CloseUp(QLabel):
    """Enlarged crop of the subject (focus point / sharpest area) beside the full photo."""

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setFixedHeight(150)
        self.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.setStyleSheet("background:#0c0e11;border:1px solid #2a3038;color:#6f7b87;")
        self.setText("close-up")

    def set_image(self, img):
        if img is None or img.isNull():
            self.setPixmap(QPixmap())
            self.setText("close-up")
            return
        self.setPixmap(QPixmap.fromImage(img).scaled(self.width() - 2, self.height() - 2,
                                                     Qt.AspectRatioMode.KeepAspectRatio,
                                                     Qt.TransformationMode.SmoothTransformation))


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

        outer.setSpacing(6)
        self.name = QLabel("—")
        self.name.setStyleSheet("font-size:15px;font-weight:600;color:#eef2f5;")
        self.name.setWordWrap(True)
        self.position = QLabel("")
        self.position.setStyleSheet("color:#8a96a3;")
        self.state = QLabel("")
        self.state.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.state.setFixedHeight(22)
        outer.addWidget(self.name)
        outer.addWidget(self.position)
        outer.addWidget(self.state)

        btns = QHBoxLayout()
        btns.setSpacing(4)
        self.pick_btn = QPushButton("✓ Pick (P)")
        self.reject_btn = QPushButton("✕ Reject (X)")
        self.clear_btn = QPushButton("Clear (U)")
        for b, col in ((self.pick_btn, GREEN), (self.reject_btn, RED), (self.clear_btn, "#3a424d")):
            b.setCursor(Qt.CursorShape.PointingHandCursor)
            b.setFocusPolicy(Qt.FocusPolicy.NoFocus)
            b.setFixedHeight(26)
            b.setStyleSheet(f"QPushButton{{background:{col};color:white;border:none;border-radius:5px;"
                            f"font-weight:600;font-size:12px;padding:0 6px}} QPushButton:hover{{background:{col}cc}}")
            btns.addWidget(b)
        outer.addLayout(btns)
        self.pick_btn.clicked.connect(lambda: self.pickClicked.emit())
        self.reject_btn.clicked.connect(lambda: self.rejectClicked.emit())
        self.clear_btn.clicked.connect(lambda: self.clearClicked.emit())

        self.closeup_caption = QLabel("")
        self.closeup_caption.setStyleSheet("color:#8a96a3;font-size:11px;")
        self.closeup = CloseUp()
        outer.addWidget(self.closeup_caption)
        outer.addWidget(self.closeup)
        self.hist_caption = QLabel("")
        self.hist_caption.setWordWrap(True)
        self.hist_caption.setStyleSheet("color:#8a96a3;font-size:11px;")
        self.hist = Histogram()
        outer.addWidget(self.hist_caption)
        outer.addWidget(self.hist)

        self.grid_host = QWidget()
        self.grid = QGridLayout(self.grid_host)
        self.grid.setContentsMargins(0, 0, 0, 0)
        self.grid.setHorizontalSpacing(10)
        self.grid.setVerticalSpacing(2)
        self.grid.setColumnStretch(1, 1)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setFrameShape(QFrame.Shape.NoFrame)
        scroll.setWidget(self.grid_host)
        outer.addWidget(scroll, 1)
        self.counts = QLabel("")          # counts live in the status bar now (kept for compatibility)

    def set_rows(self, rows):
        while self.grid.count():
            item = self.grid.takeAt(0)
            w = item.widget() if item is not None else None
            if w:
                w.hide()                 # remove immediately; deleteLater alone left old rows painted
                w.setParent(None)
                w.deleteLater()
        for i, (k, v) in enumerate(rows):
            kl = QLabel(k)
            kl.setStyleSheet("color:#8a96a3;font-size:12px;")
            kl.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignTop)
            vl = QLabel(v)
            vl.setWordWrap(True)
            vl.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
            vl.setStyleSheet("color:#e6ebef;font-size:12px;")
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


BORDER_ROLE = Qt.ItemDataRole.UserRole + 1
AMBER_CUR = "#ffb547"
BOX_WIDTH = 3          # same thickness for green / red / amber boxes
BOX_OPACITY = 0.30


class StateBorderDelegate(QStyledItemDelegate):
    """Green box = picked, red = rejected, dashed red = flagged by the last pass,
    amber (outermost, thicker) = the photo you are on."""

    def paint(self, painter, option, index):
        super().paint(painter, option, index)
        state = index.data(BORDER_ROLE)
        r = option.rect
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, False)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        if state in ("pick", "reject", "culled"):
            c = QColor(GREEN if state == "pick" else RED)
            c.setAlphaF(BOX_OPACITY)
            pen = QPen(c, BOX_WIDTH)
            if state == "culled":
                pen.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(pen)
            painter.drawRect(r.adjusted(6, 6, -7, -7))
        if option.state & QStyle.StateFlag.State_Selected:
            c = QColor(AMBER_CUR)
            c.setAlphaF(BOX_OPACITY)
            painter.setPen(QPen(c, BOX_WIDTH))
            painter.drawRect(r.adjusted(2, 2, -3, -3))
        painter.restore()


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
                           "QListWidget::item:selected{background:transparent;color:white;}")
        self.setItemDelegate(StateBorderDelegate(self))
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

    def set_entry(self, path, text, color, tint=None, border=None):
        r = self._rows.get(path)
        if r is None:
            return
        it = self.item(r)
        it.setText(text)
        it.setForeground(QColor(color))
        it.setBackground(QBrush(QColor(tint)) if tint else QBrush())
        it.setData(BORDER_ROLE, border)

    def visible_rows(self):
        vr = self.viewport().rect()
        first = self.indexAt(vr.topLeft() + QPointF(5, 5).toPoint())
        last = self.indexAt(vr.topRight() + QPointF(-5, 5).toPoint())
        a = first.row() if first.isValid() else 0
        b = last.row() if last.isValid() else min(self.count() - 1, a + 20)
        return range(max(0, a - 3), min(self.count(), b + 4))


class BurstGrid(QListWidget):
    """All frames of the current burst side by side."""
    ICON = QSize(300, 200)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setViewMode(QListView.ViewMode.IconMode)
        self.setFlow(QListView.Flow.LeftToRight)
        self.setWrapping(True)
        self.setResizeMode(QListView.ResizeMode.Adjust)
        self.setMovement(QListView.Movement.Static)
        self.setUniformItemSizes(True)
        self.setIconSize(self.ICON)
        self.setGridSize(QSize(self.ICON.width() + 16, self.ICON.height() + 54))
        self.setSpacing(6)
        self.setWordWrap(True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setStyleSheet("QListWidget{background:#111317;border:none;}"
                           "QListWidget::item{color:#cfd7de;border-radius:6px;padding:4px;}"
                           "QListWidget::item:selected{background:transparent;color:white;}")
        self.setItemDelegate(StateBorderDelegate(self))
        self.paths = []
        self._rows = {}
        blank = QPixmap(self.ICON)
        blank.fill(QColor(30, 34, 40))
        self._blank = QIcon(blank)

    def show_group(self, paths, current):
        if paths != self.paths:
            self.clear()
            self.paths = list(paths)
            self._rows = {}
            for i, p in enumerate(paths):
                it = QListWidgetItem(self._blank, "")
                it.setData(Qt.ItemDataRole.UserRole, p)
                it.setTextAlignment(Qt.AlignmentFlag.AlignHCenter | Qt.AlignmentFlag.AlignTop)
                self.addItem(it)
                self._rows[p] = i
        r = self._rows.get(current)
        if r is not None:
            self.setCurrentRow(r)
            self.scrollToItem(self.item(r))

    def set_thumb(self, path, img):
        r = self._rows.get(path)
        if r is None:
            return
        pm = QPixmap.fromImage(img).scaled(self.ICON, Qt.AspectRatioMode.KeepAspectRatio,
                                           Qt.TransformationMode.SmoothTransformation)
        self.item(r).setIcon(QIcon(pm))

    def set_entry(self, path, text, color, border=None):
        r = self._rows.get(path)
        if r is None:
            return
        self.item(r).setText(text)
        self.item(r).setForeground(QColor(color))
        self.item(r).setData(BORDER_ROLE, border)


class FilterDialog(QDialog):
    """Quick filters on ISO, lens, capture time, stars and colour label."""

    def __init__(self, current, lenses, t_min, t_max, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Filter photos")
        f = QFormLayout(self)
        self.iso_min = QSpinBox()
        self.iso_max = QSpinBox()
        for sb in (self.iso_min, self.iso_max):
            sb.setRange(0, 409600)
            sb.setSingleStep(100)
            sb.setSpecialValueText("any")
        self.iso_min.setValue(current.get("iso_min", 0))
        self.iso_max.setValue(current.get("iso_max", 0))
        row = QHBoxLayout()
        row.addWidget(self.iso_min)
        row.addWidget(QLabel("to"))
        row.addWidget(self.iso_max)
        f.addRow("ISO from", row)
        self.lens = QComboBox()
        self.lens.addItem("Any lens", "")
        for ln in sorted(lenses):
            self.lens.addItem(ln, ln)
        i = self.lens.findData(current.get("lens", ""))
        self.lens.setCurrentIndex(max(0, i))
        f.addRow("Lens", self.lens)
        self.use_time = QCheckBox("Only photos taken between")
        self.t_from = QDateTimeEdit()
        self.t_to = QDateTimeEdit()
        for w, v in ((self.t_from, current.get("t_from") or t_min), (self.t_to, current.get("t_to") or t_max)):
            w.setDisplayFormat("yyyy-MM-dd  HH:mm:ss")
            w.setCalendarPopup(True)
            w.setTimeSpec(Qt.TimeSpec.UTC)
            if v:
                w.setDateTime(QDateTime.fromSecsSinceEpoch(int(v), Qt.TimeSpec.UTC))
        self.use_time.setChecked(bool(current.get("t_from")))
        f.addRow(self.use_time)
        f.addRow("From", self.t_from)
        f.addRow("To", self.t_to)
        self.stars = QSpinBox()
        self.stars.setRange(0, 5)
        self.stars.setSpecialValueText("any")
        self.stars.setValue(current.get("min_rating", 0))
        f.addRow("At least ★", self.stars)
        self.label = QComboBox()
        for name in ("Any label", "Red", "Yellow", "Green", "Blue"):
            self.label.addItem(name, "" if name == "Any label" else name)
        self.label.setCurrentIndex(max(0, self.label.findData(current.get("label", ""))))
        f.addRow("Colour label", self.label)
        note = QLabel("Photos whose details are still being read are shown until they're known.")
        note.setStyleSheet("color:#8a96a3;")
        note.setWordWrap(True)
        f.addRow(note)
        bb = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel
                              | QDialogButtonBox.StandardButton.Reset)
        bb.accepted.connect(self.accept)
        bb.rejected.connect(self.reject)
        bb.button(QDialogButtonBox.StandardButton.Reset).setText("Clear filters")
        bb.button(QDialogButtonBox.StandardButton.Reset).clicked.connect(self._clear)
        f.addRow(bb)
        self.cleared = False

    def _clear(self):
        self.cleared = True
        self.accept()

    def result_filters(self):
        if self.cleared:
            return {}
        r = {}
        if self.iso_min.value():
            r["iso_min"] = self.iso_min.value()
        if self.iso_max.value():
            r["iso_max"] = self.iso_max.value()
        if self.lens.currentData():
            r["lens"] = self.lens.currentData()
        if self.use_time.isChecked():
            r["t_from"] = self.t_from.dateTime().toSecsSinceEpoch()
            r["t_to"] = self.t_to.dateTime().toSecsSinceEpoch()
        if self.stars.value():
            r["min_rating"] = self.stars.value()
        if self.label.currentData():
            r["label"] = self.label.currentData()
        return r
