# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""
Fast, dependency-free RAW preview and metadata extraction.

Speed comes from never demosaicing: almost every RAW format carries a
camera-made JPEG preview (Nikon Z bodies embed a full-resolution one).
We memory-map the file, parse just enough structure to find that JPEG,
and hand its bytes to Qt's libjpeg-turbo decoder.

Supported structures
  * TIFF-based RAWs: NEF, NRW, CR2, ARW, SR2, SRF, DNG, ORF, RW2, RWL, PEF,
    SRW, ERF, 3FR, FFF, IIQ, MOS, MEF, KDC, DCR, RAW, ...
  * Canon CR3 (ISO base media file format)
  * Fujifilm RAF
  * Anything else: a generic scan for embedded baseline JPEGs
  * Last resort (and the "R" key): LibRaw via the optional rawpy package
"""
from __future__ import annotations

import mmap
import os
import struct
from dataclasses import dataclass, field
from typing import Any

RAW_EXTENSIONS = frozenset({
    ".3fr", ".ari", ".arw", ".bay", ".cap", ".cr2", ".cr3", ".crw", ".dcr",
    ".dcs", ".dng", ".drf", ".eip", ".erf", ".fff", ".gpr", ".iiq", ".k25",
    ".kdc", ".mdc", ".mef", ".mos", ".mrw", ".nef", ".nrw", ".orf", ".ori",
    ".pef", ".ptx", ".pxn", ".raf", ".raw", ".rw2", ".rwl", ".rwz", ".sr2",
    ".srf", ".srw", ".x3f",
})
SIDECAR_EXTENSIONS = frozenset({".xmp"})

_TYPE_SIZES = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4,
               10: 8, 11: 4, 12: 8, 13: 4, 16: 8, 17: 8, 18: 8}
_SOF_BASELINE = {0xC0, 0xC1, 0xC2}            # decodable by any JPEG library
_SOF_ALL = set(range(0xC0, 0xD0)) - {0xC4, 0xC8, 0xCC}

CANON_UUID = bytes.fromhex("85c0b687820f11e08111f4ce462b6a48")
CANON_PRVW_UUID = bytes.fromhex("eaf42b5e1c984b88b9fbb7dc406e4d16")


# --------------------------------------------------------------------------
# TIFF / EXIF
# --------------------------------------------------------------------------
class TiffReader:
    """Minimal TIFF directory reader over any buffer (bytes or mmap)."""

    def __init__(self, buf, base: int = 0):
        self.buf = buf
        self.base = base
        self.size = len(buf)
        bo = bytes(buf[base:base + 2])
        if bo == b"II":
            self.e = "<"
        elif bo == b"MM":
            self.e = ">"
        else:
            raise ValueError("not a TIFF structure")

    def u16(self, off):
        return struct.unpack_from(self.e + "H", self.buf, self.base + off)[0]

    def u32(self, off):
        return struct.unpack_from(self.e + "I", self.buf, self.base + off)[0]

    def first_ifd(self):
        return self.u32(4)

    def read_ifd(self, off):
        """Return ({tag: (type, count, value_offset)}, next_ifd_offset)."""
        if not off or self.base + off + 2 > self.size:
            return {}, 0
        n = self.u16(off)
        if n == 0 or n > 1000:
            return {}, 0
        entries = {}
        for i in range(n):
            p = off + 2 + i * 12
            if self.base + p + 12 > self.size:
                break
            tag, typ, cnt = struct.unpack_from(self.e + "HHI", self.buf, self.base + p)
            nbytes = _TYPE_SIZES.get(typ, 1) * cnt
            voff = p + 8 if nbytes <= 4 else self.u32(p + 8)
            entries[tag] = (typ, cnt, voff)
        np_ = off + 2 + n * 12
        nxt = self.u32(np_) if self.base + np_ + 4 <= self.size else 0
        return entries, nxt

    def value(self, entry, limit: int = 64):
        """Decode an entry: str for ASCII, bytes for UNDEFINED, else number or list."""
        typ, cnt, voff = entry
        a = self.base + voff
        if a < 0 or a >= self.size:
            return None
        if typ == 2:
            raw = bytes(self.buf[a:a + min(cnt, 4096)])
            return raw.split(b"\0", 1)[0].decode("utf-8", "replace").strip()
        if typ == 7:
            return bytes(self.buf[a:a + min(cnt, 1 << 20)])
        cnt_l = min(cnt, limit)
        e = self.e
        try:
            if typ in (1, 6):
                vals = list(struct.unpack_from(e + ("B" if typ == 1 else "b") * cnt_l, self.buf, a))
            elif typ in (3, 8):
                vals = list(struct.unpack_from(e + ("H" if typ == 3 else "h") * cnt_l, self.buf, a))
            elif typ in (4, 9, 13):
                vals = list(struct.unpack_from(e + ("I" if typ != 9 else "i") * cnt_l, self.buf, a))
            elif typ in (5, 10):
                nums = struct.unpack_from(e + ("II" if typ == 5 else "ii") * cnt_l, self.buf, a)
                vals = [(nums[i] / nums[i + 1]) if nums[i + 1] else None for i in range(0, len(nums), 2)]
            elif typ == 11:
                vals = list(struct.unpack_from(e + "f" * cnt_l, self.buf, a))
            elif typ == 12:
                vals = list(struct.unpack_from(e + "d" * cnt_l, self.buf, a))
            elif typ == 16:
                vals = list(struct.unpack_from(e + "Q" * cnt_l, self.buf, a))
            else:
                return None
        except struct.error:
            return None
        return vals[0] if cnt == 1 else vals

    def get(self, entries, tag, limit=64):
        ent = entries.get(tag)
        if ent is None:
            return None
        try:
            return self.value(ent, limit)
        except Exception:
            return None


def _first(v):
    if isinstance(v, list):
        return v[0] if v else None
    return v


def _apply_ifd0(meta, t, e):
    for tag, key in ((0x010F, "make"), (0x0110, "model"), (0x0132, "datetime"),
                     (0x0131, "software"), (0x013B, "artist"), (0x8298, "copyright")):
        v = t.get(e, tag)
        if isinstance(v, str) and v:
            meta.setdefault(key, v)
    o = _first(t.get(e, 0x0112))
    if isinstance(o, int) and 1 <= o <= 8:
        meta.setdefault("orientation", o)


def _apply_exif(meta, t, e):
    simple = {
        0x829A: "exposure_time", 0x829D: "fnumber", 0x9204: "exposure_bias",
        0x920A: "focal_length", 0xA405: "focal_length_35", 0x8822: "exposure_program",
        0x9207: "metering_mode", 0x9209: "flash", 0xA402: "exposure_mode",
        0xA403: "white_balance",
    }
    for tag, key in simple.items():
        v = _first(t.get(e, tag))
        if v is not None:
            meta.setdefault(key, v)
    for tag, key in ((0x9003, "date_original"), (0x9291, "subsec"), (0xA434, "lens"),
                     (0xA433, "lens_make"), (0xA431, "body_serial"), (0x9011, "offset_time")):
        v = t.get(e, tag)
        if isinstance(v, str) and v:
            meta.setdefault(key, v)
    iso = _first(t.get(e, 0x8827))
    if not iso or iso == 65535:
        iso = _first(t.get(e, 0x8832)) or iso
    if iso:
        meta.setdefault("iso", iso)
    spec = t.get(e, 0xA432)
    if isinstance(spec, list) and len(spec) == 4:
        meta.setdefault("lens_spec", spec)
    mn = e.get(0x927C)
    if mn and str(meta.get("make", "")).upper().startswith("NIKON"):
        _apply_nikon_makernote(meta, t, mn)


def _apply_nikon_makernote(meta, t, entry):
    _typ, cnt, voff = entry
    a = t.base + voff
    if bytes(t.buf[a:a + 6]) != b"Nikon\0":
        return
    try:
        mt = TiffReader(t.buf, a + 10)
        e, _ = mt.read_ifd(mt.first_ifd())
    except Exception:
        return
    fm = mt.get(e, 0x0007)
    if isinstance(fm, str) and fm:
        meta.setdefault("focus_mode", fm)
    sc = _first(mt.get(e, 0x00A7))
    if isinstance(sc, int) and sc > 0:
        meta.setdefault("shutter_count", sc)
    lens = mt.get(e, 0x0084)
    if isinstance(lens, list) and len(lens) == 4:
        meta.setdefault("lens_spec", lens)
    af = mt.get(e, 0x00B7)
    if isinstance(af, bytes):
        area = _nikon_af_area(af, mt.e)
        if area:
            meta.setdefault("af_area", area)


def _nikon_af_area(blob, e):
    """Nikon AFInfo2 (mirrorless / live-view layouts) stores AFImageWidth, AFImageHeight,
    AFAreaX (centre), AFAreaY (centre), AFAreaWidth, AFAreaHeight as six consecutive
    16-bit values; their offset differs by firmware version, so locate them by shape."""
    n = len(blob)
    for i in range(4, n - 11):
        W, H = struct.unpack_from(e + "HH", blob, i)
        if not (2000 <= W <= 12000 and 0.5 * W <= H <= 0.9 * W):
            continue
        x, y, w, h = struct.unpack_from(e + "4H", blob, i + 4)
        if 0 < x < W and 0 < y < H and 0 < w < W and 0 < h < H and w * h < 0.5 * W * H:
            return (x, y, w, h, W, H)
    return None


def _apply_gps(meta, t, e):
    def dms(tag, ref_tag):
        v = t.get(e, tag)
        ref = t.get(e, ref_tag)
        if not isinstance(v, list) or len(v) != 3 or None in v:
            return None
        d = v[0] + v[1] / 60 + v[2] / 3600
        if isinstance(ref, str) and ref.upper() in ("S", "W"):
            d = -d
        return d
    lat, lon = dms(2, 1), dms(4, 3)
    if lat is not None and lon is not None and (lat or lon):
        meta.setdefault("gps_lat", lat)
        meta.setdefault("gps_lon", lon)
        alt = _first(t.get(e, 6))
        if isinstance(alt, (int, float)):
            ref = t.get(e, 5)
            if isinstance(ref, bytes) and ref[:1] == b"\x01":
                alt = -alt
            meta.setdefault("gps_alt", alt)


def _read_exif_subifds(meta, t, ifd0):
    eo = _first(t.get(ifd0, 0x8769))
    if eo:
        e, _ = t.read_ifd(eo)
        _apply_exif(meta, t, e)
    go = _first(t.get(ifd0, 0x8825))
    if go:
        e, _ = t.read_ifd(go)
        _apply_gps(meta, t, e)


def meta_from_jpeg(jpeg: bytes) -> dict:
    """Read EXIF from a JPEG's APP1 segment."""
    meta: dict[str, Any] = {}
    pos, n = 2, len(jpeg)
    for _ in range(32):
        if pos + 4 > n or jpeg[pos] != 0xFF:
            break
        marker = jpeg[pos + 1]
        seglen = (jpeg[pos + 2] << 8) | jpeg[pos + 3]
        if marker == 0xE1 and jpeg[pos + 4:pos + 10] == b"Exif\0\0":
            try:
                t = TiffReader(jpeg, pos + 10)
                ifd0, _ = t.read_ifd(t.first_ifd())
                _apply_ifd0(meta, t, ifd0)
                _read_exif_subifds(meta, t, ifd0)
            except Exception:
                pass
            break
        if marker == 0xDA:
            break
        pos += 2 + seglen
    return meta


