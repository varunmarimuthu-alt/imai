# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Main window: decisions, ratings, labels, undo, burst view and compare."""
from __future__ import annotations

import os

from PySide6.QtCore import Qt, QUrl
from PySide6.QtGui import QDesktopServices
from PySide6.QtWidgets import (QMessageBox)

from .loader import ANALYZE, FULL, SCREEN, THUMB
from .session import PICK, REJECT

from .ui_common import (analysis_available)


class CullMixin:
    """Main window: decisions, ratings, labels, undo, burst view and compare. Mixed into MainWindow (see mainwindow.py)."""

    # ------------------------------------------------------------------ decisions, ratings
    def decide(self, state, advance=True):
        path = self.cur
        if not path or not self.session:
            return
        self.session.set_state(self._rel(path), self._src(path), self.sidecars.get(path, ()), state)
        if self.tail.get(path) == "last":
            self.tail[path] = "reviewed"
        if self.flags:
            self._compute_last_pass()
        self._refresh_entries([path])
        self._refresh_current_ui()
        if advance and state is not None and self.s.value("auto_advance", True, type=bool):
            self.go(1)

    def keep_best(self):
        path = self.cur
        g = self._burst(path)
        if not path or not self.session:
            return
        if len(g) < 2:
            self.statusBar().showMessage("This frame isn't part of a burst — use P / X.", 3000)
            return
        b = self.session.new_batch()
        n = 0
        for p in g:
            rel = self._rel(p)
            if p == path:
                self.session.set_state(rel, self._src(p), self.sidecars.get(p, ()), PICK, batch=b)
            elif self.session.states.get(rel) is None:
                self.session.set_state(rel, self._src(p), self.sidecars.get(p, ()), REJECT, batch=b)
                n += 1
        self._refresh_entries(g)
        self.statusBar().showMessage(f"Kept {os.path.basename(path)}, rejected {n} other frame(s). Ctrl+Z undoes all.", 5000)
        after = [i for i, p in enumerate(self.order) if p in g]
        nxt = (max(after) + 1) if after else self.pos + 1
        if nxt < len(self.order):
            self.show_pos(nxt)
        else:
            self._refresh_current_ui()
            self._end_of_list()

    def jump_sharpest(self):
        g = self._burst(self.cur)
        if len(g) < 2:
            self.statusBar().showMessage("This frame isn't part of a burst.", 3000)
            return
        if not analysis_available():
            self.statusBar().showMessage("Sharpness needs NumPy (included in the installer).", 5000)
            return
        missing = [p for p in g if p not in self.store.sharp]
        if missing:
            for i, p in enumerate(missing):
                self.store.request(p, ANALYZE, 600 - i)
            self.statusBar().showMessage(f"Measuring sharpness of {len(missing)} frame(s)… press J again in a moment.", 4000)
            return
        best = max((p for p in g if self.store.sharp.get(p) is not None), key=lambda p: self.store.sharp[p], default=None)
        if best is None:
            return
        if best in self.order:
            self.show_pos(self.order.index(best))
        else:
            self.statusBar().showMessage(f"Sharpest is {os.path.basename(best)} (hidden by the current filter).", 5000)

    def rate(self, n):
        path = self.cur
        if not path or not self.session:
            return
        rel = self._rel(path)
        if n and self.session.ratings.get(rel) == n:
            n = 0
        self.session.set_rating(rel, n)
        self._refresh_entries([path])
        self._refresh_current_ui()

    def label(self, name):
        path = self.cur
        if not path or not self.session:
            return
        rel = self._rel(path)
        self.session.set_label(rel, None if self.session.labels.get(rel) == name else name)
        self._refresh_entries([path])
        self._refresh_current_ui()

    def undo(self):
        if not self.session:
            return
        before = dict(self.session.states)
        rel = self.session.undo()
        if rel is None:
            self.statusBar().showMessage("Nothing to undo", 2500)
            return
        changed = {r for r in set(before) | set(self.session.states) if before.get(r) != self.session.states.get(r)}
        back = [p for p in (os.path.join(self.input_dir, r) for r in changed)
                if (self.tail.get(p) == "first" and self._state(p) != REJECT)
                or (self.tail.get(p) == "last" and self._state(p) != PICK)]
        if back:
            for p in back:
                self.tail.pop(p, None)
            self._rebuild_order()
        self._refresh_entries([os.path.join(self.input_dir, r) for r in changed | {rel}])
        path = os.path.join(self.input_dir, rel)
        if path in self.order:
            self.show_pos(self.order.index(path))
        else:
            self._refresh_current_ui()
        self.statusBar().showMessage(f"Undone: {os.path.basename(path)}" + (f" (+{len(changed) - 1} more)" if len(changed) > 1 else ""), 3000)

    def _end_of_list(self):
        if not self.session:
            return
        p, r = self.session.counts()
        und = len(self.files) - p - r
        box = QMessageBox(self)
        box.setWindowTitle("End of folder")
        text = f"<b>You reached the last photo.</b><br><br>Picks: {p}<br>Rejects: {r}<br>Undecided: {und}"
        review_b = None
        moved = 0
        if self.s.value("last_pass", "end") in ("end", "auto"):
            summary = self._compute_last_pass()
            if self.s.value("last_pass", "end") == "auto":
                moved = self.move_lastpass_to_end()
            if summary:
                text += "<br><br><b>Last pass found:</b><br>" + "<br>".join(f"⚑ {v} × {k}" for k, v in summary.items())
            if moved:
                text += (f"<br><br>{moved} flagged pick(s) were moved to the end of the filmstrip (dashed red). "
                         "They are still picked — press → to go through them; X rejects, P keeps.")
        box.setText(text)
        if self.flags:
            review_b = box.addButton("Review flagged photos", QMessageBox.ButtonRole.ActionRole)
        open_b = box.addButton("Open Picks folder", QMessageBox.ButtonRole.AcceptRole)
        und_b = box.addButton("Go to first undecided", QMessageBox.ButtonRole.ActionRole) if und else None
        box.addButton("Stay here", QMessageBox.ButtonRole.RejectRole)
        box.exec()
        if review_b is not None and box.clickedButton() is review_b:
            self._show_flags()
        elif box.clickedButton() is open_b:
            QDesktopServices.openUrl(QUrl.fromLocalFile(self.session.pick_dir))
        elif und_b is not None and box.clickedButton() is und_b:
            self.pos = -1
            self.next_undecided()

    # ------------------------------------------------------------------ burst view & compare
    def toggle_burst_view(self, on):
        if on and not self.cur:
            self.burst_act.setChecked(False)
            return
        if on and self.survey_mode:
            self.survey_act.setChecked(False)
        self.burst_mode = on
        if on:
            self._show_grid()
            self.stack.setCurrentWidget(self.grid)
        else:
            self.stack.setCurrentWidget(self.views)

    def _show_grid(self):
        g = self._burst(self.cur)
        self.grid.show_group(g, self.cur)
        for p in g:
            th = self.store.get(p, THUMB)
            if th:
                self.grid.set_thumb(p, th[0])
            self.store.request(p, ANALYZE, 600)
        self._refresh_entries(g)

    def _grid_clicked(self, item):
        p = item.data(Qt.ItemDataRole.UserRole)
        if p in self.order:
            self.show_pos(self.order.index(p))
        else:
            self.statusBar().showMessage("That frame is hidden by the current filter.", 3000)

    def _grid_double_clicked(self, item):
        self._grid_clicked(item)
        self.burst_act.setChecked(False)

    def _sharpest(self, group):
        """Sharpest frame of a burst, or None while scores are still being measured."""
        if not all(p in self.store.sharp for p in group):
            return None
        scored = [p for p in group if self.store.sharp.get(p) is not None]
        return max(scored, key=lambda p: self.store.sharp[p]) if scored else None

    def _pin(self, path):
        self.pinned = path
        self._shown2 = (None, None)
        self.store.request(path, SCREEN, 1500)
        self.store.request(path, FULL, 1400)
        self._display_pinned(new_photo=True)

    def _other_in_burst(self, group, avoid):
        """Frame to show on the right: the current one if it isn't pinned, else the
        next undecided (then any) frame of the burst."""
        if self.cur in group and self.cur != avoid:
            return self.cur
        cands = [p for p in group if p != avoid and p in self.order]
        und = [p for p in cands if self._state(p) is None]
        return (und or cands or [None])[0]

    def toggle_compare(self, on):
        """Burst frame: the burst's sharpest frame is pinned on the left and the other frames
        of that burst are browsed on the right; moving into another burst closes compare.
        Single frame: that frame is pinned and you browse on as usual."""
        if on:
            if not self.cur:
                self.compare_act.setChecked(False)
                return
            if self.burst_mode:
                self.burst_act.setChecked(False)
            if self.survey_mode:
                self.survey_act.setChecked(False)
            g = self._burst(self.cur)
            self.view2.show()
            half = max(200, self.views.width() // 2)
            self.views.setSizes([half, half])
            if len(g) > 1:
                self.compare_burst = list(g)
                best = self._sharpest(g)
                self._pin_auto = best is None
                if best is None:                      # measure, then re-pin automatically
                    for i, p in enumerate(g):
                        self.store.request(p, ANALYZE, 700 - i)
                    best = self.cur
                    msg = "Compare burst: measuring sharpness — the sharpest frame will be pinned on the left."
                else:
                    msg = "Compare burst: sharpest frame pinned on the left; browse the burst on the right."
                self._pin(best)
                right = self._other_in_burst(g, best)
                self.statusBar().showMessage(msg + "  Leaving the burst closes compare.", 6000)
                if right and right != self.cur:
                    self.show_pos(self.order.index(right))
            else:
                self.compare_burst = None
                self._pin_auto = False
                self._pin(self.cur)
                self.statusBar().showMessage("Compare: this frame is pinned on the left; browse on the right. "
                                             "C closes and continues from the photo on the right.", 6000)
                if self.pos + 1 < len(self.order):
                    self.show_pos(self.pos + 1)
        else:
            self.pinned = None
            self.compare_burst = None
            self._pin_auto = False
            self.view2.hide()
            self.view2.clear()
        self._refresh_current_ui()

    def decide_pinned(self, state):
        """Shift+P / Shift+X: decide the pinned (left) frame without leaving compare."""
        p = self.pinned
        if not p or not self.session:
            return
        self.session.set_state(self._rel(p), self._src(p), self.sidecars.get(p, ()), state)
        self._refresh_entries([p])
        self.view2.set_info(("✓ PICK  ·  " if state == PICK else "✕ REJECT  ·  ") + "PINNED  ·  " + self._overlay_text(p))
        self._update_status()

    def _leave_compare(self, why):
        self.compare_act.setChecked(False)
        self.statusBar().showMessage(why, 4000)

    def repin(self):
        if not self.cur:
            return
        if not self.pinned:
            self.compare_act.setChecked(True)
            return
        self._pin_auto = False
        self._pin(self.cur)
        self._refresh_current_ui()

