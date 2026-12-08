"""Imai main window: big viewer (or burst grid / compare), info panel on the right, filmstrip below."""
from __future__ import annotations

import os
import re
import shutil

from PySide6.QtCore import QEvent, QPointF, QRect, QSettings, QStandardPaths, Qt, QTimer, QUrl
from PySide6.QtGui import QAction, QDesktopServices, QGuiApplication, QKeySequence
from PySide6.QtWidgets import (QCheckBox, QComboBox, QDialog, QDialogButtonBox, QDoubleSpinBox,
                               QFileDialog, QFormLayout, QHBoxLayout, QLabel, QLineEdit, QMainWindow,
                               QMessageBox, QProgressDialog, QPushButton, QSizePolicy, QSpinBox,
                               QSplitter, QStackedWidget, QTabWidget, QTextBrowser, QToolBar,
                               QVBoxLayout, QWidget)

from . import __app_name__, __author__, __tagline__, __version__
from .analysis import AVAILABLE as _ANALYSIS_OK
from .analysis import clipping_overlay, peaking_overlay
from .assist import BLURRY, KEEPER, first_pass, last_pass
from .background import CardCache, MetaScanner, group_bursts, is_removable
from .importer import TOKENS_HELP, ImportWorker
from .loader import ANALYZE, FULL, RAW, RAWSTATS, SCREEN, THUMB, PreviewStore, apply_orientation
from .rawfile import (RAW_EXTENSIONS, SIDECAR_EXTENSIONS, af_rect, capture_ts, describe, lens_name,
                      rawpy_available)
from .session import PICK, REJECT, Session, is_within
from .survey import SurveyView
from .viewer import ImageView
from .widgets import GREEN, RED, BurstGrid, FilterDialog, Filmstrip, InfoPanel
from .xmp import LABEL_COLORS, LABELS

FILTERS = ["All photos", "Undecided", "Picks", "Rejects", "Suggested keepers ◆", "Likely soft ≈", "Last-pass flags ⚑"]
PEAK_COLORS = {"green": (60, 255, 90), "red": (255, 60, 60), "yellow": (255, 230, 40), "cyan": (40, 220, 255)}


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


def _chk(text, val, tip=None):
    c = QCheckBox(text)
    c.setChecked(bool(val))
    if tip:
        c.setToolTip(tip)
    return c


def _combo(items, current):
    c = QComboBox()
    for label, val in items:
        c.addItem(label, val)
    c.setCurrentIndex(max(0, c.findData(current)))
    return c