# --------------------------------------------------------------------------
# JPEG location helpers
# --------------------------------------------------------------------------
def jpeg_info(buf, start: int, end: int | None = None):
    """Validate a baseline/progressive JPEG at `start`; return (w, h, stop) or None."""
    n = len(buf) if end is None else min(end, len(buf))
    if start < 0 or start + 4 > n or buf[start] != 0xFF or buf[start + 1] != 0xD8:
        return None
    pos = start + 2
    w = h = 0
    for _ in range(512):
        if pos + 4 > n or buf[pos] != 0xFF:
            return None
        while pos + 2 < n and buf[pos + 1] == 0xFF:
            pos += 1
        marker = buf[pos + 1]
        if marker in (0xD9, 0x00):
            return None
        if 0xD0 <= marker <= 0xD7 or marker == 0x01:
            pos += 2
            continue
        seglen = (buf[pos + 2] << 8) | buf[pos + 3]
        if seglen < 2:
            return None
        if marker in _SOF_ALL:
            if marker not in _SOF_BASELINE or pos + 9 > n:
                return None              # lossless JPEG = raw sensor data, not a preview
            h = (buf[pos + 5] << 8) | buf[pos + 6]
            w = (buf[pos + 7] << 8) | buf[pos + 8]
        elif marker == 0xDA:
            if not w or not h:
                return None
            eoi = buf.find(b"\xff\xd9", pos + 2 + seglen, n)
            return w, h, (n if eoi < 0 else eoi + 2)
        pos += 2 + seglen
    return None


