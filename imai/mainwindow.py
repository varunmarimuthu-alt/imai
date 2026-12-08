"""Imai main window: big viewer (or burst grid / compare), info panel on the right, filmstrip below."""
from __future__ import annotations

import os
import re
import shutil

from PySide6.QtCore import QSettings, QStandardPaths, Qt, QTimer, QUrl
from PySide6.QtGui import QAction, QDesktopServices, QGuiApplication, QKeySequence
from PySide6.QtWidgets import (QCheckBox, QComboBox, QDialog, QDialogButtonBox, QDoubleSpinBox,
                               QFileDialog, QFormLayout, QHBoxLayout, QLabel, QLineEdit, QMainWindow,
                               QMessageBox, QPushButton, QSizePolicy, QSplitter, QStackedWidget,
                               QTextBrowser, QToolBar, QVBoxLayout, QWidget)

from . import __app_name__, __author__, __tagline__, __version__
from .analysis import AVAILABLE as _ANALYSIS_OK
from .analysis import clipping_overlay
from .background import CardCache, MetaScanner, group_bursts, is_removable
from .loader import ANALYZE, FULL, RAW, SCREEN, THUMB, PreviewStore
from .rawfile import (RAW_EXTENSIONS, SIDECAR_EXTENSIONS, af_rect, capture_ts, describe, lens_name,
                      rawpy_available)
from .session import PICK, REJECT, Session, is_within
from .viewer import ImageView
from .widgets import GREEN, RED, BurstGrid, FilterDialog, Filmstrip, InfoPanel
from .xmp import LABEL_COLORS, LABELS

FILTERS = ["All photos", "Undecided", "Picks", "Rejects"]


def analysis_available():
    return _ANALYSIS_OK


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
        self.zaf = QCheckBox("Z zooms to the camera's focus point when it is recorded")
        self.zaf.setChecked(s.value("z_to_af", True, type=bool))
        self.gap = QDoubleSpinBox()
        self.gap.setRange(0.1, 10.0)
        self.gap.setSingleStep(0.1)
        self.gap.setSuffix(" s")
        self.gap.setValue(float(s.value("burst_gap", 1.0)))
        self.cache = QComboBox()
        for label, val in (("Automatic — only for memory cards / removable drives", "auto"),
                           ("Always", "always"), ("Off", "off")):
            self.cache.addItem(label, val)
        self.cache.setCurrentIndex(max(0, self.cache.findData(s.value("cache_mode", "auto"))))
        self.cache_dir = QLineEdit(s.value("cache_dir", default_cache_root()))
        form.addRow("Picks folder name", self.pick)
        form.addRow("Rejects folder name", self.rej)
        form.addRow(self.side)
        form.addRow(self.rec)
        form.addRow(self.adv)
        form.addRow(self.zaf)
        form.addRow("New burst after a gap of", self.gap)
        form.addRow("Copy card to fast disk first", self.cache)
        form.addRow("Card cache folder", self.cache_dir)
        note = QLabel("Folder names, burst gap and cache settings apply the next time you open a folder.\n"
                      "The card cache is a temporary copy; it is deleted when you open another folder or quit.")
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
        self.s.setValue("z_to_af", self.zaf.isChecked())
        self.s.setValue("burst_gap", self.gap.value())
        self.s.setValue("cache_mode", self.cache.currentData())
        self.s.setValue("cache_dir", self.cache_dir.text().strip() or default_cache_root())
        self.accept()


def default_cache_root():
    base = QStandardPaths.writableLocation(QStandardPaths.StandardLocation.CacheLocation) or os.path.expanduser("~/.cache/imai")
    return os.path.join(base, "card-cache")


