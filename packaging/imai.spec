# -*- mode: python ; coding: utf-8 -*-
# PyInstaller spec for Imai (Windows / macOS / Linux).  Build:  pyinstaller --noconfirm --clean packaging/imai.spec
import os
import sys

ROOT = os.path.abspath(os.path.join(SPECPATH, ".."))
ICONS = os.path.join(ROOT, "assets", "icons")
win, mac = sys.platform == "win32", sys.platform == "darwin"

hidden = []
try:
    import rawpy  # noqa: F401
    hidden.append("rawpy")
except Exception:
    print("NOTE: rawpy not installed - the build will work but cannot do full RAW rendering (R key).")

a = Analysis(
    [os.path.join(ROOT, "run_imai.py")],
    pathex=[ROOT],
    datas=[(ICONS, "assets/icons")],
    hiddenimports=hidden,
    excludes=["tkinter", "matplotlib", "scipy", "pandas", "PIL",
              "PySide6.QtWebEngineCore", "PySide6.QtWebEngineWidgets", "PySide6.QtQml", "PySide6.QtQuick",
              "PySide6.Qt3DCore", "PySide6.QtMultimedia", "PySide6.QtPdf", "PySide6.QtCharts",
              "PySide6.QtDataVisualization", "PySide6.QtBluetooth", "PySide6.QtSql"],
    noarchive=False,
)
pyz = PYZ(a.pure)
exe = EXE(
    pyz, a.scripts, [],
    exclude_binaries=True,
    name="Imai",
    console=False,
    upx=False,
    icon=os.path.join(ICONS, "imai.ico" if win else "imai.icns" if mac else "imai-256.png"),
    version=os.path.join(ROOT, "packaging", "version_info.txt") if win else None,
)
coll = COLLECT(exe, a.binaries, a.datas, upx=False, name="Imai")

if mac:
    app = BUNDLE(
        coll,
        name="Imai.app",
        icon=os.path.join(ICONS, "imai.icns"),
        bundle_identifier="com.varunmarimuthu.imai",
        info_plist={
            "CFBundleName": "Imai",
            "CFBundleDisplayName": "Imai",
            "CFBundleShortVersionString": "1.2.3",
            "CFBundleVersion": "1.2.3",
            "NSHighResolutionCapable": True,
            "NSHumanReadableCopyright": "© Varun Marimuthu",
            "LSMinimumSystemVersion": "11.0",
        },
    )