def _add_candidate(cands, buf, start, length=0, label=""):
    if cands is None or start <= 0 or start >= len(buf):
        return
    info = None
    if length:
        info = jpeg_info(buf, start, start + length)
    if info is None:
        info = jpeg_info(buf, start)
    if info:
        w, h, stop = info
        cands.append((w, h, start, stop, label))


def _scan_jpegs(buf, limit: int = 48):
    pos, found = 0, 0
    while found < limit:
        p = buf.find(b"\xff\xd8\xff", pos)
        if p < 0:
            return
        info = jpeg_info(buf, p)
        if info:
            w, h, stop = info
            found += 1
            yield (w, h, p, stop, "scan")
            pos = max(stop, p + 2)
        else:
            pos = p + 2


# --------------------------------------------------------------------------
# Container parsers
# --------------------------------------------------------------------------
def _parse_tiff_raw(buf, cands, meta, base=0):
    t = TiffReader(buf, base)
    queue = [(t.first_ifd(), True)]
    seen: set[int] = set()
    first = True
    raw_w = raw_h = 0
    while queue and len(seen) < 48:
        off, in_chain = queue.pop(0)
        if not off or off in seen:
            continue
        seen.add(off)
        e, nxt = t.read_ifd(off)
        if not e:
            continue
        if first:
            _apply_ifd0(meta, t, e)
            _read_exif_subifds(meta, t, e)
            first = False
        # JPEGInterchangeFormat / Length
        jo, jl = _first(t.get(e, 0x0201)), _first(t.get(e, 0x0202))
        if jo and jl:
            _add_candidate(cands, buf, base + jo, jl, "ifd-jpeg")
        comp = _first(t.get(e, 0x0103))
        so, sc = t.get(e, 0x0111), t.get(e, 0x0117)
        if comp in (6, 7, 99) and so is not None and sc is not None:
            so_l = so if isinstance(so, list) else [so]
            sc_l = sc if isinstance(sc, list) else [sc]
            if len(so_l) == 1 and len(sc_l) == 1:
                _add_candidate(cands, buf, base + so_l[0], sc_l[0], "ifd-strip")
        if 0x002E in e:                                   # Panasonic JpgFromRaw
            typ, cnt, voff = e[0x002E]
            _add_candidate(cands, buf, base + voff, cnt, "rw2")
            if "date_original" not in meta:
                for k, v in meta_from_jpeg(bytes(buf[base + voff:base + voff + min(cnt, 262144)])).items():
                    meta.setdefault(k, v)
        # sensor size: full-resolution main image directories
        nst = _first(t.get(e, 0x00FE)) or 0
        w, hh = _first(t.get(e, 0x0100)), _first(t.get(e, 0x0101))
        if nst == 0 and isinstance(w, int) and isinstance(hh, int) and w * hh > raw_w * raw_h:
            raw_w, raw_h = w, hh
        subs = t.get(e, 0x014A)
        if subs:
            for s in (subs if isinstance(subs, list) else [subs]):
                queue.append((s, False))
        if in_chain and nxt:
            queue.append((nxt, True))
    if raw_w and raw_h:
        meta.setdefault("raw_width", raw_w)
        meta.setdefault("raw_height", raw_h)


