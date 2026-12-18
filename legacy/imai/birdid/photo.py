# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Reading a RAW for identification: the embedded preview, upright, plus the camera's focus point. Read-only."""
from __future__ import annotations

from dataclasses import dataclass

from .. import rawfile
from .imageprep import RGB, decode_jpeg


@dataclass
class Photo:
    path: str
    pixels: RGB
    focus: tuple[float, float] | None       # focus point as fractions of width / height, if the camera recorded it
    gps: tuple[float, float] | None
    taken: str                              # EXIF date, "" if none


def load(path: str, max_edge: int = 3000) -> Photo:
    pv = rawfile.load_preview(path, allow_rawpy=False)
    if pv.jpeg is None:
        raise ValueError("no embedded JPEG preview")
    pixels = decode_jpeg(pv.jpeg, pv.orientation, max_edge)
    af = rawfile.af_rect(pv.meta)
    focus = (float(af[0]), float(af[1])) if af else None
    m = pv.meta
    gps = (float(m["gps_lat"]), float(m["gps_lon"])) if "gps_lat" in m and "gps_lon" in m else None
    return Photo(path, pixels, focus, gps, str(m.get("date_original") or ""))
