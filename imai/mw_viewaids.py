# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Main window: settings, Space peek, close-up, peaking, survey and other view actions."""
from __future__ import annotations


from PySide6.QtCore import QEvent, QPointF, QRect, Qt
from PySide6.QtGui import QKeySequence
from PySide6.QtWidgets import (QDialog, QLineEdit, QMessageBox, QTextBrowser, QVBoxLayout)

from . import __app_name__, __author__, __tagline__, __version__
from .loader import FULL, RAW, SCREEN
from .rawfile import (af_rect, rawpy_available)
from .session import PICK, REJECT
from .widgets import GREEN, RED

from .ui_common import (SHORTCUTS, analysis_available)
from .dialogs import (SettingsDialog)


class ViewAidsMixin:
    """Main window: settings, Space peek, close-up, peaking, survey and other view actions. Mixed into MainWindow (see mainwindow.py)."""

    # ------------------------------------------------------------------ settings, peek, close-up, peaking
    def _apply_settings(self):
        s = self.s
        self._peek_enabled = s.value("space_peek", False, type=bool)
        self.next_act.setShortcuts([QKeySequence("Right")] + ([] if self._peek_enabled else [QKeySequence("Space")]))
        peak_ok = s.value("peaking_enabled", True, type=bool)
        if not peak_ok and self.peak_act.isChecked():
            self.peak_act.setChecked(False)
        self.peak_act.setEnabled(peak_ok)
        self.peak_act.setVisible(peak_ok)
        survey_ok = s.value("survey_enabled", True, type=bool)
        if not survey_ok and self.survey_act.isChecked():
            self.survey_act.setChecked(False)
        self.survey_act.setEnabled(survey_ok)
        self.survey_act.setVisible(survey_ok)
        if self.survey_mode:
            self.survey.set_count(int(s.value("survey_count", 3)))
            for v in self.survey.views:
                v.keep_zoom = True
            self.survey.paths = [None] * self.survey.count()
            self._survey_refresh()
        self.closeup_act.blockSignals(True)
        self.closeup_act.setChecked(s.value("show_closeup", True, type=bool))
        self.closeup_act.blockSignals(False)
        self.apply_act.setEnabled(s.value("first_pass", "suggest") != "off")
        self._update_closeup()

    def eventFilter(self, obj, ev):
        t = ev.type()
        if (getattr(self, "_peek_enabled", False) and t in (QEvent.Type.KeyPress, QEvent.Type.KeyRelease)
                and ev.key() == Qt.Key.Key_Space and not ev.isAutoRepeat() and self.isActiveWindow()):
            from PySide6.QtWidgets import QApplication
            if QApplication.activeModalWidget() is None and not isinstance(QApplication.focusWidget(), QLineEdit):
                self._peek(t == QEvent.Type.KeyPress)
                return True
        return super().eventFilter(obj, ev)

    def _focus_point(self, view, path):
        """Where to zoom: the camera's focus point, else the sharpest area, else None."""
        c = view.af_center()
        if c is not None:
            return c
        loc = self.store.sharp_loc.get(path)
        got = self.store.get(path, SCREEN) or self.store.get(path, FULL)
        if loc and got:
            return QPointF(loc[0] * got[1], loc[1] * got[2])
        return None

    def _peek(self, on):
        v = self.view
        if on:
            if self._peek_state is not None or not v.has_image() or self.stack.currentWidget() is not self.views:
                return
            self._peek_state = v.view_state()
            c = self._focus_point(v, self.cur)
            if c is not None:
                v.zoom_at_scene(100, c)
            else:
                v.zoom_to_percent(100)
        elif self._peek_state is not None:
            st, self._peek_state = self._peek_state, None
            v.apply_state(st)
            self._on_zoom()

    def _zoom_pct(self, pct):
        if self.survey_mode:
            self.survey.each(lambda v: v.zoom_to_percent(pct))
        else:
            self.view.zoom_to_percent(pct)

    def _set_show_peak(self, on):
        if on and not analysis_available():
            self.peak_act.setChecked(False)
            self.statusBar().showMessage("Focus peaking needs NumPy (included in the installer).", 5000)
            return
        self.show_peak = on
        self._reapply_overlays()

    def _reapply_overlays(self):
        if self.cur and self._shown[1] is not None:
            got = self.store.get(self.cur, self._shown[1])
            if got:
                self._apply_overlays(self.view, self.cur, got[1], got[2])
        if self.survey_mode:
            for v, p in zip(self.survey.views, self.survey.paths, strict=False):
                if p and v.has_image():
                    got = self.store.get(p, SCREEN) or self.store.get(p, FULL)
                    if got:
                        self._apply_overlays(v, p, got[1], got[2])

    def _set_closeup(self, on):
        self.s.setValue("show_closeup", on)
        self._update_closeup()

    def _update_closeup(self):
        on = self.closeup_act.isChecked()
        self.panel.closeup.setVisible(on)
        self.panel.closeup_caption.setVisible(on)
        path = self.cur
        if not on or not path or not self.panel.isVisible():
            return
        full = self.store.get(path, FULL)
        src = full or self.store.get(path, SCREEN)
        if not src:
            self.panel.closeup.set_image(None)
            return
        img, lw, lh = src
        meta = self._meta(path)
        r = af_rect(meta, 1, 1) if meta else None
        loc = self.store.sharp_loc.get(path)
        if r:
            cx, cy, what = r[0], r[1], "focus point"
        elif loc:
            cx, cy, what = loc[0], loc[1], "sharpest area"
        else:
            cx, cy, what = 0.5, 0.5, "centre"
        zoom = int(self.s.value("closeup_zoom", 100)) / 100
        dpr = self.devicePixelRatioF() or 1.0
        cw = max(40, self.panel.closeup.width()) * dpr / zoom
        ch = max(40, self.panel.closeup.height()) * dpr / zoom
        k = img.width() / max(1, lw)
        rect = QRect(int(cx * lw * k - cw * k / 2), int(cy * lh * k - ch * k / 2),
                     max(1, int(cw * k)), max(1, int(ch * k))).intersected(img.rect())
        self.panel.closeup.set_image(img.copy(rect))
        self.panel.closeup_caption.setText(f"Close-up · {what} · {int(zoom * 100)} %"
                                           + ("" if full else "  (sharpening when full resolution loads)"))
        if not full:
            self.store.request(path, FULL, 500)

    # ------------------------------------------------------------------ survey
    def toggle_survey(self, on):
        if on:
            if not self.cur:
                self.survey_act.setChecked(False)
                return
            if self.burst_mode:
                self.burst_act.setChecked(False)
            if self.pinned:
                self.compare_act.setChecked(False)
            self.survey_mode = True
            self.survey.set_count(int(self.s.value("survey_count", 3)))
            for v in self.survey.views:
                v.keep_zoom = True
                v.clear()
            self.survey.paths = [None] * self.survey.count()
            self.survey.shown = [None] * self.survey.count()
            self._survey_start = self.pos
            self.stack.setCurrentWidget(self.survey)
            self._survey_refresh()
            self._prefetch()
            self.statusBar().showMessage("Survey: Z zooms every frame to its own focus point; zoom/pan move "
                                         "together; P / X decide the highlighted frame.", 6000)
        else:
            self.survey_mode = False
            self.stack.setCurrentWidget(self.views)

    def _survey_refresh(self):
        if not self.survey_mode or not self.order:
            return
        sv = self.survey
        n = sv.count()
        start = self._survey_start
        if self.pos >= start + n:
            start = self.pos
        elif self.pos < start:
            start = max(0, self.pos - n + 1)
        start = max(0, min(start, max(0, len(self.order) - n)))
        if not (start <= self.pos < start + n):
            start = self.pos
        self._survey_start = start
        for i, v in enumerate(sv.views):
            j = start + i
            p = self.order[j] if j < len(self.order) else None
            if p is None:
                if sv.paths[i] is not None:
                    v.clear("")
                sv.paths[i], sv.shown[i] = None, None
                continue
            want_hi = (not v.is_fit()) and self._needs_hi(v, p)
            lvl = self._best_level(p, want_hi, False)
            if lvl is None:
                if sv.paths[i] != p:
                    v.clear("loading…")
                    sv.paths[i], sv.shown[i] = p, None
                continue
            if not (sv.paths[i] == p and sv.shown[i] == lvl):
                img, w, h = self.store.get(p, lvl)
                new = sv.paths[i] != p or sv.shown[i] is None
                sv._syncing = True
                try:
                    v.set_image(img, w, h, new_photo=new)
                finally:
                    sv._syncing = False
                sv.paths[i], sv.shown[i] = p, lvl
                self._apply_overlays(v, p, w, h)
            st = self._state(p)
            v.set_badge({PICK: "✓ PICK", REJECT: "✕ REJECT"}.get(st, ""), {PICK: GREEN, REJECT: RED}.get(st, ""))
            v.set_info(self._overlay_text(p))
        sv.set_active(self.pos - start)

    def _survey_clicked(self, i):
        p = self.survey.paths[i] if i < len(self.survey.paths) else None
        if p and p in self.order:
            self.show_pos(self.order.index(p))

    def _survey_zoomed(self):
        if not self.survey_mode:
            return
        for v, p in zip(self.survey.views, self.survey.paths, strict=False):
            if p and not v.is_fit():
                self.store.request(p, FULL, 1500)
        self._survey_refresh()

    def _survey_zoom_toggle(self):
        sv = self.survey
        if any(v.has_image() and not v.is_fit() for v in sv.views):
            sv.each(lambda v: v.fit())
            return
        sv._syncing = True
        try:
            for v, p in zip(sv.views, sv.paths, strict=False):
                if p and v.has_image():
                    c = self._focus_point(v, p)
                    if c is not None:
                        v.zoom_at_scene(100, c)
                    else:
                        v.zoom_to_percent(100)
        finally:
            sv._syncing = False
        self._survey_zoomed()

    # ------------------------------------------------------------------ misc actions
    def render_raw(self):
        if not self.cur:
            return
        if not rawpy_available():
            QMessageBox.information(self, __app_name__, "RAW rendering needs the optional “rawpy” package "
                                    "(it is included in the installer builds).")
            return
        self._raw_for = self.cur
        self.view.loading.setText("rendering RAW…")
        self.view.set_loading(True)
        self.store.request(self.cur, RAW, 3000)

    def _fit(self):
        if self.survey_mode:
            self.survey.each(lambda v: v.fit())
        self.view.fit()
        if self.pinned:
            self.view2.fit()

    def _toggle_zoom(self):
        if self.survey_mode:
            self._survey_zoom_toggle()
            return
        if self.burst_mode:
            self.burst_act.setChecked(False)
        v = self.view
        if not v.is_fit():
            self._fit()
            return
        c = v.af_center()
        if c is not None and self.s.value("z_to_af", True, type=bool):
            v.zoom_at_scene(100, c)
            return
        from PySide6.QtGui import QCursor
        vp = v.viewport()
        pos = vp.mapFromGlobal(QCursor.pos())
        v.toggle_zoom(pos if vp.rect().contains(pos) else None)

    def _set_keep_zoom(self, on):
        self.view.keep_zoom = on
        self.s.setValue("keep_zoom", on)
        self.statusBar().showMessage("Zoom locked across photos" if on else "Zoom resets to Fit on each photo", 2500)

    def _set_show_af(self, on):
        self.show_af = on
        self.s.setValue("show_af", on)
        self.view.show_af(on)
        self.view2.show_af(on)
        if on and self.cur and self.view.af_center() is None:
            self.statusBar().showMessage("No focus point recorded for this file (currently read from Nikon Z files).", 4000)

    def _set_show_clip(self, on):
        if on and not analysis_available():
            self.clip_act.setChecked(False)
            self.statusBar().showMessage("Clipping view needs NumPy (included in the installer).", 5000)
            return
        self.show_clip = on
        self._clip_cache = (None, None)
        if self.cur and self._shown[1] is not None:
            _i, w, h = self.store.get(self.cur, self._shown[1]) or (None, 0, 0)
            if w:
                self._apply_overlays(self.view, self.cur, w, h)

    def _toggle(self, w, key):
        w.setVisible(not w.isVisible())
        self.s.setValue(key, w.isVisible())

    def _toggle_fullscreen(self):
        if self.isFullScreen():
            self.showNormal()
            self.toolbar.show()
            self.statusBar().show()
        else:
            self.toolbar.hide()
            self.statusBar().hide()
            self.showFullScreen()

    def _escape(self):
        if self.isFullScreen():
            self._toggle_fullscreen()
        elif self.burst_mode:
            self.burst_act.setChecked(False)
        elif self.survey_mode:
            self.survey_act.setChecked(False)
        elif self.pinned:
            self.compare_act.setChecked(False)

    def open_settings(self):
        if SettingsDialog(self.s, self).exec():
            self._apply_settings()
            self._peak_cache = {}
            self._clip_cache = (None, None)
            if self.cur:
                self._refresh_current_ui()
                got = self.store.get(self.cur, self._shown[1]) if self._shown[1] is not None else None
                if got:
                    self._apply_overlays(self.view, self.cur, got[1], got[2])

    def show_help(self):
        rows = "".join(f"<tr><td style='padding:3px 14px 3px 0'><b>{k}</b></td><td>{v}</td></tr>" for k, v in SHORTCUTS)
        dlg = QDialog(self)
        dlg.setWindowTitle("Keyboard shortcuts")
        lay = QVBoxLayout(dlg)
        tb = QTextBrowser()
        tb.setHtml(f"<h3>Imai shortcuts</h3><table>{rows}</table>"
                   "<p style='color:#8a96a3'>Decisions are copies and ratings are written as .xmp next to those "
                   "copies: your input folder is never modified.</p>")
        tb.setMinimumSize(680, 600)
        lay.addWidget(tb)
        dlg.exec()

    def show_about(self):
        QMessageBox.about(self, f"About {__app_name__}",
                          f"<h2>{__app_name__} {__version__}</h2><p><i>{__tagline__}.</i></p>"
                          f"<p><b>Imai</b> (இமை) is Tamil for <i>eyelid</i> — decide on each frame in a blink.</p>"
                          f"<p>© 2026 {__author__}. Built with AI assistance.</p>"
                          "<p>Free software under the <b>GNU General Public License v3</b> (or later): you may use, "
                          "study, share and change it; versions you distribute must stay under the GPL. "
                          "No warranty.<br><a href='https://github.com/varunmarimuthu-alt/imai'>"
                          "github.com/varunmarimuthu-alt/imai</a></p>"
                          "<p>Uses Qt / PySide6 (LGPL v3), LibRaw via rawpy (LGPL v2.1 / CDDL), NumPy (BSD), "
                          "Python (PSF). See NOTICE.txt.</p>")