def _boxes(buf, start, end):
    pos = start
    while pos + 8 <= end:
        size, typ = struct.unpack_from(">I4s", buf, pos)
        hdr = 8
        if size == 1:
            if pos + 16 > end:
                return
            size = struct.unpack_from(">Q", buf, pos + 8)[0]
            hdr = 16
        elif size == 0:
            size = end - pos
        if size < hdr:
            return
        yield typ, pos + hdr, min(pos + size, end)
        pos += size


def _trak_first_sample(buf, start, end):
    """Find (offset, size) of the first sample of a track (CR3 track 1 = full JPEG)."""
    found = {}

    def walk(s, e, depth):
        for typ, cs, ce in _boxes(buf, s, e):
            if typ in (b"mdia", b"minf", b"stbl") and depth < 4:
                walk(cs, ce, depth + 1)
            elif typ == b"stsz":
                ss, cnt = struct.unpack_from(">II", buf, cs + 4)
                found["size"] = ss if ss else (struct.unpack_from(">I", buf, cs + 12)[0] if cnt else 0)
            elif typ == b"co64":
                if struct.unpack_from(">I", buf, cs + 4)[0]:
                    found["off"] = struct.unpack_from(">Q", buf, cs + 8)[0]
            elif typ == b"stco" and struct.unpack_from(">I", buf, cs + 4)[0]:
                found["off"] = struct.unpack_from(">I", buf, cs + 8)[0]

    walk(start, end, 0)
    return found.get("off", 0), found.get("size", 0)


