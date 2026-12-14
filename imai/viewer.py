# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Zoomable image view. Scene units are always the photo's logical pixels, so a
low-res preview can be swapped for the full-res image without the view jumping."""
from __future__ import annotations

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QColor, QImage, QPainter, QPen, QPixmap, QTransform
from PySide6.QtWidgets import (QFrame, QGraphicsPixmapItem, QGraphicsRectItem, QGraphicsScene,
                               QGraphicsView, QLabel)

MAX_ZOOM = 8.0     # 800 %


class ImageView(QGraphicsView):
    zoomChanged = Signal()
    viewChanged = Signal()           # pan or zoom (used to keep compare views in sync)
    clicked = Signal()

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setScene(QGraphicsScene(self))
        self._item = QGraphicsPixmapItem()
        self._item.setTransformationMode(Qt.TransformationMode.SmoothTransformation)
        self.scene().addItem(self._item)
        self._clip = QGraphicsPixmapItem()
        self._clip.setZValue(1)
        self._clip.hide()
        self.scene().addItem(self._clip)
        self._peak = QGraphicsPixmapItem()
        self._peak.setZValue(1.5)
        self._peak.hide()
        self.scene().addItem(self._peak)
        self._af = QGraphicsRectItem()
        pen = QPen(QColor(255, 181, 71), 2.5)
        pen.setCosmetic(True)
        self._af.setPen(pen)
        self._af.setZValue(2)
        self._af.hide()
        self.scene().addItem(self._af)
        self._af_center = None
        self.setDragMode(QGraphicsView.DragMode.ScrollHandDrag)
        self.setTransformationAnchor(QGraphicsView.ViewportAnchor.AnchorUnderMouse)
        self.setResizeAnchor(QGraphicsView.ViewportAnchor.AnchorViewCenter)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setRenderHints(QPainter.RenderHint.SmoothPixmapTransform)
        self.setViewportUpdateMode(QGraphicsView.ViewportUpdateMode.FullViewportUpdate)
        self.setBackgroundBrush(QColor(17, 19, 22))
        self.setFrameShape(QFrame.Shape.NoFrame)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self._fit = True
        self._lw = self._lh = 0
        self.keep_zoom = False

        self.message = QLabel(self)
        self.message.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.message.setStyleSheet("color:#8a96a3;font-size:15px;background:transparent;")
        self.badge = QLabel(self)
        self.badge.hide()
        self.zoom_label = QLabel(self)
        self.zoom_label.setStyleSheet("color:#dfe6ec;background:rgba(0,0,0,140);padding:3px 8px;"
                                      "border-radius:4px;font-size:12px;")
        self.zoom_label.hide()
        self.loading = QLabel("loading full resolution…", self)
        self.loading.setStyleSheet("color:#ffb547;background:rgba(0,0,0,150);padding:3px 8px;"
                                   "border-radius:4px;font-size:12px;")
        self.loading.hide()
        self.info = QLabel(self)
        self.info.setStyleSheet("color:#eef2f5;background:rgba(0,0,0,150);padding:4px 10px;"
                                "border-radius:4px;font-size:12px;")
        self.info.hide()

    # ---- content ---------------------------------------------------------------
    def has_image(self):
        return self._lw > 0

    def clear(self, text=""):
        self._item.setPixmap(QPixmap())
        self.set_clip(None)
        self.set_peak(None)
        self.set_af(None)
        self._lw = self._lh = 0
        self.setSceneRect(QRectF())
        self.show_message(text)
        self.zoom_label.hide()

    def show_message(self, text):
        self.message.setText(text)
        self.message.setVisible(bool(text))
        self._layout_overlays()

    def set_image(self, img: QImage, lw: int, lh: int, new_photo: bool):
        old_lw, old_lh = self._lw, self._lh
        rel = None
        if old_lw and not self._fit:
            c = self.mapToScene(self.viewport().rect().center())
            rel = (c.x() / old_lw, c.y() / old_lh)
        self._item.setPixmap(QPixmap.fromImage(img))
        self._item.setScale(lw / max(1, img.width()))
        self._lw, self._lh = lw, lh
        self.setSceneRect(QRectF(0, 0, lw, lh))
        self.show_message("")
        if self._fit or not old_lw:
            self.fit()
            return
        if new_photo and not self.keep_zoom:
            self.fit()
            return
        if lw != old_lw:          # same view, different logical size (e.g. RAW render)
            f = lw / old_lw
            s = self.scale_value() / f
            self._set_scale(s)
        if rel:
            self.centerOn(QPointF(rel[0] * lw, rel[1] * lh))
        self.zoomChanged.emit()

    # ---- overlays in image space -----------------------------------------------
    def set_af(self, rect):
        """rect = (cx, cy, w, h) in logical pixels, or None."""
        if not rect or not self._lw:
            self._af.hide()
            self._af_center = None
            return
        cx, cy, w, h = rect
        w, h = max(w, self._lw * 0.015), max(h, self._lw * 0.015)
        self._af.setRect(QRectF(cx - w / 2, cy - h / 2, w, h))
        self._af_center = QPointF(cx, cy)

    def show_af(self, on):
        self._af.setVisible(bool(on) and self._af_center is not None)

    def af_center(self):
        return self._af_center

    def set_clip(self, img):
        if img is None or img.isNull() or not self._lw:
            self._clip.hide()
            self._clip.setPixmap(QPixmap())
            return
        self._clip.setPixmap(QPixmap.fromImage(img))
        self._clip.setScale(self._lw / max(1, img.width()))
        self._clip.show()

    def set_peak(self, img):
        if img is None or img.isNull() or not self._lw:
            self._peak.hide()
            self._peak.setPixmap(QPixmap())
            return
        self._peak.setPixmap(QPixmap.fromImage(img))
        self._peak.setScale(self._lw / max(1, img.width()))
        self._peak.show()

    def set_frame(self, color):
        """Coloured border (used to mark the active frame in survey mode)."""
        self.setStyleSheet(f"QGraphicsView{{border:3px solid {color};}}" if color else "")

    def set_info(self, text):
        self.info.setText(text)
        self.info.setVisible(bool(text))
        self.info.adjustSize()
        self._layout_overlays()

    def zoom_at_scene(self, pct, scene_pt):
        if not self._lw:
            return
        self._fit = False
        self._set_scale(max(self.fit_scale(), pct / 100 / self.dpr()))
        self.centerOn(scene_pt)
        self.zoomChanged.emit()
        self._update_zoom_label()

    def view_state(self):
        if not self._lw:
            return None
        c = self.mapToScene(self.viewport().rect().center())
        return self._fit, self.scale_value() * self._lw, c.x() / self._lw, c.y() / self._lh

    def apply_state(self, st):
        """Show the same framing as another view (scaled for different resolutions)."""
        if not st or not self._lw:
            return
        fit, scaled, rx, ry = st
        if fit:
            self.fit()
            return
        self._fit = False
        self._set_scale(scaled / self._lw)
        self.centerOn(QPointF(rx * self._lw, ry * self._lh))
        self._update_zoom_label()

    # ---- zoom ------------------------------------------------------------------
    def is_fit(self):
        return self._fit

    def scale_value(self):
        return self.transform().m11()

    def dpr(self):
        return self.devicePixelRatioF() or 1.0

    def zoom_percent(self):
        return self.scale_value() * self.dpr() * 100

    def fit_scale(self):
        if not self._lw:
            return 1.0
        vr = self.viewport().rect()
        return max(1e-3, min(max(1, vr.width()) / self._lw, max(1, vr.height()) / self._lh))

    def fit(self):
        self._fit = True
        if self._lw:
            self.setTransform(QTransform.fromScale(self.fit_scale(), self.fit_scale()))
            self.centerOn(self._lw / 2, self._lh / 2)
        self.zoomChanged.emit()
        self._update_zoom_label()
        self.viewChanged.emit()

    def _set_scale(self, s):
        self.setTransform(QTransform.fromScale(s, s))

    def zoom_to_percent(self, pct, view_pos=None):
        """Zoom to pct (100 = one image pixel per screen pixel) around view_pos or centre."""
        if not self._lw:
            return
        target = pct / 100 / self.dpr()
        if target <= self.fit_scale() * 1.001:
            self.fit()
            return
        anchor = view_pos if view_pos is not None else self.viewport().rect().center()
        scene_pt = self.mapToScene(anchor)
        self._fit = False
        self._set_scale(target)
        if view_pos is None:
            self.centerOn(scene_pt)
        else:
            # keep the clicked point centred: easiest to check an eye / beak
            self.centerOn(scene_pt)
        self.zoomChanged.emit()
        self._update_zoom_label()

    def zoom_by(self, factor, view_pos=None):
        if not self._lw:
            return
        new = min(MAX_ZOOM / self.dpr(), max(self.fit_scale(), self.scale_value() * factor))
        if new <= self.fit_scale() * 1.001:
            self.fit()
            return
        self._fit = False
        if view_pos is not None:
            before = self.mapToScene(view_pos)
            self._set_scale(new)
            after = self.mapToScene(view_pos)
            d = after - before
            c = self.mapToScene(self.viewport().rect().center())
            self.centerOn(c - d)
        else:
            c = self.mapToScene(self.viewport().rect().center())
            self._set_scale(new)
            self.centerOn(c)
        self.zoomChanged.emit()
        self._update_zoom_label()

    def toggle_zoom(self, view_pos=None):
        if self._fit:
            self.zoom_to_percent(100, view_pos)
        else:
            self.fit()

    # ---- events ------------------------------------------------------------------
    def wheelEvent(self, e):
        dy = e.angleDelta().y()
        if not dy:
            return
        self.zoom_by(1.25 ** (dy / 120), e.position().toPoint())

    def mouseDoubleClickEvent(self, e):
        if e.button() == Qt.MouseButton.LeftButton:
            self.toggle_zoom(e.position().toPoint())

    def mousePressEvent(self, e):
        self.clicked.emit()
        super().mousePressEvent(e)

    def scrollContentsBy(self, dx, dy):
        super().scrollContentsBy(dx, dy)
        self.viewChanged.emit()

    def resizeEvent(self, e):
        super().resizeEvent(e)
        if self._fit:
            self.fit()
        self._layout_overlays()

    # ---- overlays ----------------------------------------------------------------
    def set_badge(self, text, color):
        if not text:
            self.badge.hide()
            return
        self.badge.setText(text)
        self.badge.setStyleSheet(f"color:white;background:{color};padding:5px 14px;border-radius:5px;"
                                 "font-weight:700;font-size:14px;letter-spacing:1px;")
        self.badge.adjustSize()
        self.badge.show()
        self._layout_overlays()

    def set_loading(self, on):
        self.loading.setVisible(on)
        self._layout_overlays()

    def _update_zoom_label(self):
        if not self._lw:
            self.zoom_label.hide()
            return
        self.zoom_label.setText(f"Fit · {self.zoom_percent():.0f}%" if self._fit
                                else f"{self.zoom_percent():.0f}%")
        self.zoom_label.adjustSize()
        self.zoom_label.show()
        self._layout_overlays()

    def _layout_overlays(self):
        r = self.viewport().rect()
        self.message.setGeometry(r)
        self.badge.move(r.width() - self.badge.width() - 14, 14)
        self.info.move(14, 14)
        self.zoom_label.move(14, r.height() - self.zoom_label.height() - 12)
        self.loading.adjustSize()
        self.loading.move(r.width() - self.loading.width() - 14, r.height() - self.loading.height() - 12)
