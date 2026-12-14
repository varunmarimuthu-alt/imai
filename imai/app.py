# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Application entry point: theme, icon, single window."""
from __future__ import annotations

import os
import sys


def resource_path(*parts):
    base = getattr(sys, "_MEIPASS", None) or os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    return os.path.join(base, *parts)


DARK_QSS = """
QMainWindow, QWidget { background:#16191d; color:#e6ebef; font-size:13px; }
QToolBar { background:#1d2126; border:none; border-bottom:1px solid #262b32; padding:3px; spacing:2px; }
QToolBar QToolButton { color:#dfe6ec; padding:3px 7px; border-radius:5px; font-size:12px; }
QToolBar QToolButton:hover { background:#2a3038; }
QToolBar QToolButton:checked { background:#2d5a7a; }
QStatusBar { background:#1d2126; color:#aab4be; border-top:1px solid #262b32; }
QPushButton { background:#2a3038; border:1px solid #353c46; border-radius:5px; padding:6px 12px; }
QPushButton:hover { background:#333a44; }
QComboBox { background:#2a3038; border:1px solid #353c46; border-radius:5px; padding:2px 8px; }
QToolBar QComboBox { margin:0 4px; font-size:13px; background:#1d2126; border:1px solid #2f353d;
                     border-radius:5px; padding:1px 6px; color:#dfe6ec; }
QToolBar QComboBox:hover { background:#2a3038; }
QComboBox QAbstractItemView { background:#1d2126; selection-background-color:#2d5a7a; }
QLineEdit { background:#0f1114; border:1px solid #353c46; border-radius:4px; padding:5px; }
QSplitter::handle { background:#23272e; width:2px; }
QScrollBar:horizontal { height:10px; background:#0f1114; }
QScrollBar::handle:horizontal { background:#3a424d; border-radius:4px; min-width:30px; }
QScrollBar:vertical { width:10px; background:#16191d; }
QScrollBar::handle:vertical { background:#3a424d; border-radius:4px; min-height:30px; }
QToolTip { background:#22272e; color:#e6ebef; border:1px solid #3a424d; }
QTextBrowser { background:#101215; border:none; }
"""


def main():
    os.environ.setdefault("QT_ENABLE_HIGHDPI_SCALING", "1")
    from PySide6.QtCore import Qt
    from PySide6.QtGui import QIcon, QImageReader
    from PySide6.QtWidgets import QApplication

    from . import __app_name__, __version__
    from .mainwindow import MainWindow

    if sys.platform == "win32":
        try:      # own taskbar icon instead of python.exe's
            import ctypes
            ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID("VarunMarimuthu.Imai")
        except Exception:
            pass

    QApplication.setHighDpiScaleFactorRoundingPolicy(Qt.HighDpiScaleFactorRoundingPolicy.PassThrough)
    app = QApplication(sys.argv)
    app.setApplicationName(__app_name__)
    app.setApplicationVersion(__version__)
    app.setOrganizationName("Imai")
    app.setStyle("Fusion")
    app.setStyleSheet(DARK_QSS)
    QImageReader.setAllocationLimit(2048)       # MB — allow 100 MP previews
    icon_png = resource_path("assets", "icons", "imai-256.png")
    if os.path.exists(icon_png):
        app.setWindowIcon(QIcon(icon_png))

    folder = next((a for a in sys.argv[1:] if os.path.isdir(a)), None)
    if folder is None:
        f = next((a for a in sys.argv[1:] if os.path.isfile(a)), None)
        folder = os.path.dirname(f) if f else None
    win = MainWindow(folder)
    win.show()
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
