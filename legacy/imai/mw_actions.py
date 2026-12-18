# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Main window: toolbar, menus, keyboard shortcuts and status bar."""
from __future__ import annotations


from PySide6.QtCore import Qt
from PySide6.QtGui import QAction, QKeySequence
from PySide6.QtWidgets import (QComboBox, QLabel, QSizePolicy, QToolBar,
                               QWidget)

from .session import PICK, REJECT
from .xmp import LABELS

from .ui_common import (FILTERS)


class ActionsMixin:
    """Main window: toolbar, menus, keyboard shortcuts and status bar. Mixed into MainWindow (see mainwindow.py)."""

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