def _parse_bmff(buf, cands, meta):
    n = len(buf)
    for typ, cs, ce in _boxes(buf, 0, n):
        if typ == b"moov":
            trak_i = 0
            for t2, c2, e2 in _boxes(buf, cs, ce):
                if t2 == b"uuid" and bytes(buf[c2:c2 + 16]) == CANON_UUID:
                    for t3, c3, _e3 in _boxes(buf, c2 + 16, e2):
                        if t3 in (b"CMT1", b"CMT2", b"CMT4"):
                            try:
                                tr = TiffReader(buf, c3)
                                ent, _ = tr.read_ifd(tr.first_ifd())
                            except Exception:
                                continue
                            if t3 == b"CMT1":
                                _apply_ifd0(meta, tr, ent)
                            elif t3 == b"CMT2":
                                _apply_exif(meta, tr, ent)
                            else:
                                _apply_gps(meta, tr, ent)
                elif t2 == b"trak":
                    trak_i += 1
                    if trak_i == 1:
                        off, size = _trak_first_sample(buf, c2, e2)
                        if off:
                            _add_candidate(cands, buf, off, size, "cr3-full")
        elif typ == b"uuid" and bytes(buf[cs:cs + 16]) == CANON_PRVW_UUID:
            p = buf.find(b"\xff\xd8\xff", cs, ce)
            if p >= 0:
                _add_candidate(cands, buf, p, ce - p, "cr3-prvw")


def _parse_raf(buf, cands, meta):
    off, ln = struct.unpack_from(">II", buf, 84)
    _add_candidate(cands, buf, off, ln, "raf")
    # RAF also embeds a TIFF/EXIF block; metadata is read from the JPEG below.


# --------------------------------------------------------------------------
# Public API
# --------------------------------------------------------------------------
@dataclass
class RawPreview:
    path: str
    jpeg: bytes | None = None
    jpeg_size: tuple = (0, 0)
    rgb: tuple | None = None          # (bytes, w, h) RGB888 when rendered by LibRaw
    orientation: int = 1
    meta: dict = field(default_factory=dict)
    source: str = ""


def rawpy_available() -> bool:
    try:
        import rawpy  # noqa: F401
        return True
    except Exception:
        return False


def render_raw(path: str, half_size: bool = False):
    """Full demosaic through LibRaw (slow, best quality). Returns (rgb_bytes, w, h)."""
    import rawpy
    with rawpy.imread(path) as r:
        rgb = r.postprocess(use_camera_wb=True, half_size=half_size, output_bps=8)
    h, w = rgb.shape[:2]
    return rgb.tobytes(), w, h


