"""Imai main window: one big viewer, info panel on the right, filmstrip below."""
from __future__ import annotations

import os
import re

from PySide6.QtCore import QSettings, QSize, Qt, QTimer, QUrl
from PySide6.QtGui import QAction, QDesktopServices, QGuiApplication, QIcon, QKeySequence
from PySide6.QtWidgets import (QCheckBox, QComboBox, QDialog, QDialogButtonBox, QFileDialog,
                               QFormLayout, QHBoxLayout, QLabel, QLineEdit, QMainWindow,
                               QMessageBox, QPushButton, QSizePolicy, QSplitter, QTextBrowser, QToolBar,
                               QVBoxLayout, QWidget)

from . import __app_name__, __author__, __tagline__, __version__
from .loader import FULL, RAW, SCREEN, THUMB, PreviewStore
from .rawfile import RAW_EXTENSIONS, SIDECAR_EXTENSIONS, describe, rawpy_available
from .session import PICK, REJECT, Session, is_within
from .viewer import ImageView
from .widgets import GREEN, RED, Filmstrip, InfoPanel

FILTERS = ["All photos", "Undecided", "Picks", "Rejects"]


def natural_key(path):
    return [int(t) if t.isdigit() else t.lower() for t in re.split(r"(\d+)", os.path.basename(path))] + [path.lower()]


def scan_folder(folder, recursive):
    raws, xmps = [], {}
    if recursive:
        walker = ((d, files) for d, _dirs, files in os.walk(folder))
    else:
        try:
            walker = [(folder, [e.name for e in os.scandir(folder) if e.is_file()])]
        except OSError:
            walker = []
    for d, files in walker:
        for name in files:
            if name.startswith("._"):
                continue
            ext = os.path.splitext(name)[1].lower()
            full = os.path.join(d, name)
            if ext in RAW_EXTENSIONS:
                raws.append(full)
            elif ext in SIDECAR_EXTENSIONS:
                xmps.setdefault((d, os.path.splitext(name)[0].lower()), []).append(full)
    raws.sort(key=natural_key)
    sidecars = {}
    for p in raws:
        d, name = os.path.split(p)
        found = xmps.get((d, name.lower()), []) + xmps.get((d, os.path.splitext(name)[0].lower()), [])
        if found:
            sidecars[p] = sorted(set(found))
    return raws, sidecars


