# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Real-camera RAW test: downloads public samples from raw.pixls.us (CC0) and checks
preview extraction, metadata, the Nikon focus point and the RAW histogram, then opens
them in the real app window and saves screenshots to tests/_screens/.
   QT_QPA_PLATFORM=offscreen python tests/test_real_raw.py"""
import os
import re
import sys
import time
import urllib.parse
import urllib.request

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
CACHE = os.path.join(ROOT, "tests", "_real")
SCREENS = os.path.join(ROOT, "tests", "_screens")
BASE = "https://raw.pixls.us/data/"
CAMERAS = [("Nikon", ["Z 8", "Z 9", "Z 6_2", "Z 6II", "Z 7_2", "Z 7II", "Z 6", "Z 50"]),
           ("Canon", ["EOS R5", "EOS R6", "EOS R7", "EOS R"]),
           ("Sony", ["ILCE-1", "ILCE-7RM5", "ILCE-7RM4", "ILCE-7M4"]),
           ("Fujifilm", ["X-H2S", "X-T5", "X-T4", "X-T3"])]
EXTS = (".nef", ".cr3", ".cr2", ".arw", ".raf")
UA = {"User-Agent": "Imai-test/1.0 (+https://github.com/varunmarimuthu-alt/imai)"}


def fetch(url, timeout=60):
    return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=timeout).read()


def download_samples(per_make=2):
    os.makedirs(CACHE, exist_ok=True)
    got = []
    for make, models in CAMERAS:
        n = 0
        for model in models:
            if n >= per_make:
                break
            url = BASE + urllib.parse.quote(make) + "/" + urllib.parse.quote(model) + "/"
            try:
                html = fetch(url).decode("utf-8", "replace")
            except Exception as ex:                       # noqa: BLE001
                print(f"  no listing for {make}/{model}: {ex}")
                continue
            hrefs = [h for h in re.findall(r'href="([^"?]+)"', html) if h.lower().endswith(EXTS)]
            print(f"  {make}/{model}: {len(hrefs)} file(s)")
            if not hrefs:
                continue
            href = hrefs[0]
            name = f"{make}_{model}_{urllib.parse.unquote(href.rsplit('/', 1)[-1])}".replace(" ", "_")
            dest = os.path.join(CACHE, name)
            if not os.path.exists(dest):
                data = fetch(urllib.parse.urljoin(url, href), timeout=300)
                with open(dest, "wb") as f:
                    f.write(data)
            got.append(dest)
            n += 1
    return got


def _dump_nikon_af(path):
    """Print the raw AFInfo2 block so the focus-point layout can be verified."""
    import mmap
    import struct
    from imai.rawfile import TiffReader, _first
    with open(path, "rb") as f:
        mm = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
        t = TiffReader(mm, 0)
        ifd0, _ = t.read_ifd(t.first_ifd())
        ex, _ = t.read_ifd(_first(t.get(ifd0, 0x8769)))
        typ, cnt, voff = ex[0x927C]
        mt = TiffReader(mm, voff + 10)
        e, _ = mt.read_ifd(mt.first_ifd())
        blob = mt.get(e, 0x00B7)
        mm.close()
    if not isinstance(blob, bytes):
        print("   AFInfo2: not present")
        return
    print(f"   AFInfo2 ({len(blob)} bytes, version {blob[:4]!r}, endian {mt.e}):")
    for i in range(0, min(len(blob), 128), 16):
        chunk = blob[i:i + 16]
        words = struct.unpack_from(mt.e + f"{len(chunk) // 2}H", chunk)
        print(f"     {i:3d}: {chunk.hex(' ')}   u16: {words}")


def check_engine(files):
    from imai.rawfile import af_rect, describe, load_preview, read_meta
    from imai import analysis
    ok = True
    for f in files:
        name = os.path.basename(f)
        t = time.perf_counter()
        pv = load_preview(f)
        t_prev = (time.perf_counter() - t) * 1000
        t = time.perf_counter()
        read_meta(f)
        t_meta = (time.perf_counter() - t) * 1000
        t = time.perf_counter()
        try:
            st = analysis.raw_stats(f)
            err = None
        except Exception as ex:                           # noqa: BLE001
            st, err = None, ex
        t_raw = (time.perf_counter() - t) * 1000
        print(f"\n== {name}  ({os.path.getsize(f) / 1e6:.1f} MB)")
        print(f"   preview {pv.source} {pv.jpeg_size[0]}x{pv.jpeg_size[1]}  {t_prev:.0f} ms | meta {t_meta:.0f} ms | "
              f"orientation {pv.orientation}")
        for k, v in describe(pv.meta, pv.jpeg_size):
            print(f"   {k:15s} {v}")
        if pv.meta.get("af_area"):
            print("   AF area (x, y, w, h, W, H):", pv.meta["af_area"], " -> displayed rect", af_rect(pv.meta, *pv.jpeg_size))
        if name.lower().startswith("nikon"):
            _dump_nikon_af(f)
        if err is not None:
            he = "high_efficiency" in name.lower() or "_he" in name.lower()
            print(f"   RAW stats unavailable: {err!r}" + ("  (expected for Nikon High Efficiency NEF)" if he else ""))
            ok &= he
            continue
        mask = st["mask"]
        hist_total = sum(st["r"]) + sum(st["g"]) + sum(st["b"])
        peak_bin = max(range(1, 255), key=lambda i: st["g"][i])      # ignore the clipped / black end bins
        print(f"   RAW stats {t_raw:.0f} ms | clipped R {st['clip']['r']:.2f}% G {st['clip']['g']:.2f}% "
              f"B {st['clip']['b']:.2f}% | shadows {st['clip_lo'] * 100:.2f}% | green peak at "
              f"{peak_bin / 255 * 12 - 12:.1f} EV | mask {mask.width()}x{mask.height()}")
        checks = {
            "preview at least 1000 px": max(pv.jpeg_size) >= 1000,
            "camera model read": bool(pv.meta.get("model")),
            "exposure read": bool(pv.meta.get("exposure_time")) and bool(pv.meta.get("iso")),
            "histogram has data": hist_total > 1000,
            "histogram not all black/clipped": 10 < peak_bin < 250,
            "clipping % sane": all(0 <= v <= 100 for v in st["clip"].values()),
            "mask aspect matches preview": abs(mask.width() / mask.height() - pv.jpeg_size[0] / pv.jpeg_size[1]) < 0.12,
        }
        if "nikon" in name.lower() and name.lower().startswith("nikon_z"):
            checks["Nikon Z full-size preview"] = max(pv.jpeg_size) >= 5000
        for k, v in checks.items():
            print(f"   [{'ok' if v else 'FAIL'}] {k}")
            ok &= bool(v)
    return ok


def check_gui(files):
    import shutil
    import tempfile
    from PySide6.QtCore import QSettings
    from PySide6.QtWidgets import QApplication, QMessageBox
    app = QApplication.instance() or QApplication(sys.argv)
    from imai.app import DARK_QSS
    app.setStyle("Fusion")
    app.setStyleSheet(DARK_QSS)
    QMessageBox.exec = lambda self: 0
    QMessageBox.question = staticmethod(lambda *a, **k: QMessageBox.StandardButton.Yes)
    from imai.mainwindow import MainWindow
    from imai.loader import FULL

    def pump(cond, timeout=30.0):
        end = time.time() + timeout
        while time.time() < end:
            app.processEvents()
            if cond():
                return True
            time.sleep(0.02)
        return cond()

    tmp = tempfile.mkdtemp()
    inp = os.path.join(tmp, "card")
    os.makedirs(inp)
    for f in files:
        shutil.copy2(f, inp)
    s = QSettings("Imai", "Imai")
    s.clear()
    s.setValue("hist_source", "raw")
    w = MainWindow()
    w._ask_output = lambda folder: os.path.join(tmp, "out")
    w.resize(1600, 1000)
    w.show()
    w.open_input(inp)
    os.makedirs(SCREENS, exist_ok=True)
    ok = True
    for i in range(len(w.order)):
        w.show_pos(i)
        name = os.path.basename(w.cur)
        got = pump(lambda: w.cur in w.store.rawstats and w._shown[1] is not None, 60)
        pump(lambda: False, 0.5)
        cap = w.panel.hist_caption.text()
        he = "high_efficiency" in name.lower()
        raw_ok = (got and w.store.rawstats.get(w.cur) is not None and cap.startswith("RAW histogram")) or \
                 (he and "High Efficiency" in cap)
        print(f"   GUI {name}: caption = {cap!r} -> {'ok' if raw_ok else 'FAIL'}")
        ok &= raw_ok
        if i < 3 or name.lower().startswith("nikon"):
            w._set_show_af(True)
            w.af_act.setChecked(True)
            w._set_show_clip(True)
            w.clip_act.setChecked(True)
            pump(lambda: False, 0.5)
            w.grab().save(os.path.join(SCREENS, f"{i + 1}_{name}_main.png"))
            w.clip_act.setChecked(False)
            w._set_show_clip(False)
    w.show_pos(0)
    pump(lambda: w.store.has(w.cur, FULL), 30)
    w.decide("pick", advance=True)
    pump(lambda: False, 0.5)
    w.grab().save(os.path.join(SCREENS, "0_layout.png"))
    w.close()
    s.clear()
    return ok


if __name__ == "__main__":
    print("Downloading samples from raw.pixls.us ...")
    files = download_samples()
    if not files:
        print("No samples could be downloaded.")
        sys.exit(2)
    a = check_engine(files)
    b = check_gui(files)
    print("\nREAL RAW TEST", "PASSED" if a and b else "FAILED")
    sys.exit(0 if a and b else 1)
