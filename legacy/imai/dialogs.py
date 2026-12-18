# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Dialogs: output folder, Settings (tabbed) and card Import."""
from __future__ import annotations

import os
import re
from typing import Any, cast

from PySide6.QtCore import QSettings, QStandardPaths
from PySide6.QtWidgets import (QCheckBox, QComboBox, QDialog, QDialogButtonBox, QDoubleSpinBox,
                               QFileDialog, QFormLayout, QHBoxLayout, QLabel, QLineEdit, QMessageBox, QPushButton, QSpinBox,
                               QTabWidget, QVBoxLayout, QWidget)

from .importer import TOKENS_HELP
from .session import is_within

from .ui_common import FILTERS  # noqa: F401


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

        def v(k: str, d: Any, t: type | None = None) -> Any:     # QSettings.value is typed as object
            return s.value(k, d, type=t) if t else s.value(k, d)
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
        self.template = QLineEdit(cast(str, s.value("import_template", "{date}_{name}")))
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