SHORTCUTS = [
    ("P", "Pick — copy to the Picks folder, go to next"),
    ("X  or  Delete", "Reject — copy to the Rejects folder, go to next"),
    ("U", "Clear the decision (removes the copy)"),
    ("Ctrl+Z", "Undo the last decision (a whole “keep best” counts as one)"),
    ("→ / Space,  ← / Backspace", "Next / previous photo"),
    ("Home / End,  N", "First / last photo,  next undecided"),
    ("B", "Burst view: every frame of this burst side by side (double-click one to open it)"),
    ("K", "Keep this frame, reject the other undecided frames of the burst"),
    ("J", "Jump to the sharpest frame of this burst"),
    ("C", "Compare. In a burst: the sharpest frame is pinned left, the burst's other frames are "
          "browsed right, and compare closes when the next burst starts. Single frame: it is pinned "
          "and you browse on as usual. C again closes and continues from the photo on the right."),
    ("Shift+C", "Pin the current frame instead"),
    ("Shift+P / Shift+X", "Pick / reject the pinned (left) frame"),
    ("Z  or  double-click", "Fit ↔ 100 % (on the focus point if recorded, else at the cursor)"),
    ("A", "Show the camera's focus point"),
    ("H", "Show blown highlights (red) and blocked shadows (blue)"),
    ("Mouse wheel, drag", "Zoom at the cursor, pan"),
    ("F,  Ctrl+1 / Ctrl+2 / Ctrl+3,  + / −", "Fit,  100 / 200 / 50 %,  zoom in / out"),
    ("L", "Lock zoom & position while moving through frames"),
    ("1 – 5,  0", "Star rating,  clear stars"),
    ("6 / 7 / 8 / 9", "Colour label red / yellow / green / blue (again to clear)"),
    ("Ctrl+F,  Ctrl+Shift+F", "Filter by ISO, lens, time, stars, label,  clear filters"),
    ("R", "Render this frame from the RAW data"),
    ("I / S / F11", "Info panel / filmstrip / full screen"),
    ("Ctrl+O,  Ctrl+Shift+O,  Ctrl+E", "Open input,  change output,  open output folder"),
]