class OutputDialog(QDialog):
    def __init__(self, input_dir, suggestion, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Choose output folder")
        lay = QVBoxLayout(self)
        info = QLabel(f"Sorted copies will be written here.\nYour input folder is never changed:\n{input_dir}")
        info.setWordWrap(True)
        lay.addWidget(info)
        row = QHBoxLayout()
        self.edit = QLineEdit(suggestion)
        self.edit.setMinimumWidth(460)
        browse = QPushButton("Browse…")
        browse.clicked.connect(self._browse)
        row.addWidget(self.edit, 1)
        row.addWidget(browse)
        lay.addLayout(row)
        bb = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        bb.accepted.connect(self.accept)
        bb.rejected.connect(self.reject)
        lay.addWidget(bb)

    def _browse(self):
        start = self.edit.text() if os.path.isdir(self.edit.text()) else os.path.dirname(self.edit.text())
        d = QFileDialog.getExistingDirectory(self, "Output folder", start)
        if d:
            self.edit.setText(os.path.normpath(d))

    def path(self):
        return os.path.normpath(self.edit.text().strip())


class SettingsDialog(QDialog):
    def __init__(self, s: QSettings, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Settings")
        self.s = s
        form = QFormLayout(self)
        self.pick = QLineEdit(s.value("pick_name", "Picks"))
        self.rej = QLineEdit(s.value("reject_name", "Rejects"))
        self.side = QCheckBox("Also copy .xmp sidecar files")
        self.side.setChecked(s.value("sidecars", True, type=bool))
        self.rec = QCheckBox("Include subfolders when opening a folder (e.g. a card's DCIM)")
        self.rec.setChecked(s.value("recursive", False, type=bool))
        self.adv = QCheckBox("Auto-advance to the next photo after Pick / Reject")
        self.adv.setChecked(s.value("auto_advance", True, type=bool))
        form.addRow("Picks folder name", self.pick)
        form.addRow("Rejects folder name", self.rej)
        form.addRow(self.side)
        form.addRow(self.rec)
        form.addRow(self.adv)
        note = QLabel("Folder-name changes apply the next time you open a folder.")
        note.setStyleSheet("color:#8a96a3;")
        form.addRow(note)
        bb = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        bb.accepted.connect(self._ok)
        bb.rejected.connect(self.reject)
        form.addRow(bb)

    def _ok(self):
        clean = lambda t, d: re.sub(r'[<>:"/\\|?*]', "", t).strip() or d     # noqa: E731
        self.s.setValue("pick_name", clean(self.pick.text(), "Picks"))
        self.s.setValue("reject_name", clean(self.rej.text(), "Rejects"))
        self.s.setValue("sidecars", self.side.isChecked())
        self.s.setValue("recursive", self.rec.isChecked())
        self.s.setValue("auto_advance", self.adv.isChecked())
        self.accept()


SHORTCUTS = [
    ("P", "Pick — copy to the Picks folder, go to next"),
    ("X  or  Delete", "Reject — copy to the Rejects folder, go to next"),
    ("U", "Clear the decision (removes the copy)"),
    ("Ctrl+Z", "Undo the last decision"),
    ("→  /  Space", "Next photo"),
    ("←  /  Backspace", "Previous photo"),
    ("Home  /  End", "First / last photo"),
    ("N", "Jump to the next undecided photo"),
    ("Z  or  double-click", "Toggle Fit ↔ 100 % at the cursor (check the eye!)"),
    ("Mouse wheel", "Zoom at the cursor; drag to pan"),
    ("F  or  0", "Fit to window"),
    ("1  /  2  /  3", "Zoom 100 % / 200 % / 50 %"),
    ("+  /  −", "Zoom in / out"),
    ("L", "Lock zoom & position while moving through a burst"),
    ("R", "Render this frame from the RAW data (needs rawpy)"),
    ("I  /  S", "Show / hide info panel / filmstrip"),
    ("F11", "Full screen"),
    ("Ctrl+O", "Open input folder"),
    ("Ctrl+Shift+O", "Change output folder"),
    ("Ctrl+E", "Open the output folder in Explorer/Finder"),
]


class MainWindow(QMainWindow):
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
        self._raw_for = None
        self._in_display = False
        self._end_prompted = False

        self.store = PreviewStore(self)
        scr = QGuiApplication.primaryScreen()
        if scr:
            g = scr.size() * scr.devicePixelRatio()
            self.store.screen_edge = int(min(4096, max(1600, max(g.width(), g.height()))))
        self.store.imageReady.connect(self._on_image)
        self.store.infoReady.connect(self._on_info)
        self.store.histReady.connect(self._on_hist)
        self.store.loadFailed.connect(self._on_failed)

        # ---- layout ----
        self.view = ImageView()
        self.view.keep_zoom = self.s.value("keep_zoom", False, type=bool)
        self.view.zoomChanged.connect(self._on_zoom)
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
        lv.addWidget(self.view, 1)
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

        self._build_actions()
        self._build_status()

        self._full_timer = QTimer(self)
        self._full_timer.setSingleShot(True)
        self._full_timer.setInterval(350)
        self._full_timer.timeout.connect(self._preload_full)
        self._thumb_timer = QTimer(self)
        self._thumb_timer.setSingleShot(True)
        self._thumb_timer.setInterval(120)
        self._thumb_timer.timeout.connect(self._request_thumbs)

        geo = self.s.value("geometry")
        if geo:
            self.restoreGeometry(geo)
        else:
            self.resize(1500, 950)
        self.view.show_message("Open a folder of RAW files  (Ctrl+O)\nor drop a folder onto this window")
        if initial_folder and os.path.isdir(initial_folder):
            QTimer.singleShot(0, lambda: self.open_input(initial_folder))

    # ------------------------------------------------------------------ UI build
    def _act(self, text, keys, slot, checkable=False, checked=False, toolbar=None, tip=None):
        a = QAction(text, self)
        if keys:
            a.setShortcuts([QKeySequence(k) for k in keys])
            a.setShortcutContext(Qt.ShortcutContext.WindowShortcut)
        a.setCheckable(checkable)
        if checkable:
            a.setChecked(checked)
            a.toggled.connect(slot)
        else:
            a.triggered.connect(slot)
        if tip or keys:
            a.setToolTip(f"{tip or text}  ({keys[0]})" if keys else tip)
        self.addAction(a)
        if toolbar is not None:
            toolbar.addAction(a)
        return a

    def _build_actions(self):
        tb = QToolBar("Main")
        tb.setMovable(False)
        tb.setIconSize(QSize(18, 18))
        tb.setToolButtonStyle(Qt.ToolButtonStyle.ToolButtonTextOnly)
        self.addToolBar(tb)
        self.toolbar = tb
        self._act("📂 Open folder", ["Ctrl+O"], lambda: self.open_input(), toolbar=tb)
        self._act("📁 Output…", ["Ctrl+Shift+O"], self.change_output, toolbar=tb)
        tb.addSeparator()
        self._act("✓ Pick", ["P"], lambda: self.decide(PICK), toolbar=tb)
        self._act("✕ Reject", ["X", "Delete"], lambda: self.decide(REJECT), toolbar=tb)
        self._act("↶ Undo", ["Ctrl+Z"], self.undo, toolbar=tb)
        tb.addSeparator()
        self._act("Fit", ["F", "0"], self.view.fit, toolbar=tb)
        self._act("100%", ["1"], lambda: self.view.zoom_to_percent(100), toolbar=tb)
        self.lock_act = self._act("🔒 Lock zoom", ["L"], self._set_keep_zoom, checkable=True,
                                  checked=self.view.keep_zoom, toolbar=tb)
        self._act("RAW render", ["R"], self.render_raw, toolbar=tb)
        tb.addSeparator()
        self.filter_box = QComboBox()
        self.filter_box.addItems(FILTERS)
        self.filter_box.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.filter_box.currentIndexChanged.connect(self._apply_filter)
        tb.addWidget(self.filter_box)
        spacer = QWidget()
        spacer.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Preferred)
        tb.addWidget(spacer)
        self._act("⚙ Settings", None, self.open_settings, toolbar=tb)
        self._act("? Shortcuts", ["F1", "?"], self.show_help, toolbar=tb)
        self._act("About", None, self.show_about, toolbar=tb)

        self._act("Next", ["Right", "Space"], lambda: self.go(1))
        self._act("Previous", ["Left", "Backspace"], lambda: self.go(-1))
        self._act("First", ["Home"], lambda: self.show_pos(0))
        self._act("Last", ["End"], lambda: self.show_pos(len(self.order) - 1))
        self._act("Next undecided", ["N"], self.next_undecided)
        self._act("Clear decision", ["U"], lambda: self.decide(None))
        self._act("Toggle zoom", ["Z"], self._toggle_zoom_at_cursor)
        self._act("200%", ["2"], lambda: self.view.zoom_to_percent(200))
        self._act("50%", ["3"], lambda: self.view.zoom_to_percent(50))
        self._act("Zoom in", ["+", "=", "Ctrl++"], lambda: self.view.zoom_by(1.25))
        self._act("Zoom out", ["-", "Ctrl+-"], lambda: self.view.zoom_by(0.8))
        self._act("Info panel", ["I"], lambda: self._toggle(self.panel, "show_info"))
        self._act("Filmstrip", ["S"], lambda: self._toggle(self.strip, "show_strip"))
        self._act("Full screen", ["F11"], self._toggle_fullscreen)
        self._act("Leave full screen", ["Escape"], lambda: self.isFullScreen() and self._toggle_fullscreen())
        self._act("Open output folder", ["Ctrl+E"], self.open_output_folder)

    def _build_status(self):
        sb = self.statusBar()
        self.st_pos = QLabel("")
        self.st_counts = QLabel("")
        self.st_copy = QLabel("")
        self.st_out = QLabel("")
        self.st_out.setStyleSheet("color:#8a96a3;")
        sb.addWidget(self.st_pos)
        sb.addWidget(self.st_counts)
        sb.addWidget(self.st_copy)
        sb.addPermanentWidget(self.st_out)

    # ------------------------------------------------------------------ folders
    def open_input(self, folder=None):
        if folder is None:
            folder = QFileDialog.getExistingDirectory(self, "Open a folder of RAW files",
                                                      self.s.value("last_input", os.path.expanduser("~")))
            if not folder:
                return
        folder = os.path.normpath(folder)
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
        self.input_dir = folder
        self.s.setValue("last_input", folder)
        self.files, self.sidecars = files, sidecars
        self.store.cancel_pending()
        self.store.cancel_pending(thumbs=True)
        self._raw_for = None
        self._end_prompted = False
        self.filter_box.blockSignals(True)
        self.filter_box.setCurrentIndex(0)
        self.filter_box.blockSignals(False)
        self._apply_filter(0, keep=None)
        self.setWindowTitle(f"{__app_name__} — {folder}")
        # resume where you stopped: first undecided photo
        first = next((i for i, p in enumerate(self.order) if self._state(p) is None), 0)
        self.show_pos(first)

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
            for p in self.files:
                self.strip.set_state(p, self._state(p))
            self._refresh_current_ui()

    def open_output_folder(self):
        if self.session:
            QDesktopServices.openUrl(QUrl.fromLocalFile(self.session.output_dir))

    # ------------------------------------------------------------------ navigation
    @property
    def cur(self):
        return self.order[self.pos] if 0 <= self.pos < len(self.order) else None

    def _rel(self, path):
        return os.path.relpath(path, self.input_dir)

    def _state(self, path):
        return self.session.states.get(self._rel(path)) if self.session else None

    def _apply_filter(self, idx, keep="current"):
        cur = self.cur if keep == "current" else None
        f = FILTERS[idx]
        if f == "Undecided":
            self.order = [p for p in self.files if self._state(p) is None]
        elif f == "Picks":
            self.order = [p for p in self.files if self._state(p) == PICK]
        elif f == "Rejects":
            self.order = [p for p in self.files if self._state(p) == REJECT]
        else:
            self.order = list(self.files)
        self.strip.populate(self.order)
        for p in self.order:
            st = self._state(p)
            if st:
                self.strip.set_state(p, st)
            th = self.store.get(p, THUMB)
            if th:
                self.strip.set_thumb(p, th[0])
        if not self.order:
            self.pos = -1
            self._shown = (None, None)
            self.view.clear(f"No photos in “{f}”.")
            self.panel.set_rows([])
            self._update_status()
            return
        if keep == "current":
            self.show_pos(self.order.index(cur) if cur in self.order else 0)

    def go(self, delta):
        if not self.order:
            return
        n = self.pos + delta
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
        if self._raw_for != path:
            self._raw_for = None
        self._display_best(new_photo=True)
        self._prefetch()
        self._refresh_current_ui()
        self.strip.blockSignals(True)
        self.strip.setCurrentRow(pos)
        self.strip.blockSignals(False)
        self.strip.scrollToItem(self.strip.item(pos))
        self._thumb_timer.start()

    def _refresh_current_ui(self):
        path = self.cur
        if not path:
            return
        self.panel.name.setText(os.path.basename(path))
        sub = os.path.dirname(self._rel(path))
        self.panel.position.setText(f"{self.pos + 1} of {len(self.order)}" + (f"   ·   {sub}" if sub not in ("", ".") else ""))
        self._update_info(path)
        self.panel.hist.set_data(self.store.hist.get(path))
        st = self._state(path)
        self.panel.set_state(st)
        self.view.set_badge({PICK: "✓ PICK", REJECT: "✕ REJECT"}.get(st, ""), {PICK: GREEN, REJECT: RED}.get(st, ""))
        self._update_status()

    def _update_info(self, path):
        meta = self.store.meta.get(path)
        if meta is None:
            self.panel.set_rows([("", "reading…")])
        else:
            self.panel.set_rows(describe(meta, self.store.preview_size.get(path)))

    def _update_status(self):
        if not self.order:
            self.st_pos.setText("")
        else:
            self.st_pos.setText(f"  {self.pos + 1} / {len(self.order)}  ")
        if self.session:
            p, r = self.session.counts()
            und = len(self.files) - p - r
            txt = f"Picks {p}   ·   Rejects {r}   ·   Undecided {und}   (of {len(self.files)})"
            self.st_counts.setText(txt)
            self.panel.counts.setText(txt.replace("   ·   ", "\n").replace("   (of", "\nTotal").rstrip(")"))

    def _on_copy_queue(self, n):
        self.st_copy.setText(f"   copying {n}…" if n else "   ✓ all copies written")

    # ------------------------------------------------------------------ display
    def _needs_hi(self):
        if self.view.is_fit() or not self.cur:
            return False
        ps = self.store.preview_size.get(self.cur)
        if not ps or not ps[0]:
            return True
        ratio = self.store.screen_edge / max(ps)
        return self.view.zoom_percent() / 100 > ratio * 1.05

    def _display_best(self, new_photo):
        path = self.cur
        if not path or self._in_display:
            return
        want_hi = self._needs_hi()
        st = self.store
        if self._raw_for == path and st.has(path, RAW):
            level = RAW
        elif want_hi and st.has(path, FULL):
            level = FULL
        elif st.has(path, SCREEN):
            level = SCREEN
        elif st.has(path, FULL):
            level = FULL
        elif st.has(path, THUMB):
            level = THUMB
        else:
            level = None
        if level is None:
            if new_photo:
                self._shown = (path, None)
                msg = st.errors.get(path)
                self.view.clear(self._error_text(msg) if msg else "")
            return
        if self._shown == (path, level) and not new_photo:
            self.view.set_loading(want_hi and level < FULL)
            return
        img, w, h = st.get(path, level)
        self._shown = (path, level)
        self._in_display = True
        try:
            self.view.set_image(img, w, h, new_photo=new_photo)
        finally:
            self._in_display = False
        raw_wait = self._raw_for == path and level != RAW
        self.view.loading.setText("rendering RAW…" if raw_wait else "loading full resolution…")
        self.view.set_loading((want_hi and level < FULL) or raw_wait)
        if self.view.is_fit() is False and self._needs_hi():
            st.request(path, FULL, 2000)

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

    def _request_thumbs(self):
        if not self.order:
            return
        self.store.cancel_pending(thumbs=True)
        rows = self.strip.visible_rows()
        mid = (rows.start + rows.stop) // 2
        for r in rows:
            p = self.order[r]
            if not self.store.has(p, THUMB):
                self.store.request(p, THUMB, 100 - abs(r - mid))

    def _on_zoom(self):
        if self._in_display:
            return
        if self._needs_hi() and self.cur:
            self.store.request(self.cur, FULL, 2000)
        self._display_best(new_photo=False)

    def _on_image(self, path, level):
        if level == SCREEN and not self.store.has(path, THUMB):
            img, w, h = self.store.get(path, SCREEN)
            self.store.put(path, THUMB, img.scaled(200, 200, Qt.AspectRatioMode.KeepAspectRatio,
                                                   Qt.TransformationMode.SmoothTransformation), w, h)
            self.strip.set_thumb(path, self.store.get(path, THUMB)[0])
        elif level == THUMB:
            self.strip.set_thumb(path, self.store.get(path, THUMB)[0])
        if path == self.cur:
            self._display_best(new_photo=self._shown[0] != path or self._shown[1] is None)

    def _on_info(self, path):
        if path == self.cur:
            self._update_info(path)

    def _on_hist(self, path):
        if path == self.cur:
            self.panel.hist.set_data(self.store.hist.get(path))

    def _on_failed(self, path, level, msg):
        if path != self.cur:
            return
        if level == RAW:
            self._raw_for = None
            self.view.set_loading(False)
            self.statusBar().showMessage(f"RAW render failed: {msg}", 8000)
        elif level in (SCREEN, FULL) and self._shown[1] is None:
            self.view.clear(self._error_text(msg))

    # ------------------------------------------------------------------ decisions
    def decide(self, state):
        path = self.cur
        if not path or not self.session:
            return
        self.session.set_state(self._rel(path), path, self.sidecars.get(path, ()), state)
        self.strip.set_state(path, state)
        self._refresh_current_ui()
        if state is not None and self.s.value("auto_advance", True, type=bool):
            if self.pos + 1 < len(self.order):
                self.show_pos(self.pos + 1)
            else:
                self._end_of_list()

    def undo(self):
        if not self.session:
            return
        rel = self.session.undo()
        if rel is None:
            self.statusBar().showMessage("Nothing to undo", 2500)
            return
        path = os.path.join(self.input_dir, rel)
        self.strip.set_state(path, self._state(path))
        if path in self.order:
            self.show_pos(self.order.index(path))
        else:
            self._refresh_current_ui()
        self.statusBar().showMessage(f"Undone: {os.path.basename(path)}", 2500)

    def _end_of_list(self):
        if not self.session:
            return
        p, r = self.session.counts()
        und = len(self.files) - p - r
        box = QMessageBox(self)
        box.setWindowTitle("End of folder")
        box.setText(f"<b>You reached the last photo.</b><br><br>Picks: {p}<br>Rejects: {r}<br>Undecided: {und}")
        open_b = box.addButton("Open Picks folder", QMessageBox.ButtonRole.AcceptRole)
        und_b = box.addButton("Go to first undecided", QMessageBox.ButtonRole.ActionRole) if und else None
        box.addButton("Stay here", QMessageBox.ButtonRole.RejectRole)
        box.exec()
        if box.clickedButton() is open_b:
            QDesktopServices.openUrl(QUrl.fromLocalFile(self.session.pick_dir))
        elif und_b is not None and box.clickedButton() is und_b:
            self.pos = -1
            self.next_undecided()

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

    def _toggle_zoom_at_cursor(self):
        from PySide6.QtGui import QCursor
        vp = self.view.viewport()
        pos = vp.mapFromGlobal(QCursor.pos())
        self.view.toggle_zoom(pos if vp.rect().contains(pos) else None)

    def _set_keep_zoom(self, on):
        self.view.keep_zoom = on
        self.s.setValue("keep_zoom", on)
        self.statusBar().showMessage("Zoom locked across photos" if on else "Zoom resets to Fit on each photo", 2500)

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

    def open_settings(self):
        SettingsDialog(self.s, self).exec()

    def show_help(self):
        rows = "".join(f"<tr><td style='padding:3px 14px 3px 0'><b>{k}</b></td><td>{v}</td></tr>" for k, v in SHORTCUTS)
        dlg = QDialog(self)
        dlg.setWindowTitle("Keyboard shortcuts")
        lay = QVBoxLayout(dlg)
        tb = QTextBrowser()
        tb.setHtml(f"<h3>Imai shortcuts</h3><table>{rows}</table>"
                   "<p style='color:#8a96a3'>Decisions are copies: your input folder is never modified.</p>")
        tb.setMinimumSize(560, 520)
        lay.addWidget(tb)
        dlg.exec()

    def show_about(self):
        QMessageBox.about(self, f"About {__app_name__}",
                          f"<h2>{__app_name__} {__version__}</h2><p><i>{__tagline__}.</i></p>"
                          f"<p><b>Imai</b> (இமை) is Tamil for <i>eyelid</i> — decide on each frame in a blink.</p>"
                          f"<p>Created by {__author__}. Built with AI assistance.</p>"
                          "<p>Uses Qt / PySide6 (LGPL v3), LibRaw via rawpy (LGPL v2.1 / CDDL), "
                          "Python (PSF). See NOTICE.txt for details.</p>")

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
        if self.session:
            n = self.session.worker.pending()
            if n:
                self.statusBar().showMessage(f"Finishing {n} copies…")
                QGuiApplication.processEvents()
            self.session.close()
        self.store.shutdown()
        super().closeEvent(e)