def load_preview(path: str, min_good_edge: int = 1000, allow_rawpy: bool = True) -> RawPreview:
    pv = RawPreview(path=path)
    with open(path, "rb") as f:
        size = os.fstat(f.fileno()).st_size
        if size < 64:
            raise ValueError("file too small to be a RAW image")
        mm = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
        try:
            cands: list[tuple] = []
            meta: dict[str, Any] = {}
            head = mm[:16]
            try:
                if head.startswith(b"FUJIFILMCCD-RAW"):
                    _parse_raf(mm, cands, meta)
                elif head[4:8] == b"ftyp":
                    _parse_bmff(mm, cands, meta)
                elif head[:2] in (b"II", b"MM"):
                    _parse_tiff_raw(mm, cands, meta)
            except (struct.error, ValueError, IndexError):
                pass
            best = max(cands, key=lambda c: c[0] * c[1], default=None)
            if best is None or max(best[0], best[1]) < min_good_edge:
                cands.extend(_scan_jpegs(mm))
                best = max(cands, key=lambda c: c[0] * c[1], default=None)
            if best is not None:
                w, h, start, stop, label = best
                pv.jpeg = mm[start:stop]
                pv.jpeg_size = (w, h)
                pv.source = label
        finally:
            mm.close()

    if pv.jpeg is not None:
        jm = meta_from_jpeg(pv.jpeg)
        for k, v in jm.items():
            meta.setdefault(k, v)
    elif allow_rawpy and rawpy_available():
        import rawpy
        try:
            with rawpy.imread(path) as r:
                try:
                    th = r.extract_thumb()
                    if th.format == rawpy.ThumbFormat.JPEG:
                        pv.jpeg = bytes(th.data)
                        pv.source = "libraw-thumb"
                except Exception:
                    pass
            if pv.jpeg is None:
                data, w, h = render_raw(path, half_size=True)
                pv.rgb = (data, w, h)
                pv.source = "libraw-render"
                meta["orientation"] = 1        # LibRaw already rotated it
        except Exception:
            pass
    if pv.jpeg is None and pv.rgb is None:
        raise ValueError("no embedded preview found" +
                         ("" if rawpy_available() else " (install rawpy for full RAW decoding)"))
    meta["file_size"] = size
    pv.meta = meta
    pv.orientation = meta.get("orientation", 1)
    return pv


def read_meta(path: str) -> dict:
    """Metadata only (no preview copy, no file scan) - cheap enough for 1000s of files."""
    meta: dict[str, Any] = {}
    with open(path, "rb") as f:
        size = os.fstat(f.fileno()).st_size
        if size < 64:
            return {"file_size": size}
        mm = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
        try:
            head = mm[:16]
            if head.startswith(b"FUJIFILMCCD-RAW"):
                off, ln = struct.unpack_from(">II", mm, 84)
                meta.update(meta_from_jpeg(mm[off:off + min(ln, 262144)]))
            elif head[4:8] == b"ftyp":
                _parse_bmff(mm, None, meta)
            elif head[:2] in (b"II", b"MM"):
                _parse_tiff_raw(mm, None, meta)
        except (struct.error, ValueError, IndexError):
            pass
        finally:
            mm.close()
    meta["file_size"] = size
    return meta


def capture_ts(meta) -> float | None:
    """Capture time in seconds (with sub-seconds) or None."""
    if not meta:
        return None
    dt = meta.get("date_original") or meta.get("datetime")
    if not dt or len(dt) < 19:
        return None
    try:
        import calendar
        import time as _t
        base = calendar.timegm(_t.strptime(dt[:19], "%Y:%m:%d %H:%M:%S"))
    except (ValueError, OverflowError):
        return None
    sub = str(meta.get("subsec") or "").strip()
    frac = float("0." + sub) if sub.isdigit() else 0.0
    return base + frac


def lens_name(meta) -> str:
    if not meta:
        return ""
    return meta.get("lens") or (format_lens_spec(meta["lens_spec"]) if meta.get("lens_spec") else "") or ""


def af_rect(meta, lw=1.0, lh=1.0):
    """Focus area as (cx, cy, w, h) in the displayed (rotated) image, scaled to lw x lh."""
    af = (meta or {}).get("af_area")
    if not af:
        return None
    x, y, w, h, W, H = af
    cx, cy, rw, rh = x / W, y / H, w / W, h / H
    o = meta.get("orientation", 1)
    if o == 3:
        cx, cy = 1 - cx, 1 - cy
    elif o == 6:
        cx, cy, rw, rh = 1 - cy, cx, rh, rw
    elif o == 8:
        cx, cy, rw, rh = cy, 1 - cx, rh, rw
    return cx * lw, cy * lh, rw * lw, rh * lh


# --------------------------------------------------------------------------
# Formatting for display
# --------------------------------------------------------------------------
_PROGRAMS = {0: "Not defined", 1: "Manual", 2: "Program", 3: "Aperture priority",
             4: "Shutter priority", 5: "Creative", 6: "Action", 7: "Portrait", 8: "Landscape"}
