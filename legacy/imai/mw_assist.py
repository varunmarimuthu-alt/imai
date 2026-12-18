# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Main window: first pass, last pass and card import."""
from __future__ import annotations


from PySide6.QtCore import Qt
from PySide6.QtWidgets import (QMessageBox, QProgressDialog)

from .assist import BLURRY, KEEPER, first_pass, last_pass
from .importer import ImportWorker
from .loader import ANALYZE
from .session import PICK, REJECT

from .ui_common import (FILTERS, analysis_available)
from .dialogs import (ImportDialog)


class AssistMixin:
    """Main window: first pass, last pass and card import. Mixed into MainWindow (see mainwindow.py)."""

    # ------------------------------------------------------------------ first pass / last pass
    def _analyse_folder(self):
        if not analysis_available() or not self.files:
            return
        self._analysing = True
        for i, p in enumerate(self.files):
            self.store.request(p, ANALYZE, -10 - i, sticky=True)
        done = sum(1 for p in self.files if p in self.store.sharp or p in self.store.errors)
        if done >= len(self.files):
            self._analysing = False
            self._compute_suggestions(ask=True)
        else:
            self._assist_text = f"first pass {done}/{len(self.files)}"
            self._update_bg_status()

    def _compute_suggestions(self, ask=False):
        if self.scanner is not None and len(self.meta_all) < len(self.files):
            self._suggest_after_scan = bool(ask or self._suggest_after_scan)
            return
        groups = self.groups or [[p] for p in self.files]
        ratio = float(self.s.value("blur_ratio", 0.6))
        self.suggest = first_pass(groups, {p: self.store.sharp.get(p) for p in self.files}, ratio)
        self._suggest_done = True
        self._refresh_entries(self.order)
        if self.cur:
            self._refresh_current_ui()
        keepers = sum(1 for v in self.suggest.values() if v == KEEPER)
        soft = [p for p, v in self.suggest.items() if v == BLURRY and self._state(p) is None]
        self.statusBar().showMessage(f"First pass: {keepers} suggested keeper(s) ◆, {len(soft)} soft frame(s) ≈. "
                                     "Use the filter menu to view them.", 8000)
        if ask and soft and self.s.value("first_pass", "suggest") == "ask":
            self.apply_suggestions()

    def apply_suggestions(self, confirm=True):
        if not self.session or not self.files:
            return
        if not self._suggest_done:
            if not self._analysing:
                self._analyse_folder()
            self.statusBar().showMessage("Measuring sharpness for the first pass… try again when it finishes.", 5000)
            return
        soft = [p for p in self.files if self.suggest.get(p) == BLURRY and self._state(p) is None]
        keep = [p for p in self.files if self.suggest.get(p) == KEEPER and self._state(p) is None] \
            if self.s.value("apply_picks_keepers", False, type=bool) else []
        if not soft and not keep:
            self.statusBar().showMessage("No undecided frames to apply suggestions to.", 4000)
            return
        if confirm:
            msg = f"Reject {len(soft)} frame(s) that look soft?" + (f"\nPick {len(keep)} suggested keeper(s)?" if keep else "")
            msg += "\n\nThey are copied to the output folder like any decision. One Ctrl+Z undoes all of it."
            if QMessageBox.question(self, "Apply first-pass suggestions", msg) != QMessageBox.StandardButton.Yes:
                return
        b = self.session.new_batch()
        for p in soft:
            self.session.set_state(self._rel(p), self._src(p), self.sidecars.get(p, ()), REJECT, batch=b)
        for p in keep:
            self.session.set_state(self._rel(p), self._src(p), self.sidecars.get(p, ()), PICK, batch=b)
        self._move_to_end(soft, "first")
        self.statusBar().showMessage(f"{len(soft)} soft frame(s) rejected and moved to the end of the filmstrip"
                                     + (f", {len(keep)} keeper(s) picked" if keep else "")
                                     + ". Scroll to the end to pick any back (P). Ctrl+Z undoes all.", 9000)

    def _move_to_end(self, paths, reason):
        moved = set(paths)
        cur, old = self.cur, list(self.order)
        for p in paths:
            self.tail.pop(p, None)
            self.tail[p] = reason
        if cur in moved:
            # stay where you were in the list: continue with the next photo that wasn't moved
            i = old.index(cur)
            nxt = next((p for p in old[i:] + old[:i] if p not in moved), cur)
            self._rebuild_order(keep=False)
            self.pos = -1
            self.show_pos(self.order.index(nxt) if nxt in self.order else 0)
        else:
            self._rebuild_order()

    def _lastpass_culls(self):
        """Picks the last pass would cull (not the 'still undecided' notes)."""
        return [p for p in self.files if self._state(p) == PICK
                and any(m != "still undecided" for m in self.flags.get(p, []))]

    def move_lastpass_to_end(self):
        culls = self._lastpass_culls()
        if not culls:
            self.statusBar().showMessage("The last pass has no flagged picks to move.", 4000)
            return 0
        self._move_to_end(culls, "last")
        self.statusBar().showMessage(f"{len(culls)} flagged pick(s) moved to the end of the filmstrip (dashed red). "
                                     "They are still picked: X rejects, P keeps.", 8000)
        return len(culls)

    def _compute_last_pass(self):
        states = {p: self._state(p) for p in self.files}
        clip = {}
        for p in self.files:
            rs = self.store.rawstats.get(p)
            clip[p] = (rs or {}).get("clip_hi") or (self.store.hist.get(p) or {}).get("clip_hi", 0)
        groups = self.groups or [[p] for p in self.files]
        self.flags, summary = last_pass(groups, states, dict(self.store.sharp), clip,
                                        float(self.s.value("blur_ratio", 0.6)))
        self._refresh_entries(self.order)
        return summary

    def run_last_pass(self):
        if not self.files or not self.session:
            return
        missing = [p for p in self.files if p not in self.store.sharp and p not in self.store.errors]
        if missing and not self._analysing:
            self._analyse_folder()
        summary = self._compute_last_pass()
        lines = "<br>".join(f"⚑ {v} × {k}" for k, v in summary.items()) or "Nothing to flag — looks good. ✓"
        if missing:
            lines += f"<br><br><i>Sharpness not measured yet for {len(missing)} photo(s); run this again when the " \
                     "first pass has finished for a complete check.</i>"
        box = QMessageBox(self)
        box.setWindowTitle("Last pass")
        box.setText(f"<b>Checked {len(self.files)} photos.</b><br><br>{lines}")
        mv = box.addButton("Move flagged picks to the end", QMessageBox.ButtonRole.ActionRole) \
            if self._lastpass_culls() else None
        rv = box.addButton("Review flagged photos", QMessageBox.ButtonRole.AcceptRole) if self.flags else None
        box.addButton("Close", QMessageBox.ButtonRole.RejectRole)
        box.exec()
        if mv is not None and box.clickedButton() is mv:
            self.move_lastpass_to_end()
        elif rv is not None and box.clickedButton() is rv:
            self._show_flags()
        if self.cur:
            self._refresh_current_ui()

    def _show_flags(self):
        self.filter_box.setCurrentIndex(FILTERS.index("Last-pass flags ⚑"))
        if self.order:
            self.show_pos(0)

    # ------------------------------------------------------------------ import
    def import_card(self):
        if self.importer and self.importer.isRunning():
            self.statusBar().showMessage("An import is already running.", 4000)
            return
        dlg = ImportDialog(self.s, self)
        if not dlg.exec():
            return
        s = self.s
        self.importer = ImportWorker(s.value("import_src"), s.value("import_dest"),
                                     s.value("import_backup") if s.value("import_use_backup", True, type=bool) else None,
                                     s.value("import_template", "{name}"), s.value("import_dated", True, type=bool),
                                     s.value("import_all", False, type=bool), s.value("import_verify", False, type=bool),
                                     self)
        pd = QProgressDialog("Importing…", "Stop", 0, 0, self)
        pd.setWindowTitle("Import memory card")
        pd.setWindowModality(Qt.WindowModality.NonModal)
        pd.setMinimumDuration(0)
        pd.setAutoClose(False)
        pd.setAutoReset(False)
        pd.canceled.connect(self.importer.stop)
        self._import_dlg = pd
        self.importer.progress.connect(self._on_import_progress)
        self.importer.done.connect(self._on_import_done)
        self.importer.start()
        pd.show()

    def _on_import_progress(self, i, n, name):
        pd = getattr(self, "_import_dlg", None)
        if pd:
            pd.setMaximum(n)
            pd.setValue(i)
            pd.setLabelText(f"Importing {i} / {n}   {name}")
        self.st_bg.setText(f"importing {i}/{n}")

    def _on_import_done(self, res):
        pd = getattr(self, "_import_dlg", None)
        if pd:
            pd.close()
            self._import_dlg = None
        self._update_bg_status()
        err = res.get("errors", [])
        text = (f"Copied {res['copied']} photo(s), skipped {res['skipped']} already imported.\n"
                f"Working folder: {res['dest']}" + (f"\nBackup: {res['backup']}" if res.get("backup") else ""))
        if err:
            text += f"\n\n{len(err)} problem(s):\n" + "\n".join(err[:8])
        QMessageBox.information(self, "Import finished", text)
        folders = res.get("folders") or []
        if self.s.value("import_cull", True, type=bool) and folders:
            if len(folders) == 1:
                self.open_input(folders[0])
            else:
                self.open_input(res["dest"], recursive=True)

