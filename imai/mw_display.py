# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Main window: choosing and showing the right image level, overlays, prefetching."""
from __future__ import annotations

import os

from PySide6.QtCore import Qt

from .analysis import clipping_overlay, peaking_overlay
from .loader import ANALYZE, FULL, RAW, RAWSTATS, SCREEN, THUMB, apply_orientation
from .rawfile import (af_rect, rawpy_available)

from .ui_common import (PEAK_COLORS, analysis_available)


class DisplayMixin:
    """Main window: choosing and showing the right image level, overlays, prefetching. Mixed into MainWindow (see mainwindow.py)."""

    # ------------------------------------------------------------------ display
    def _needs_hi(self, view=None, path=None):
        view = view or self.view
        path = path or self.cur
        if view.is_fit() or not path:
            return False
        ps = self.store.preview_size.get(path)
        if not ps or not ps[0]:
            return True
        return view.zoom_percent() / 100 > (self.store.screen_edge / max(ps)) * 1.05

    def _best_level(self, path, want_hi, raw_ok):
        st = self.store
        if raw_ok and st.has(path, RAW):
            return RAW
        if want_hi and st.has(path, FULL):
            return FULL
        for lvl in (SCREEN, FULL, THUMB):
            if st.has(path, lvl):
                return lvl
        return None

    def _display_best(self, new_photo):
        path = self.cur
        if not path or self._in_display:
            return
        want_hi = self._needs_hi()
        level = self._best_level(path, want_hi, self._raw_for == path)
        if level is None:
            if new_photo:
                self._shown = (path, None)
                msg = self.store.errors.get(path)
                self.view.clear(self._error_text(msg) if msg else "")
            return
        if self._shown == (path, level) and not new_photo:
            self.view.set_loading(want_hi and level < FULL)
            return
        img, w, h = self.store.get(path, level)
        self._shown = (path, level)
        self._in_display = True
        try:
            keep = self.view.keep_zoom
            if self.pinned:
                self.view.keep_zoom = True
            self.view.set_image(img, w, h, new_photo=new_photo)
            self.view.keep_zoom = keep
            if self.pinned and new_photo:
                self.view.apply_state(self.view2.view_state())
        finally:
            self._in_display = False
        self._apply_overlays(self.view, path, w, h)
        raw_wait = self._raw_for == path and level != RAW
        self.view.loading.setText("rendering RAW…" if raw_wait else "loading full resolution…")
        self.view.set_loading((want_hi and level < FULL) or raw_wait)
        if self._needs_hi():
            self.store.request(path, FULL, 2000)

    def _display_pinned(self, new_photo=False):
        p = self.pinned
        if not p:
            return
        level = self._best_level(p, self._needs_hi(self.view2, p), False)
        if level is None or (self._shown2 == (p, level) and not new_photo):
            return
        img, w, h = self.store.get(p, level)
        self._shown2 = (p, level)
        self._syncing = True
        try:
            st = self.view.view_state()
            self.view2.set_image(img, w, h, new_photo=new_photo)
            self.view2.apply_state(st)
        finally:
            self._syncing = False
        self._apply_overlays(self.view2, p, w, h)

    def _apply_overlays(self, view, path, w, h):
        meta = self._meta(path)
        view.set_af(af_rect(meta, w, h) if meta else None)
        view.show_af(self.show_af)
        main = view is self.view
        # focus peaking (main view and survey views)
        if self.show_peak and (main or view in self.survey.views):
            view.set_peak(self._peak_for(path))
        else:
            view.set_peak(None)
        if self.show_clip and main:
            view.set_clip(self._clip_for(path))
        else:
            view.set_clip(None)

    def _screen_img(self, path):
        src = self.store.get(path, SCREEN) or self.store.get(path, FULL)
        if not src:
            return None
        img = src[0]
        if max(img.width(), img.height()) > self.store.screen_edge:
            img = img.scaled(self.store.screen_edge, self.store.screen_edge, Qt.AspectRatioMode.KeepAspectRatio)
        return img

    def _peak_for(self, path):
        if path in self._peak_cache:
            return self._peak_cache[path]
        img = self._screen_img(path)
        if img is None:
            return None
        ov = peaking_overlay(img, self.s.value("peak_level", "medium"),
                             PEAK_COLORS.get(self.s.value("peak_color", "green"), (60, 255, 90)))
        self._peak_cache[path] = ov
        while len(self._peak_cache) > 8:
            self._peak_cache.pop(next(iter(self._peak_cache)))
        return ov

    def _use_raw_stats(self):
        return self.s.value("hist_source", "raw") == "raw" and rawpy_available() and analysis_available()

    def _clip_for(self, path):
        key = (path, "raw" if self._use_raw_stats() else "jpeg")
        if self._clip_cache[0] == key:
            return self._clip_cache[1]
        ov = None
        if key[1] == "raw":
            st = self.store.rawstats.get(path)
            if st:
                meta = self._meta(path) or {}
                ov = apply_orientation(st["mask"], meta.get("orientation", 1))
            elif path not in self.store.rawstats:
                self.store.request(path, RAWSTATS, 1200)
        if ov is None:
            img = self._screen_img(path)
            ov = clipping_overlay(img) if img is not None else None
            if key[1] == "raw" and path not in self.store.rawstats:
                key = (None, None)          # temporary JPEG version until the RAW data arrives
        if ov is not None:
            self._clip_cache = (key, ov)
        return ov

    def _update_hist(self, path):
        st = self.store.rawstats.get(path) if self._use_raw_stats() else None
        if st:
            c = st["clip"]
            self.panel.hist_caption.setText(f"RAW histogram (−12…0 EV) · clipped R {c['r']:.1f}  "
                                            f"G {c['g']:.1f}  B {c['b']:.1f} %")
            self.panel.hist.set_data(st)
        else:
            note = ""
            if self._use_raw_stats():
                if path not in self.store.rawstats:
                    note = "  · RAW data loading…"
                elif path in self.store.rawstats_err:
                    meta = self._meta(path) or {}
                    if str(meta.get("make", "")).upper().startswith("NIKON"):
                        note = ("  · RAW histogram unavailable: LibRaw can't decode Nikon High Efficiency "
                                "(HE / HE★) NEFs yet; using the full-size embedded JPEG")
                    else:
                        note = "  · RAW data couldn't be read for this file; using the embedded JPEG"
            self.panel.hist_caption.setText("Histogram (embedded JPEG)" + note)
            self.panel.hist.set_data(self.store.hist.get(path))

    def _on_rawstats(self, path):
        if path != self.cur:
            return
        self._update_hist(path)
        if self.show_clip and self._shown[0] == path and self._shown[1] is not None:
            got = self.store.get(path, self._shown[1])
            if got:
                self._apply_overlays(self.view, path, got[1], got[2])

    def _sync(self, src, dst):
        if self._syncing or not self.pinned or self._in_display:
            return
        self._syncing = True
        try:
            dst.apply_state(src.view_state())
        finally:
            self._syncing = False
        if dst is self.view:
            self._display_best(new_photo=False)
        if self.pinned and self._needs_hi(self.view2, self.pinned):
            self.store.request(self.pinned, FULL, 1900)

    def _error_text(self, msg):
        hint = "" if rawpy_available() else "\n\nInstalling rawpy lets Imai decode files without an embedded preview."
        return f"Can't show a preview for this file.\n{msg}{hint}"

    def _prefetch(self):
        st = self.store
        cur = self.cur
        st.cancel_pending()
        st.request(cur, SCREEN, 1000)
        if self._needs_hi():
            st.request(cur, FULL, 950)
        if self._raw_for == cur:
            st.request(cur, RAW, 940)
        if self.pinned:
            st.request(self.pinned, SCREEN, 990)
            if not self.view2.is_fit():
                st.request(self.pinned, FULL, 930)
        if self.survey_mode:
            for i, p in enumerate(self.survey.paths):
                if p:
                    st.request(p, SCREEN, 990 - i)
                    if self.survey.views and not self.survey.views[0].is_fit():
                        st.request(p, FULL, 960 - i)
        pri = 800
        d = self._dir
        for step in (1, 2, 3, -1, 4, 5, -2, 6):
            j = self.pos + step * d
            if 0 <= j < len(self.order):
                st.request(self.order[j], SCREEN, pri)
            pri -= 10
        self._full_timer.start()

    def _preload_full(self):
        if self.cur:
            self.store.request(self.cur, FULL, 100)
            if self._use_raw_stats():
                self.store.request(self.cur, RAWSTATS, 60)

    def _request_thumbs(self):
        """Background analysis (thumbnail + sharpness): current burst first, then the visible strip."""
        if not self.order:
            return
        st = self.store
        st.cancel_pending(thumbs=True)
        for i, p in enumerate(self._burst(self.cur)):
            st.request(p, ANALYZE, 500 - i)
        rows = self.strip.visible_rows()
        mid = (rows.start + rows.stop) // 2
        for r in rows:
            st.request(self.order[r], ANALYZE, 100 - abs(r - mid))

    def _on_zoom(self):
        if self._in_display:
            return
        if self._needs_hi() and self.cur:
            self.store.request(self.cur, FULL, 2000)
        self._display_best(new_photo=False)

    def _on_image(self, path, level):
        if level == SCREEN and not self.store.has(path, THUMB):
            img, w, h = self.store.get(path, SCREEN)
            self.store.put(path, THUMB, img.scaled(320, 320, Qt.AspectRatioMode.KeepAspectRatio,
                                                   Qt.TransformationMode.SmoothTransformation), w, h)
            level_for_thumb = True
        else:
            level_for_thumb = level == THUMB
        if level_for_thumb:
            th = self.store.get(path, THUMB)
            if th:
                self.strip.set_thumb(path, th[0])
                if self.burst_mode:
                    self.grid.set_thumb(path, th[0])
        if path == self.cur:
            self._display_best(new_photo=self._shown[0] != path or self._shown[1] is None)
        if path == self.pinned:
            self._display_pinned(new_photo=self._shown2[0] != path)
        if self.survey_mode and path in self.survey.paths:
            self._survey_refresh()
        if path == self.cur and level in (SCREEN, FULL):
            self._update_closeup()

    def _on_info(self, path):
        if path == self.cur:
            self._update_info(path)
            if self._shown[0] == path and self._shown[1] is not None:
                _img, w, h = self.store.get(path, self._shown[1]) or (None, 0, 0)
                if w:
                    self._apply_overlays(self.view, path, w, h)

    def _on_hist(self, path):
        if path == self.cur:
            self._update_hist(path)

    def _on_sharp(self, path):
        if self._analysing:
            done = sum(1 for p in self.files if p in self.store.sharp or p in self.store.errors)
            self._assist_text = f"first pass {done}/{len(self.files)}"
            if done >= len(self.files):
                self._analysing = False
                self._assist_text = ""
                self._compute_suggestions(ask=True)
            self._update_bg_status()
        if path == self.cur:
            self._update_closeup()
        if self.pinned and self._pin_auto and self.compare_burst and path in self.compare_burst:
            best = self._sharpest(self.compare_burst)
            if best is not None:
                self._pin_auto = False
                if best != self.pinned:
                    self._pin(best)
                    self.statusBar().showMessage(f"Sharpest frame pinned: {os.path.basename(best)}", 4000)
                if self.cur == best:
                    right = self._other_in_burst(self.compare_burst, best)
                    if right:
                        self.show_pos(self.order.index(right))
        g = self._burst(path)
        self._refresh_entries([p for p in g if p in self.strip._rows or self.burst_mode])
        if self.cur in g:
            self._refresh_current_ui()

    def _on_failed(self, path, level, msg):
        if path != self.cur:
            return
        if level == RAW:
            self._raw_for = None
            self.view.set_loading(False)
            self.statusBar().showMessage(f"RAW render failed: {msg}", 8000)
        elif level in (SCREEN, FULL) and self._shown[1] is None:
            self.view.clear(self._error_text(msg))