def stars(n):
    return "★" * n + "☆" * (5 - n) if n else ""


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
        self._clip_cache = (None, None)

        self.store = PreviewStore(self)
        scr = QGuiApplication.primaryScreen()
        if scr:
            g = scr.size() * scr.devicePixelRatio()
            self.store.screen_edge = int(min(4096, max(1600, max(g.width(), g.height()))))
        self.store.imageReady.connect(self._on_image)
        self.store.infoReady.connect(self._on_info)
        self.store.histReady.connect(self._on_hist)
        self.store.sharpReady.connect(self._on_sharp)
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
            a.triggered.connect(lambda _=False: slot())
        if tip or keys:
            a.setToolTip(f"{tip or text}  ({keys[0]})" if keys else tip)
        self.addAction(a)
        if toolbar is not None:
            toolbar.addAction(a)
        return a

    def _build_actions(self):
        tb = QToolBar("Main")
        tb.setMovable(False)
        tb.setToolButtonStyle(Qt.ToolButtonStyle.ToolButtonTextOnly)
        self.addToolBar(tb)
        self.toolbar = tb
        self._act("📂 Open", ["Ctrl+O"], lambda: self.open_input(), toolbar=tb)
        self._act("📁 Output…", ["Ctrl+Shift+O"], self.change_output, toolbar=tb)
        tb.addSeparator()
        self._act("✓ Pick", ["P"], lambda: self.decide(PICK), toolbar=tb)
        self._act("✕ Reject", ["X", "Delete"], lambda: self.decide(REJECT), toolbar=tb)
        self._act("↶ Undo", ["Ctrl+Z"], self.undo, toolbar=tb)
        tb.addSeparator()
        self.burst_act = self._act("▦ Burst", ["B"], self.toggle_burst_view, checkable=True, toolbar=tb)
        self._act("Keep best", ["K"], self.keep_best, toolbar=tb, tip="Keep this frame, reject the rest of the burst")
        self._act("Sharpest", ["J"], self.jump_sharpest, toolbar=tb, tip="Jump to the sharpest frame of the burst")
        self.compare_act = self._act("◫ Compare", ["C"], self.toggle_compare, checkable=True, toolbar=tb)
        tb.addSeparator()
        self._act("Fit", ["F"], self._fit, toolbar=tb)
        self._act("100%", ["Ctrl+1"], lambda: self.view.zoom_to_percent(100), toolbar=tb)
        self.lock_act = self._act("🔒 Lock zoom", ["L"], self._set_keep_zoom, checkable=True,
                                  checked=self.view.keep_zoom, toolbar=tb)
        self.af_act = self._act("⌖ Focus point", ["A"], self._set_show_af, checkable=True,
                                checked=self.show_af, toolbar=tb)
        self.clip_act = self._act("◐ Clipping", ["H"], self._set_show_clip, checkable=True, toolbar=tb)
        tb.addSeparator()
        self.filter_box = QComboBox()
        self.filter_box.addItems(FILTERS)
        self.filter_box.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.filter_box.currentIndexChanged.connect(lambda _: self._rebuild_order())
        tb.addWidget(self.filter_box)
        self.filter_act = self._act("⛃ Filter…", ["Ctrl+F"], self.open_filters, toolbar=tb)
        spacer = QWidget()
        spacer.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Preferred)
        tb.addWidget(spacer)
        self._act("⚙", None, self.open_settings, toolbar=tb, tip="Settings")
        self._act("?", ["F1"], self.show_help, toolbar=tb, tip="Keyboard shortcuts")
        self._act("About", None, self.show_about, toolbar=tb)

        self._act("Next", ["Right", "Space"], lambda: self.go(1))
        self._act("Previous", ["Left", "Backspace"], lambda: self.go(-1))
        self._act("First", ["Home"], lambda: self.show_pos(0))
        self._act("Last", ["End"], lambda: self.show_pos(len(self.order) - 1))
        self._act("Next undecided", ["N"], self.next_undecided)
        self._act("Clear decision", ["U"], lambda: self.decide(None))
        self._act("Re-pin", ["Shift+C"], self.repin)
        self._act("Pick pinned", ["Shift+P"], lambda: self.decide_pinned(PICK))
        self._act("Reject pinned", ["Shift+X"], lambda: self.decide_pinned(REJECT))
        self._act("Toggle zoom", ["Z"], self._toggle_zoom)
        self._act("Fit", ["Ctrl+0"], self._fit)
        self._act("200%", ["Ctrl+2"], lambda: self.view.zoom_to_percent(200))
        self._act("50%", ["Ctrl+3"], lambda: self.view.zoom_to_percent(50))
        self._act("Zoom in", ["+", "=", "Ctrl++"], lambda: self.view.zoom_by(1.25))
        self._act("Zoom out", ["-", "Ctrl+-"], lambda: self.view.zoom_by(0.8))
        for n in range(6):
            self._act(f"Rate {n}", [str(n)], lambda n=n: self.rate(n))
        for key, name in LABELS.items():
            self._act(f"Label {name}", [str(key)], lambda name=name: self.label(name))
        self._act("Clear filters", ["Ctrl+Shift+F"], self.clear_filters)
        self._act("RAW render", ["R"], self.render_raw)
        self._act("Info panel", ["I"], lambda: self._toggle(self.panel, "show_info"))
        self._act("Filmstrip", ["S"], lambda: self._toggle(self.strip, "show_strip"))
        self._act("Full screen", ["F11"], self._toggle_fullscreen)
        self._act("Leave", ["Escape"], self._escape)
        self._act("Open output folder", ["Ctrl+E"], self.open_output_folder)

    def _build_status(self):
        sb = self.statusBar()
        self.st_pos = QLabel("")
        self.st_counts = QLabel("")
        self.st_copy = QLabel("")
        self.st_bg = QLabel("")
        self.st_bg.setStyleSheet("color:#8a96a3;")
        self.st_out = QLabel("")
        self.st_out.setStyleSheet("color:#8a96a3;")
        sb.addWidget(self.st_pos)
        sb.addWidget(self.st_counts)
        sb.addWidget(self.st_copy)
        sb.addWidget(self.st_bg)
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
        self._stop_background()
        self.input_dir = folder
        self.s.setValue("last_input", folder)
        self.files, self.sidecars = files, sidecars
        self.store.cancel_pending()
        self.store.cancel_pending(thumbs=True)
        self._raw_for = None
        self.pinned = None
        self.compare_act.setChecked(False)
        self.meta_all, self.bursts, self.burst_index, self.quick = {}, {}, {}, {}
        self._clip_cache = (None, None)
        self._update_filter_label()
        self._start_background(folder, files)
        self.filter_box.blockSignals(True)
        self.filter_box.setCurrentIndex(0)
        self.filter_box.blockSignals(False)
        self._rebuild_order(keep=False)
        self.setWindowTitle(f"{__app_name__} — {folder}")
        first = next((i for i, p in enumerate(self.order) if self._state(p) is None), 0)
        self.show_pos(first)

    def _start_background(self, folder, files):
        self.scanner = MetaScanner(files, self)
        self.scanner.batch.connect(self._on_meta_batch)
        self.scanner.progress.connect(self._on_scan_progress)
        self.scanner.start()
        mode = self.s.value("cache_mode", "auto")
        if mode == "always" or (mode == "auto" and is_removable(folder)):
            root = self.s.value("cache_dir", default_cache_root())
            need = sum(os.path.getsize(p) for p in files if os.path.exists(p))
            try:
                os.makedirs(root, exist_ok=True)
                free = shutil.disk_usage(root).free
            except OSError:
                free = 0
            if free < need + (2 << 30):
                self.statusBar().showMessage("Not enough free space for the card cache - reading from the card.", 8000)
            else:
                import hashlib
                tag = hashlib.sha1(folder.encode("utf-8", "replace")).hexdigest()[:12]
                cdir = os.path.join(root, tag)
                if is_within(cdir, folder):
                    return
                self.cache = CardCache(files, folder, cdir, self)
                self.cache.progress.connect(self._on_cache_progress)
                self.cache.start()
                self.store.resolver = self.cache.resolve

    def _stop_background(self):
        if self.scanner:
            self.scanner.stop()
            self.scanner.wait(3000)
            self.scanner = None
        if self.cache:
            self.store.resolver = lambda p: p
            self.cache.stop()
            self.cache.wait(15000)
            self.cache.cleanup(self.s.value("cache_dir", default_cache_root()))
            self.cache = None
        self.st_bg.setText("")

    def _src(self, path):
        return self.cache.resolve(path) if self.cache else path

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
            self._refresh_entries(self.order)
            self._refresh_current_ui()

    def open_output_folder(self):
        if self.session:
            QDesktopServices.openUrl(QUrl.fromLocalFile(self.session.output_dir))

    # ------------------------------------------------------------------ metadata, bursts, filters
    def _on_meta_batch(self, batch):
        self.meta_all.update(batch)
        self._burst_timer.start()

    def _on_scan_progress(self, i, n):
        self._scan_text = "" if i >= n else f"reading details {i}/{n}"
        self._update_bg_status()
        if i >= n:
            self._regroup()
            if self.quick:
                self._rebuild_order()

    def _on_cache_progress(self, i, n):
        self._cache_text = "card cached ✓" if i >= n else f"caching card {i}/{n}"
        self._update_bg_status()

    def _update_bg_status(self):
        parts = [t for t in (getattr(self, "_scan_text", ""), getattr(self, "_cache_text", "") if self.cache else "") if t]
        self.st_bg.setText("   ·   ".join(parts))

    def _regroup(self):
        gap = float(self.s.value("burst_gap", 1.0))
        groups = group_bursts(self.files, self.meta_all, gap)
        self.bursts, self.burst_index = {}, {}
        n = 0
        for g in groups:
            if len(g) > 1:
                n += 1
            for p in g:
                self.bursts[p] = g
                self.burst_index[p] = n if len(g) > 1 else 0
        self._refresh_entries(self.order)
        if self.cur:
            self._refresh_current_ui()
            if self.burst_mode:
                self._show_grid()

    def _burst(self, path):
        return self.bursts.get(path, [path]) if path else []

    def _meta(self, path):
        return self.store.meta.get(path) or self.meta_all.get(path)

    def _passes(self, path):
        q = self.quick
        if not q:
            return True
        rel = self._rel(path)
        if q.get("min_rating") and self.session and self.session.ratings.get(rel, 0) < q["min_rating"]:
            return False
        if q.get("label") and self.session and self.session.labels.get(rel) != q["label"]:
            return False
        m = self.meta_all.get(path)
        if m is None:
            return True
        iso = m.get("iso") or 0
        if q.get("iso_min") and iso < q["iso_min"]:
            return False
        if q.get("iso_max") and iso > q["iso_max"]:
            return False
        if q.get("lens") and lens_name(m) != q["lens"]:
            return False
        if q.get("t_from"):
            t = capture_ts(m)
            if t is None or not (q["t_from"] <= t <= q["t_to"] + 0.999):
                return False
        return True

    def open_filters(self):
        if not self.files:
            return
        lenses = {lens_name(m) for m in self.meta_all.values() if lens_name(m)}
        times = [t for t in (capture_ts(m) for m in self.meta_all.values()) if t]
        dlg = FilterDialog(self.quick, lenses, min(times) if times else None, max(times) if times else None, self)
        if dlg.exec():
            self.quick = dlg.result_filters()
            self._update_filter_label()
            self._rebuild_order()

    def clear_filters(self):
        self.quick = {}
        self._update_filter_label()
        self._rebuild_order()

    def _update_filter_label(self):
        self.filter_act.setText(f"⛃ Filter ({len(self.quick)})" if self.quick else "⛃ Filter…")

    def _rebuild_order(self, keep=True):
        cur = self.cur if keep else None
        f = FILTERS[self.filter_box.currentIndex()]
        want = {"Undecided": None, "Picks": PICK, "Rejects": REJECT}
        base = self.files if f == "All photos" else [p for p in self.files if self._state(p) == want[f]]
        self.order = [p for p in base if self._passes(p)]
        self.strip.populate(self.order)
        self._refresh_entries(self.order)
        for p in self.order:
            th = self.store.get(p, THUMB)
            if th:
                self.strip.set_thumb(p, th[0])
        if not self.order:
            self.pos = -1
            self._shown = (None, None)
            self.view.clear("No photos match the current filters.")
            self.panel.set_rows([])
            self._update_status()
            return
        if keep:
            self.pos = -1
            self.show_pos(self.order.index(cur) if cur in self.order else 0)

    # ------------------------------------------------------------------ text for filmstrip / grid / panel
    def _rel_sharp(self, path):
        """(percent of burst's best, is_best) or (None, False)."""
        s = self.store.sharp.get(path)
        if s is None:
            return None, False
        g = self._burst(path)
        scores = [self.store.sharp.get(p) for p in g]
        known = [x for x in scores if x is not None]
        best = max(known) if known else 0
        if best <= 0:
            return None, False
        return round(100 * s / best), (len(g) > 1 and s >= best and len(known) == len(g))

    def _entry(self, path):
        st = self._state(path)
        rel = self._rel(path) if self.session else ""
        r = self.session.ratings.get(rel, 0) if self.session else 0
        lab = self.session.labels.get(rel) if self.session else None
        name = os.path.basename(path)
        mark = {PICK: "✓ ", REJECT: "✕ "}.get(st, "")
        pct, best = self._rel_sharp(path)
        line2 = " ".join(x for x in (("★" * r) if r else "", f"◉{pct}" + ("★" if best else "") if pct is not None and len(self._burst(path)) > 1 else "",
                                      "●" if lab else "") if x)
        color = {PICK: GREEN, REJECT: RED}.get(st) or (LABEL_COLORS.get(lab) if lab else "#aab4be")
        return mark + name + ("\n" + line2 if line2 else ""), color

    def _refresh_entries(self, paths):
        for p in paths:
            text, color = self._entry(p)
            b = self.burst_index.get(p, 0)
            tint = ("#1c2630" if b % 2 else "#251f18") if b else None
            self.strip.set_entry(p, text, color, tint)
            if self.burst_mode:
                self.grid.set_entry(p, text, color)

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
            self.panel.counts.setText(txt.replace("   ·   ", "\n").replace("   (of", "\nTotal").rstrip(")"))

    def _on_copy_queue(self, n):
        self.st_copy.setText(f"   copying {n}…" if n else "   ✓ all copies written")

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
        if self.show_clip and view is self.view:
            if self._clip_cache[0] != path:
                src = self.store.get(path, SCREEN) or self.store.get(path, FULL)
                ov = None
                if src:
                    img = src[0]
                    if max(img.width(), img.height()) > self.store.screen_edge:
                        img = img.scaled(self.store.screen_edge, self.store.screen_edge,
                                         Qt.AspectRatioMode.KeepAspectRatio)
                    ov = clipping_overlay(img)
                self._clip_cache = (path, ov) if ov is not None else (None, None)
            view.set_clip(self._clip_cache[1])
        else:
            view.set_clip(None)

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

    def _on_info(self, path):
        if path == self.cur:
            self._update_info(path)
            if self._shown[0] == path and self._shown[1] is not None:
                _img, w, h = self.store.get(path, self._shown[1]) or (None, 0, 0)
                if w:
                    self._apply_overlays(self.view, path, w, h)

    def _on_hist(self, path):
        if path == self.cur:
            self.panel.hist.set_data(self.store.hist.get(path))

    def _on_sharp(self, path):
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

    # ------------------------------------------------------------------ decisions, ratings
    def decide(self, state, advance=True):
        path = self.cur
        if not path or not self.session:
            return
        self.session.set_state(self._rel(path), self._src(path), self.sidecars.get(path, ()), state)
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

    # ------------------------------------------------------------------ burst view & compare
    def toggle_burst_view(self, on):
        if on and not self.cur:
            self.burst_act.setChecked(False)
            return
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
        self.view.fit()
        if self.pinned:
            self.view2.fit()

    def _toggle_zoom(self):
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
        elif self.pinned:
            self.compare_act.setChecked(False)

    def open_settings(self):
        SettingsDialog(self.s, self).exec()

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
                          f"<p>Created by {__author__}. Built with AI assistance.</p>"
                          "<p>Uses Qt / PySide6 (LGPL v3), LibRaw via rawpy (LGPL v2.1 / CDDL), NumPy (BSD), "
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
        self._stop_background()
        self.store.shutdown()
        super().closeEvent(e)
