# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Synthetic-file tests for the RAW preview engine (run: python -m pytest tests  or  python tests/test_rawfile.py)."""
import io
import os
import struct
import sys
import tempfile

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from PIL import Image  # test-only dependency

from imai.rawfile import describe, jpeg_info, load_preview


def make_jpeg(w, h, color=(200, 120, 40), exif=None, texture=None):
    b = io.BytesIO()
    im = Image.new("RGB", (w, h), color)
    if texture:
        from PIL import ImageFilter
        im = Image.effect_noise((w, h), 80).convert("RGB")
        if texture == "blur":
            im = im.filter(ImageFilter.GaussianBlur(6))
    if exif is not None:
        im.save(b, "JPEG", quality=80, exif=exif)
    else:
        im.save(b, "JPEG", quality=80)
    return b.getvalue()


class TiffBuilder:
    """Tiny little-endian TIFF writer for building fake RAW files."""

    def __init__(self):
        self.buf = bytearray(b"II*\0\0\0\0\0")

    def alloc(self, data: bytes) -> int:
        if len(self.buf) % 2:
            self.buf += b"\0"
        off = len(self.buf)
        self.buf += data
        return off

    def ifd(self, entries):
        """entries: list of (tag, type, count, payload_bytes)."""
        packed = []
        for tag, typ, cnt, payload in sorted(entries):
            if len(payload) <= 4:
                val = payload.ljust(4, b"\0")
            else:
                val = struct.pack("<I", self.alloc(payload))
            packed.append(struct.pack("<HHI", tag, typ, cnt) + val)
        off = self.alloc(struct.pack("<H", len(packed)) + b"".join(packed) + b"\0\0\0\0")
        return off

    def set_first(self, off):
        struct.pack_into("<I", self.buf, 4, off)


def ascii_(tag, s):
    b = s.encode() + b"\0"
    return (tag, 2, len(b), b)


def short(tag, *v):
    return (tag, 3, len(v), struct.pack("<" + "H" * len(v), *v))


def long_(tag, *v):
    return (tag, 4, len(v), struct.pack("<" + "I" * len(v), *v))


def rat(tag, *pairs):
    return (tag, 5, len(pairs), b"".join(struct.pack("<II", a, b) for a, b in pairs))


def build_fake_nef(date="2026:12:08 07:15:32", subsec="00", seed=0, af=True, texture=None):
    import random
    rnd = random.Random(seed)
    big = make_jpeg(3000, 2000, (rnd.randint(40, 220), rnd.randint(40, 220), rnd.randint(40, 220)), texture=texture)
    small = make_jpeg(160, 120, (10, 10, 10))
    lossless = bytes.fromhex("ffd8ffc3000b08157000020111000000ffda0008010100000000") + b"\x00" * 64 + b"\xff\xd9"

    mk = TiffBuilder()
    afblob = b"0400" + bytes(40) + struct.pack("<6H", 8256, 5504, 4128, 2752, 600, 400) + bytes(20)
    mk_entries = [ascii_(0x0007, "AF-C   "), long_(0x00A7, 12345),
                  rat(0x0084, (180, 1), (600, 1), (56, 10), (63, 10))]
    if af:
        mk_entries.append((0x00B7, 7, len(afblob), afblob))
    mk.set_first(mk.ifd(mk_entries))
    makernote = b"Nikon\0\x02\x10\0\0" + bytes(mk.buf)

    t = TiffBuilder()
    exif = t.ifd([rat(0x829A, (1, 2000)), rat(0x829D, (63, 10)), short(0x8827, 1600),
                  ascii_(0x9003, date), ascii_(0x9291, subsec), rat(0x920A, (600, 1)),
                  (0x9204, 10, 1, struct.pack("<ii", -7, 10)),
                  short(0x8822, 3), short(0x9207, 5),
                  (0x927C, 7, len(makernote), makernote)])
    jo = t.alloc(big)
    sub_preview = t.ifd([long_(0x00FE, 1), short(0x0103, 6), long_(0x0201, jo), long_(0x0202, len(big))])
    lo = t.alloc(lossless)
    sub_raw = t.ifd([long_(0x00FE, 0), long_(0x0100, 8256), long_(0x0101, 5504), short(0x0103, 7),
                     long_(0x0111, lo), long_(0x0117, len(lossless))])
    so = t.alloc(small)
    ifd0 = t.ifd([long_(0x00FE, 1), ascii_(0x010F, "NIKON CORPORATION"), ascii_(0x0110, "NIKON Z 8"),
                  short(0x0112, 6), long_(0x014A, sub_preview, sub_raw), long_(0x8769, exif),
                  long_(0x0201, so), long_(0x0202, len(small))])
    t.set_first(ifd0)
    return bytes(t.buf)


def build_fake_raf():
    ex = Image.Exif()
    ex[0x010F] = "FUJIFILM"
    ex[0x0110] = "X-H2S"
    ex[0x0112] = 8
    jpg = make_jpeg(2400, 1600, exif=ex.tobytes())
    head = bytearray(b"FUJIFILMCCD-RAW 0201FF383501".ljust(100, b"\0"))
    off = len(head)
    struct.pack_into(">II", head, 84, off, len(jpg))
    return bytes(head) + jpg + os.urandom(5000)