_METERING = {0: "Unknown", 1: "Average", 2: "Centre-weighted", 3: "Spot", 4: "Multi-spot",
             5: "Matrix", 6: "Partial", 255: "Other"}


def _num(v, nd=1):
    s = f"{v:.{nd}f}"
    return s.rstrip("0").rstrip(".") if "." in s else s


def format_shutter(t):
    if not t:
        return None
    if t >= 0.3:
        return f"{_num(t, 1)} s"
    return f"1/{round(1 / t)} s"


def format_lens_spec(spec):
    try:
        a, b, c, d = spec
        fl = f"{_num(a, 0)}mm" if a == b else f"{_num(a, 0)}-{_num(b, 0)}mm"
        if c and d:
            ap = f"f/{_num(c)}" if c == d else f"f/{_num(c)}-{_num(d)}"
            return f"{fl} {ap}"
        return fl
    except Exception:
        return None


def describe(meta: dict, preview_size=(0, 0)) -> list[tuple[str, str]]:
    """Return ordered (label, value) rows for the info panel."""
    rows = []

    def add(label, value):
        if value not in (None, "", []):
            rows.append((label, str(value)))

    make, model = meta.get("make", ""), meta.get("model", "")
    camera = model if model.upper().startswith(make.split(" ")[0].upper()) else f"{make} {model}".strip()
    add("Camera", camera)
    add("Lens", lens_name(meta))
    fl = meta.get("focal_length")
    if fl:
        f35 = meta.get("focal_length_35")
        add("Focal length", f"{_num(fl)} mm" + (f"  (35mm eq. {f35} mm)" if f35 and f35 != round(fl) else ""))
    add("Shutter", format_shutter(meta.get("exposure_time")))
    fn = meta.get("fnumber")
    add("Aperture", f"f/{_num(fn)}" if fn else None)
    add("ISO", meta.get("iso"))
    eb = meta.get("exposure_bias")
    if eb is not None:
        add("Exposure comp.", f"{eb:+.1f} EV" if eb else "0 EV")
    add("Mode", _PROGRAMS.get(meta.get("exposure_program", -1)))
    add("Metering", _METERING.get(meta.get("metering_mode", -1)))
    add("Focus mode", meta.get("focus_mode"))
    if meta.get("af_area"):
        add("Focus point", "recorded (A to show)")
    fl_ = meta.get("flash")
    if fl_ is not None:
        add("Flash", "Fired" if fl_ & 1 else "Off")
    wb = meta.get("white_balance")
    if wb is not None:
        add("White balance", "Manual" if wb == 1 else "Auto")
    dt = meta.get("date_original") or meta.get("datetime")
    if dt:
        dt = dt.replace(":", "-", 2)
        sub = meta.get("subsec")
        add("Captured", dt + (f".{sub}" if sub else ""))
    rw, rh = meta.get("raw_width"), meta.get("raw_height")
    if rw and rh:
        add("Sensor", f"{rw} × {rh}  ({rw * rh / 1e6:.1f} MP)")
    if preview_size and preview_size[0]:
        add("Preview", f"{preview_size[0]} × {preview_size[1]}")
    fs = meta.get("file_size")
    if fs:
        add("File size", f"{fs / 1048576:.1f} MB")
    add("Shutter count", meta.get("shutter_count"))
    add("Serial", meta.get("body_serial"))
    if "gps_lat" in meta:
        add("GPS", f"{meta['gps_lat']:.5f}, {meta['gps_lon']:.5f}" +
            (f"  ({meta['gps_alt']:.0f} m)" if "gps_alt" in meta else ""))
    add("Artist", meta.get("artist"))
    add("Software", meta.get("software"))
    return rows


if __name__ == "__main__":       # quick diagnostics:  python -m imai.rawfile FILE...
    import sys
    import time
    for p in sys.argv[1:]:
        t0 = time.perf_counter()
        try:
            pv = load_preview(p)
        except Exception as ex:
            print(f"{p}: ERROR {ex}")
            continue
        ms = (time.perf_counter() - t0) * 1000
        print(f"{p}: {pv.source} {pv.jpeg_size[0]}x{pv.jpeg_size[1]} in {ms:.1f} ms, orientation {pv.orientation}")
        for k, v in describe(pv.meta, pv.jpeg_size):
            print(f"    {k:15s} {v}")