class SettingsDialog(QDialog):
    """Every optional feature can be switched on or off here."""

    def __init__(self, s: QSettings, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Settings")
        self.setMinimumWidth(620)
        self.s = s
        v = lambda k, d, t=None: s.value(k, d, type=t) if t else s.value(k, d)    # noqa: E731
        tabs = QTabWidget()

        # --- General
        g = QWidget()
        f = QFormLayout(g)
        self.pick = QLineEdit(v("pick_name", "Picks"))
        self.rej = QLineEdit(v("reject_name", "Rejects"))
        self.side = _chk("Also copy .xmp sidecar files", v("sidecars", True, bool))
        self.rec = _chk("Include subfolders when opening a folder (e.g. a card's DCIM)", v("recursive", False, bool))
        self.adv = _chk("Auto-advance to the next photo after Pick / Reject", v("auto_advance", True, bool))
        self.gap = QDoubleSpinBox()
        self.gap.setRange(0.1, 10.0)
        self.gap.setSingleStep(0.1)
        self.gap.setSuffix(" s")
        self.gap.setValue(float(v("burst_gap", 1.0)))
        self.cache = _combo([("Automatic — only for memory cards / removable drives", "auto"),
                             ("Always", "always"), ("Off", "off")], v("cache_mode", "auto"))
        self.cache_dir = QLineEdit(v("cache_dir", default_cache_root()))
        f.addRow("Picks folder name", self.pick)
        f.addRow("Rejects folder name", self.rej)
        f.addRow(self.side)
        f.addRow(self.rec)
        f.addRow(self.adv)
        f.addRow("New burst after a gap of", self.gap)
        f.addRow("Copy card to fast disk first", self.cache)
        f.addRow("Card cache folder", self.cache_dir)
        tabs.addTab(g, "General")

        # --- Viewing aids
        va = QWidget()
        f = QFormLayout(va)
        self.zaf = _chk("Z zooms to the camera's focus point when it is recorded", v("z_to_af", True, bool))
        self.closeup = _chk("Show the close-up panel (subject at 100 % beside the photo)  — key /",
                            v("show_closeup", True, bool))
        self.closeup_zoom = _combo([("100 %", 100), ("200 %", 200), ("50 %", 50)], int(v("closeup_zoom", 100)))
        self.peek = _chk("Hold Space to peek at 100 % (then Space no longer means “next photo”)",
                         v("space_peek", False, bool))
        self.peak_on = _chk("Enable focus peaking  — key E", v("peaking_enabled", True, bool))
        self.peak_level = _combo([("Low (only the crispest edges)", "low"), ("Medium", "medium"),
                                  ("High (more edges)", "high")], v("peak_level", "medium"))
        self.peak_color = _combo([("Green", "green"), ("Red", "red"), ("Yellow", "yellow"), ("Cyan", "cyan")],
                                 v("peak_color", "green"))
        self.hist_src = _combo([("RAW sensor data (accurate; computed in the background)", "raw"),
                                ("Embedded JPEG preview (instant)", "jpeg")], v("hist_source", "raw"))
        self.survey_on = _chk("Enable survey view  — key V", v("survey_enabled", True, bool))
        self.survey_n = _combo([("2 frames", 2), ("3 frames", 3), ("4 frames", 4)], int(v("survey_count", 3)))
        f.addRow(self.zaf)
        f.addRow(self.closeup)
        f.addRow("Close-up magnification", self.closeup_zoom)
        f.addRow(self.peek)
        f.addRow(self.peak_on)
        f.addRow("Peaking sensitivity", self.peak_level)
        f.addRow("Peaking colour", self.peak_color)
        f.addRow("Histogram and clipping (H) from", self.hist_src)
        f.addRow(self.survey_on)
        f.addRow("Survey shows", self.survey_n)
        tabs.addTab(va, "Viewing aids")

        # --- Assist
        asw = QWidget()
        f = QFormLayout(asw)
        self.first = _combo([("Off", "off"), ("Show suggestions (keeper ◆ / soft ≈) only", "suggest"),
                             ("Auto-cull: offer to reject the soft frames and move them to the end of the filmstrip", "ask")],
                            v("first_pass", "suggest"))
        self.last = _combo([("Off", "off"), ("Run when I reach the end of the folder", "end"),
                            ("Run at the end and move its flagged picks to the end of the filmstrip (auto-cull)", "auto"),
                            ("Only when I ask (Ctrl+L)", "manual")], v("last_pass", "end"))
        self.ratio = QSpinBox()
        self.ratio.setRange(20, 95)
        self.ratio.setSuffix(" % of the burst's sharpest frame")
        self.ratio.setValue(int(float(v("blur_ratio", 0.6)) * 100))
        self.pick_keepers = _chk("When applying suggestions, also pick the suggested keepers",
                                 v("apply_picks_keepers", False, bool))
        f.addRow("Automatic first pass", self.first)
        f.addRow("Automatic last pass", self.last)
        f.addRow("Call a frame soft below", self.ratio)
        f.addRow(self.pick_keepers)
        note = QLabel("Both passes only suggest. Nothing is copied or rejected until you confirm, and one "
                      "Ctrl+Z undoes an applied suggestion set.")
        note.setWordWrap(True)
        note.setStyleSheet("color:#8a96a3;")
        f.addRow(note)
        tabs.addTab(asw, "Assist")

        lay = QVBoxLayout(self)
        lay.addWidget(tabs)
        info = QLabel("Folder names, burst gap and cache settings apply the next time you open a folder.")
        info.setStyleSheet("color:#8a96a3;")
        lay.addWidget(info)
        bb = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        bb.accepted.connect(self._ok)
        bb.rejected.connect(self.reject)
        lay.addWidget(bb)

    def _ok(self):
        clean = lambda t, d: re.sub(r'[<>:"/\\|?*]', "", t).strip() or d     # noqa: E731
        s = self.s
        s.setValue("pick_name", clean(self.pick.text(), "Picks"))
        s.setValue("reject_name", clean(self.rej.text(), "Rejects"))
        s.setValue("sidecars", self.side.isChecked())
        s.setValue("recursive", self.rec.isChecked())
        s.setValue("auto_advance", self.adv.isChecked())
        s.setValue("burst_gap", self.gap.value())
        s.setValue("cache_mode", self.cache.currentData())
        s.setValue("cache_dir", self.cache_dir.text().strip() or default_cache_root())
        s.setValue("z_to_af", self.zaf.isChecked())
        s.setValue("show_closeup", self.closeup.isChecked())
        s.setValue("closeup_zoom", self.closeup_zoom.currentData())
        s.setValue("space_peek", self.peek.isChecked())
        s.setValue("peaking_enabled", self.peak_on.isChecked())
        s.setValue("peak_level", self.peak_level.currentData())
        s.setValue("peak_color", self.peak_color.currentData())
        s.setValue("hist_source", self.hist_src.currentData())
        s.setValue("survey_enabled", self.survey_on.isChecked())
        s.setValue("survey_count", self.survey_n.currentData())
        s.setValue("first_pass", self.first.currentData())
        s.setValue("last_pass", self.last.currentData())
        s.setValue("blur_ratio", self.ratio.value() / 100)
        s.setValue("apply_picks_keepers", self.pick_keepers.isChecked())
        self.accept()


class ImportDialog(QDialog):
    """Copy a card to a working folder and a backup folder at the same time."""

    def __init__(self, s: QSettings, parent=None):
        super().__init__(parent)
        self.setWindowTitle("Import memory card")
        self.setMinimumWidth(640)
        self.s = s
        f = QFormLayout(self)
        self.src = self._path_row(f, "Card / source folder", s.value("import_src", ""))
        self.dest = self._path_row(f, "Copy to (working folder)", s.value("import_dest", ""))
        self.use_backup = _chk("Also copy to a backup folder (e.g. another drive)", s.value("import_use_backup", True, type=bool))
        f.addRow(self.use_backup)
        self.backup = self._path_row(f, "Backup folder", s.value("import_backup", ""))
        self.template = QLineEdit(s.value("import_template", "{date}_{name}"))
        f.addRow("Rename files to", self.template)
        hint = QLabel(TOKENS_HELP)
        hint.setWordWrap(True)
        hint.setStyleSheet("color:#8a96a3;font-size:11px;")
        f.addRow("", hint)
        self.dated = _chk("Put files in date folders (2026-12-08)", s.value("import_dated", True, type=bool))
        self.all = _chk("Also copy JPEG / HEIF / video files", s.value("import_all", False, type=bool))
        self.verify = _chk("Verify every copy with a checksum (slower, safest)", s.value("import_verify", False, type=bool))
        self.cull = _chk("Start culling the imported photos when done", s.value("import_cull", True, type=bool))
        for c in (self.dated, self.all, self.verify, self.cull):
            f.addRow(c)
        note = QLabel("The card is only read — nothing on it is changed or deleted. Files already imported "
                      "(same size and date) are skipped, so you can import a card again safely.")
        note.setWordWrap(True)
        note.setStyleSheet("color:#8a96a3;")
        f.addRow(note)
        bb = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        bb.button(QDialogButtonBox.StandardButton.Ok).setText("Import")
        bb.accepted.connect(self._ok)
        bb.rejected.connect(self.reject)
        f.addRow(bb)

    def _path_row(self, form, label, value):
        row = QHBoxLayout()
        e = QLineEdit(value)
        b = QPushButton("Browse…")
        b.clicked.connect(lambda: e.setText(os.path.normpath(
            QFileDialog.getExistingDirectory(self, label, e.text()) or e.text())))
        row.addWidget(e, 1)
        row.addWidget(b)
        form.addRow(label, row)
        return e

    def _ok(self):
        src, dest, bak = self.src.text().strip(), self.dest.text().strip(), self.backup.text().strip()
        if not os.path.isdir(src):
            QMessageBox.warning(self, "Import", "Choose the card or source folder.")
            return
        if not dest:
            QMessageBox.warning(self, "Import", "Choose where to copy the photos.")
            return
        for d in [dest] + ([bak] if self.use_backup.isChecked() else []):
            if is_within(d, src):
                QMessageBox.warning(self, "Import", "Destinations can't be on/inside the card folder.")
                return
        if self.use_backup.isChecked() and (not bak or is_within(bak, dest) or is_within(dest, bak)):
            QMessageBox.warning(self, "Import", "Choose a separate backup folder (ideally on another drive).")
            return
        s = self.s
        s.setValue("import_src", src)
        s.setValue("import_dest", dest)
        s.setValue("import_backup", bak)
        s.setValue("import_use_backup", self.use_backup.isChecked())
        s.setValue("import_template", self.template.text().strip() or "{name}")
        s.setValue("import_dated", self.dated.isChecked())
        s.setValue("import_all", self.all.isChecked())
        s.setValue("import_verify", self.verify.isChecked())
        s.setValue("import_cull", self.cull.isChecked())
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
    ("V", "Survey: 2–4 frames side by side at the same zoom (Z zooms each to its own focus point)"),
    ("Z  or  double-click", "Fit ↔ 100 % (on the focus point if recorded, else at the cursor)"),
    ("Hold Space", "Peek at 100 % while held (turn on in Settings → Viewing aids)"),
    ("E", "Focus peaking: colour the in-focus edges"),
    ("/", "Close-up panel: the subject at 100 % beside the photo"),
    ("A", "Show the camera's focus point"),
    ("H", "Show blown highlights (red) and blocked shadows (blue)"),
    ("Mouse wheel, drag", "Zoom at the cursor, pan"),
    ("F,  Ctrl+1 / Ctrl+2 / Ctrl+3,  + / −", "Fit,  100 / 200 / 50 %,  zoom in / out"),
    ("L", "Lock zoom & position while moving through frames"),
    ("1 – 5,  0", "Star rating,  clear stars"),
    ("6 / 7 / 8 / 9", "Colour label red / yellow / green / blue (again to clear)"),
    ("Ctrl+F,  Ctrl+Shift+F", "Filter by ISO, lens, time, stars, label,  clear filters"),
    ("Ctrl+Shift+A", "Apply first-pass suggestions (reject the soft frames; one Ctrl+Z undoes)"),
    ("Ctrl+L", "Last pass: check your picks (softer duplicates, soft picks, blown highlights, undecided)"),
    ("Ctrl+I", "Import a memory card to a working folder + backup folder, renaming on the way"),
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
        self.show_peak = False
        self._clip_cache = (None, None)
        self._peak_cache = {}
        self.survey_mode = False
        self._survey_start = 0
        self.groups: list = []
        self.suggest: dict = {}          # first pass: path -> keeper / blurry
        self.flags: dict = {}            # last pass: path -> [issues]
        self.tail: dict = {}             # moved to the end of the filmstrip: path -> "first" | "last"
        self._suggest_done = False
        self._analysing = False
        self._suggest_after_scan = None
        self._assist_text = ""
        self._peek_state = None
        self.importer = None

        self.store = PreviewStore(self)
        scr = QGuiApplication.primaryScreen()
        if scr:
            g = scr.size() * scr.devicePixelRatio()
            self.store.screen_edge = int(min(4096, max(1600, max(g.width(), g.height()))))
        self.store.imageReady.connect(self._on_image)
        self.store.infoReady.connect(self._on_info)
        self.store.histReady.connect(self._on_hist)
        self.store.sharpReady.connect(self._on_sharp)
        self.store.rawStatsReady.connect(self._on_rawstats)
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
        self.survey = SurveyView()
        self.survey.activated.connect(self._survey_clicked)
        self.survey.zoomed.connect(self._survey_zoomed)
        self.stack.addWidget(self.survey)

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
        self._apply_settings()
        from PySide6.QtWidgets import QApplication
        QApplication.instance().installEventFilter(self)

        geo = self.s.value("geometry")
        if geo:
            self.restoreGeometry(geo)
        else:
            self.resize(1500, 950)
        self.view.show_message("Open a folder of RAW files  (Ctrl+O)\nor drop a folder onto this window")
        if initial_folder and os.path.isdir(initial_folder):
            QTimer.singleShot(0, lambda: self.open_input(initial_folder))

    # ------------------------------------------------------------------ UI build
    def _act(self, text, keys, slot, checkable=False, checked=False, toolbar=None, tip=None, menu=None):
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
        if menu is not None:
            menu.addAction(a)
        return a

    def _build_actions(self):
        mb = self.menuBar()
        m_file, m_cull, m_view, m_help = (mb.addMenu("&File"), mb.addMenu("&Cull"),
                                          mb.addMenu("&View"), mb.addMenu("&Help"))
        tb = QToolBar("Main")
        tb.setMovable(False)
        tb.setToolButtonStyle(Qt.ToolButtonStyle.ToolButtonTextOnly)
        self.addToolBar(tb)
        self.toolbar = tb
        A = self._act
        A("📂 Open", ["Ctrl+O"], lambda: self.open_input(), toolbar=tb, menu=m_file)
        A("⤓ Import", ["Ctrl+I"], self.import_card, toolbar=tb, menu=m_file,
          tip="Copy a memory card to a working folder and a backup folder")
        A("📁 Output…", ["Ctrl+Shift+O"], self.change_output, menu=m_file)
        A("Open output folder", ["Ctrl+E"], self.open_output_folder, menu=m_file)
        m_file.addSeparator()
        A("Settings…", ["Ctrl+,"], self.open_settings, menu=m_file)
        A("Quit", ["Ctrl+Q"], self.close, menu=m_file)
        tb.addSeparator()
        A("✓ Pick", ["P"], lambda: self.decide(PICK), toolbar=tb, menu=m_cull)
        A("✕ Reject", ["X", "Delete"], lambda: self.decide(REJECT), toolbar=tb, menu=m_cull)
        A("Clear decision", ["U"], lambda: self.decide(None), menu=m_cull)
        A("↶ Undo", ["Ctrl+Z"], self.undo, toolbar=tb, menu=m_cull)
        m_cull.addSeparator()
        A("Keep best", ["K"], self.keep_best, menu=m_cull, tip="Keep this frame, reject the rest of the burst")
        A("Sharpest", ["J"], self.jump_sharpest, menu=m_cull, tip="Jump to the sharpest frame of the burst")
        A("Pick pinned frame", ["Shift+P"], lambda: self.decide_pinned(PICK), menu=m_cull)
        A("Reject pinned frame", ["Shift+X"], lambda: self.decide_pinned(REJECT), menu=m_cull)
        m_cull.addSeparator()
        self.apply_act = A("✨ Apply first-pass suggestions…", ["Ctrl+Shift+A"], self.apply_suggestions, menu=m_cull)
        self.lastpass_act = A("⚑ Check my culling (last pass)", ["Ctrl+L"], self.run_last_pass, menu=m_cull)
        m_cull.addSeparator()
        for n in range(6):
            A(f"Rate {n} ★" if n else "Clear stars", [str(n)], lambda n=n: self.rate(n), menu=m_cull)
        for key, name in LABELS.items():
            A(f"Label {name}", [str(key)], lambda name=name: self.label(name), menu=m_cull)
        tb.addSeparator()
        self.burst_act = A("▦ Burst", ["B"], self.toggle_burst_view, checkable=True, toolbar=tb, menu=m_view)
        self.compare_act = A("◫ Compare", ["C"], self.toggle_compare, checkable=True, toolbar=tb, menu=m_view)
        A("Pin current frame", ["Shift+C"], self.repin, menu=m_view)
        self.survey_act = A("⊞ Survey", ["V"], self.toggle_survey, checkable=True, toolbar=tb, menu=m_view,
                            tip="Several frames side by side at the same zoom")
        m_view.addSeparator()
        A("Fit", ["F", "Ctrl+0"], self._fit, toolbar=tb, menu=m_view)
        A("100%", ["Ctrl+1"], lambda: self._zoom_pct(100), toolbar=tb, menu=m_view)
        A("200%", ["Ctrl+2"], lambda: self._zoom_pct(200), menu=m_view)
        A("50%", ["Ctrl+3"], lambda: self._zoom_pct(50), menu=m_view)
        A("Toggle zoom (focus point)", ["Z"], self._toggle_zoom, menu=m_view)
        A("Zoom in", ["+", "=", "Ctrl++"], lambda: self.view.zoom_by(1.25), menu=m_view)
        A("Zoom out", ["-", "Ctrl+-"], lambda: self.view.zoom_by(0.8), menu=m_view)
        self.lock_act = A("🔒 Lock", ["L"], self._set_keep_zoom, checkable=True,
                          checked=self.view.keep_zoom, toolbar=tb, menu=m_view)
        m_view.addSeparator()
        self.af_act = A("⌖ AF point", ["A"], self._set_show_af, checkable=True,
                        checked=self.show_af, toolbar=tb, menu=m_view)
        self.peak_act = A("✳ Peaking", ["E"], self._set_show_peak, checkable=True, toolbar=tb, menu=m_view,
                          tip="Focus peaking: colour the in-focus edges")
        self.clip_act = A("◐ Clipping", ["H"], self._set_show_clip, checkable=True, toolbar=tb, menu=m_view)
        self.closeup_act = A("Close-up panel", ["/"], self._set_closeup, checkable=True,
                             checked=self.s.value("show_closeup", True, type=bool), menu=m_view)
        A("Render from RAW", ["R"], self.render_raw, menu=m_view)
        m_view.addSeparator()
        A("Info panel", ["I"], lambda: self._toggle(self.panel, "show_info"), menu=m_view)
        A("Filmstrip", ["S"], lambda: self._toggle(self.strip, "show_strip"), menu=m_view)
        A("Full screen", ["F11"], self._toggle_fullscreen, menu=m_view)
        tb.addSeparator()
        self.filter_box = QComboBox()
        self.filter_box.addItems(FILTERS)
        self.filter_box.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.filter_box.setSizeAdjustPolicy(QComboBox.SizeAdjustPolicy.AdjustToMinimumContentsLengthWithIcon)
        self.filter_box.setMinimumContentsLength(11)
        self.filter_box.view().setMinimumWidth(230)        # the list itself is wide enough for every entry
        self.filter_box.setFixedHeight(24)
        self.filter_box.setToolTip("Show: all photos, undecided, picks, rejects, or assist suggestions")
        self.filter_box.currentIndexChanged.connect(lambda _: self._rebuild_order())
        tb.addWidget(self.filter_box)
        self.filter_act = A("⛃ Filters", ["Ctrl+F"], self.open_filters, toolbar=tb, menu=m_view)
        A("Clear filters", ["Ctrl+Shift+F"], self.clear_filters, menu=m_view)
        spacer = QWidget()
        spacer.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Preferred)
        tb.addWidget(spacer)
        A("⚙", None, self.open_settings, toolbar=tb, tip="Settings")
        A("Keyboard shortcuts", ["F1"], self.show_help, menu=m_help)
        A("About Imai", None, self.show_about, menu=m_help)

        self.next_act = A("Next", ["Right", "Space"], lambda: self.go(1))
        A("Previous", ["Left", "Backspace"], lambda: self.go(-1))
        A("First", ["Home"], lambda: self.show_pos(0))
        A("Last", ["End"], lambda: self.show_pos(len(self.order) - 1))
        A("Next undecided", ["N"], self.next_undecided)
        A("Leave", ["Escape"], self._escape)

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
    def open_input(self, folder=None, recursive=None):
        if folder is None:
            folder = QFileDialog.getExistingDirectory(self, "Open a folder of RAW files",
                                                      self.s.value("last_input", os.path.expanduser("~")))
            if not folder:
                return
        folder = os.path.normpath(folder)
        if recursive is None:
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
        self.groups, self.suggest, self.flags, self._suggest_done = [], {}, {}, False
        self.tail = {}
        self._peak_cache = {}
        if self.survey_mode:
            self.survey_act.setChecked(False)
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
        if self.s.value("first_pass", "suggest") != "off":
            self._analyse_folder()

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
            if self._suggest_after_scan is not None and not self._analysing \
                    and all(p in self.store.sharp or p in self.store.errors for p in self.files):
                ask = self._suggest_after_scan
                self._suggest_after_scan = None
                QTimer.singleShot(0, lambda: self._compute_suggestions(ask=ask))

    def _on_cache_progress(self, i, n):
        self._cache_text = "card cached ✓" if i >= n else f"caching card {i}/{n}"
        self._update_bg_status()

    def _update_bg_status(self):
        parts = [t for t in (getattr(self, "_scan_text", ""), getattr(self, "_cache_text", "") if self.cache else "",
                             self._assist_text) if t]
        self.st_bg.setText("   ·   ".join(parts))

    def _regroup(self):
        gap = float(self.s.value("burst_gap", 1.0))
        groups = group_bursts(self.files, self.meta_all, gap)
        self.bursts, self.burst_index = {}, {}
        self.groups = groups
        n = 0
        for g in groups:
            if len(g) > 1:
                n += 1
            for p in g:
                self.bursts[p] = g
                self.burst_index[p] = n if len(g) > 1 else 0
        if self._suggest_done:
            self._compute_suggestions(ask=False)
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
        self.filter_act.setText(f"⛃ Filters ({len(self.quick)})" if self.quick else "⛃ Filters")

    def _rebuild_order(self, keep=True):
        cur = self.cur if keep else None
        f = FILTERS[self.filter_box.currentIndex()]
        want = {"Undecided": None, "Picks": PICK, "Rejects": REJECT}
        if f.startswith("Suggested keepers"):
            base = [p for p in self.files if self.suggest.get(p) == KEEPER]
        elif f.startswith("Likely soft"):
            base = [p for p in self.files if self.suggest.get(p) == BLURRY]
        elif f.startswith("Last-pass"):
            base = [p for p in self.files if p in self.flags]
        elif f == "All photos":
            base = self.files
        else:
            base = [p for p in self.files if self._state(p) == want[f]]
        order = [p for p in base if self._passes(p)]
        if self.tail:
            inset = set(order)
            order = [p for p in order if p not in self.tail] + [p for p in self.tail if p in inset]
        self.order = order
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
        sug = {KEEPER: "◆", BLURRY: "≈soft"}.get(self.suggest.get(path), "")
        line2 = " ".join(x for x in (("★" * r) if r else "", f"◉{pct}" + ("★" if best else "") if pct is not None and len(self._burst(path)) > 1 else "",
                                      sug, "⚑" if path in self.flags else "", "●" if lab else "") if x)
        color = {PICK: GREEN, REJECT: RED}.get(st) or (LABEL_COLORS.get(lab) if lab else "#aab4be")
        moved = {"first": "⤓", "last": "⤓⚑"}.get(self.tail.get(path), "")
        if moved:
            line2 = (moved + " " + line2).strip()
        return mark + name + ("\n" + line2 if line2 else ""), color

    def _border(self, path):
        st = self._state(path)
        if self.tail.get(path) == "last" and st == PICK:
            return "culled"              # flagged by the last pass: still picked until you decide
        return {PICK: "pick", REJECT: "reject"}.get(st)

    def _refresh_entries(self, paths):
        for p in paths:
            text, color = self._entry(p)
            b = self.burst_index.get(p, 0)
            tint = ("#1c2630" if b % 2 else "#251f18") if b else None
            border = self._border(p)
            self.strip.set_entry(p, text, color, tint, border)
            if self.burst_mode:
                self.grid.set_entry(p, text, color, border)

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
        if self.survey_mode:
            self._survey_refresh()
        self._thumb_timer.start()

    def _refresh_current_ui(self):
        path = self.cur
        if not path:
            return
        self.panel.name.setText(os.path.basename(path))
        sub = os.path.dirname(self._rel(path))
        self.panel.position.setText(f"{self.pos + 1} of {len(self.order)}" + (f"   ·   {sub}" if sub not in ("", ".") else ""))
        self._update_info(path)
        self._update_hist(path)
        self._update_closeup()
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
        sug = self.suggest.get(path)
        if sug:
            rows.append(("First pass", "◆ suggested keeper" if sug == KEEPER else "≈ looks soft"))
        for msg in self.flags.get(path, []):
            rows.append(("Last pass ⚑", msg))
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
            for v, p in zip(self.survey.views, self.survey.paths):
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
        for v, p in zip(self.survey.views, self.survey.paths):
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
            for v, p in zip(sv.views, sv.paths):
                if p and v.has_image():
                    c = self._focus_point(v, p)
                    if c is not None:
                        v.zoom_at_scene(100, c)
                    else:
                        v.zoom_to_percent(100)
        finally:
            sv._syncing = False
        self._survey_zoomed()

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
        if self.importer and self.importer.isRunning():
            self.importer.stop()
            self.importer.wait(10000)
        if self.session:
            n = self.session.worker.pending()
            if n:
                self.statusBar().showMessage(f"Finishing {n} copies…")
                QGuiApplication.processEvents()
            self.session.close()
        self._stop_background()
        self.store.shutdown()
        super().closeEvent(e)