def box(typ, payload):
    return struct.pack(">I4s", 8 + len(payload), typ) + payload


def build_fake_cr3():
    full = make_jpeg(3200, 2100)
    t1 = TiffBuilder()
    t1.set_first(t1.ifd([ascii_(0x010F, "Canon"), ascii_(0x0110, "Canon EOS R5"), short(0x0112, 1)]))
    t2 = TiffBuilder()
    t2.set_first(t2.ifd([rat(0x829A, (1, 3200)), rat(0x829D, (71, 10)), short(0x8827, 800),
                         ascii_(0xA434, "RF100-500mm F4.5-7.1 L IS USM")]))
    canon = box(b"uuid", bytes.fromhex("85c0b687820f11e08111f4ce462b6a48") +
                box(b"CMT1", bytes(t1.buf)) + box(b"CMT2", bytes(t2.buf)))
    ftyp = box(b"ftyp", b"crx \0\0\0\1crx isom")

    def moov(jpeg_off):
        stsz = box(b"stsz", struct.pack(">IIII", 0, 0, 1, len(full)))
        co64 = box(b"co64", struct.pack(">IIQ", 0, 1, jpeg_off))
        trak = box(b"trak", box(b"mdia", box(b"minf", box(b"stbl", stsz + co64))))
        return box(b"moov", canon + trak)

    probe = ftyp + moov(0)
    mdat_hdr = struct.pack(">I4s", 8 + len(full), b"mdat")
    off = len(probe) + len(mdat_hdr)
    return ftyp + moov(off) + mdat_hdr + full


def build_unknown():
    jpg = make_jpeg(2000, 1500)
    return b"XXXXunknown-raw" + os.urandom(20000) + jpg + os.urandom(20000)


def _write(tmp, name, data):
    p = os.path.join(tmp, name)
    with open(p, "wb") as f:
        f.write(data)
    return p


def test_all():
    with tempfile.TemporaryDirectory() as tmp:
        pv = load_preview(_write(tmp, "DSC_0001.NEF", build_fake_nef()))
        assert pv.jpeg_size == (3000, 2000), pv.jpeg_size
        assert pv.orientation == 6
        m = pv.meta
        assert m["model"] == "NIKON Z 8" and m["iso"] == 1600
        assert abs(m["exposure_time"] - 1 / 2000) < 1e-9 and abs(m["fnumber"] - 6.3) < 1e-9
        assert m["focus_mode"] == "AF-C" and m["shutter_count"] == 12345
        assert (m["raw_width"], m["raw_height"]) == (8256, 5504)
        assert m["af_area"] == (4128, 2752, 600, 400, 8256, 5504), m.get("af_area")
        rows = dict(describe(m, pv.jpeg_size))
        assert rows["Shutter"] == "1/2000 s" and rows["Lens"] == "180-600mm f/5.6-6.3", rows
        assert rows["Exposure comp."] == "-0.7 EV" and rows["Camera"] == "NIKON Z 8"
        assert jpeg_info(pv.jpeg, 0)[:2] == (3000, 2000)

        pv = load_preview(_write(tmp, "DSCF0001.RAF", build_fake_raf()))
        assert pv.jpeg_size == (2400, 1600) and pv.orientation == 8 and pv.meta["model"] == "X-H2S"

        pv = load_preview(_write(tmp, "IMG_0001.CR3", build_fake_cr3()))
        assert pv.jpeg_size == (3200, 2100), pv.jpeg_size
        assert pv.source == "cr3-full"
        assert pv.meta["model"] == "Canon EOS R5" and pv.meta["iso"] == 800
        assert pv.meta["lens"].startswith("RF100-500")

        pv = load_preview(_write(tmp, "P0001.ORF", build_unknown()))
        assert pv.jpeg_size == (2000, 1500) and pv.source == "scan"
    print("all RAW engine tests passed")


if __name__ == "__main__":
    test_all()


def test_meta_and_af():
    import struct as st
    from imai.rawfile import _nikon_af_area, af_rect, capture_ts, read_meta
    blob = b"0400" + bytes(40) + st.pack(">6H", 8256, 5504, 2000, 1500, 400, 300) + bytes(20)
    assert _nikon_af_area(blob, ">") == (2000, 1500, 400, 300, 8256, 5504)
    r = af_rect({"af_area": (2000, 1500, 400, 300, 8256, 5504), "orientation": 6})
    assert abs(r[0] - (1 - 1500 / 5504)) < 1e-9 and abs(r[1] - 2000 / 8256) < 1e-9
    t1 = capture_ts({"date_original": "2026:12:08 07:15:32", "subsec": "45"})
    t2 = capture_ts({"date_original": "2026:12:08 07:15:33", "subsec": "05"})
    assert abs((t2 - t1) - 0.6) < 1e-6
    with tempfile.TemporaryDirectory() as tmp:
        m = read_meta(_write(tmp, "a.NEF", build_fake_nef()))
        assert m["model"] == "NIKON Z 8" and m["shutter_count"] == 12345
        m = read_meta(_write(tmp, "b.CR3", build_fake_cr3()))
        assert m["iso"] == 800
        m = read_meta(_write(tmp, "c.RAF", build_fake_raf()))
        assert m["model"] == "X-H2S"
    print("metadata / focus-point tests passed")


if __name__ == "__main__":
    test_meta_and_af()
