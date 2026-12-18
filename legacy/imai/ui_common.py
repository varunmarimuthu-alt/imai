# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Shared constants and helpers for the main window (filters, shortcuts, folder scanning)."""
from __future__ import annotations

import os
from collections.abc import Iterable
import re


from .analysis import AVAILABLE as _ANALYSIS_OK
from .rawfile import (RAW_EXTENSIONS, SIDECAR_EXTENSIONS)



FILTERS = ["All photos", "Undecided", "Picks", "Rejects", "Suggested keepers ◆", "Likely soft ≈", "Last-pass flags ⚑"]
PEAK_COLORS = {"green": (60, 255, 90), "red": (255, 60, 60), "yellow": (255, 230, 40), "cyan": (40, 220, 255)}


def analysis_available():
    return _ANALYSIS_OK


def natural_key(path):
    return [int(t) if t.isdigit() else t.lower() for t in re.split(r"(\d+)", os.path.basename(path))] + [path.lower()]


def scan_folder(folder, recursive):
    raws: list[str] = []
    xmps: dict[tuple[str, str], list[str]] = {}
    walker: Iterable[tuple[str, list[str]]]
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


