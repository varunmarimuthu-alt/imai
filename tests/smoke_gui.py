"""Headless end-to-end test of the real app window (run in CI before packaging).
   QT_QPA_PLATFORM=offscreen python tests/smoke_gui.py"""
import hashlib
import os
import sys
import tempfile
import time

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.dirname(__file__))

from PySide6.QtCore import QCoreApplication, QSettings  # noqa: E402
from PySide6.QtWidgets import QApplication, QMessageBox  # noqa: E402

from test_rawfile import build_fake_nef  # noqa: E402

app = QApplication(sys.argv)
QCoreApplication.setOrganizationName("ImaiSmokeTest")
QMessageBox.exec = lambda self: 0          # never block on dialogs
QMessageBox.information = staticmethod(lambda *a, **k: 0)
QMessageBox.warning = staticmethod(lambda *a, **k: 0)

from imai import mainwindow  # noqa: E402
from imai.mainwindow import MainWindow  # noqa: E402
from imai.loader import FULL, SCREEN  # noqa: E402
from imai.session import PICK, REJECT  # noqa: E402


def pump(cond=lambda: False, timeout=20.0):
    end = time.time() + timeout
    while time.time() < end:
        app.processEvents()
        if cond():
            return True
        time.sleep(0.02)
    return cond()


def snapshot(d):
    return {f: hashlib.md5(open(os.path.join(d, f), "rb").read()).hexdigest() for f in sorted(os.listdir(d))}


def main():
    tmp = tempfile.mkdtemp()
    inp, out = os.path.join(tmp, "card"), os.path.join(tmp, "sorted")
    os.makedirs(inp)
    # burst A: 6 frames 0.1 s apart; single frame; burst B: 4 frames
    k = 0
    for i in range(6):
        open(os.path.join(inp, f"DSC_{k:04d}.NEF"), "wb").write(build_fake_nef("2026:12:08 07:00:01", f"{i}0", seed=k)); k += 1
    open(os.path.join(inp, f"DSC_{k:04d}.NEF"), "wb").write(build_fake_nef("2026:12:08 07:05:00", "00", seed=k)); k += 1
    for i in range(4):
        open(os.path.join(inp, f"DSC_{k:04d}.NEF"), "wb").write(build_fake_nef("2026:12:08 07:09:00", f"{i}5", seed=k, af=False)); k += 1
    open(os.path.join(inp, "DSC_0000.JPG"), "wb").write(b"jpeg to ignore")
    before = snapshot(inp)

    s = QSettings("Imai", "Imai")
    s.clear()
    s.setValue("cache_mode", "always")
    s.setValue("cache_dir", os.path.join(tmp, "cache"))
    w = MainWindow()
    w._ask_output = lambda folder: out
    w.resize(1400, 900)
    w.show()
    w.open_input(inp)
    assert len(w.files) == 11, w.files
    assert pump(lambda: w._shown[1] is not None), "first image never displayed"
    assert pump(lambda: len(w.meta_all) == 11 and w.cache and len(w.cache.done) == 11), "scan/cache incomplete"
    w._regroup()
    sizes = sorted({len(g) for g in w.bursts.values()})
    assert sizes == [1, 4, 6], sizes

    # focus point + zoom to it
    w._set_show_af(True)
    pump(timeout=0.3)
    assert w.view.af_center() is not None, "AF point not shown"
    w._toggle_zoom()
    pump(timeout=0.3)
    assert not w.view.is_fit() and abs(w.view.zoom_percent() - 100) < 2, w.view.zoom_percent()
    assert pump(lambda: w.store.has(w.cur, FULL)), "full-res not loaded on zoom"
    w._fit()

    # clipping overlay
    w._set_show_clip(True)
    pump(timeout=0.3)
    assert w._clip_cache[0] == w.cur, "clip overlay not computed"

    # ratings + label then pick
    w.rate(4)
    w.label("Red")
    w.decide(PICK)
    assert w.pos == 1

    # burst view, sharpness, keep-best
    w.burst_act.setChecked(True)
    assert w.grid.count() == 6
    assert pump(lambda: all(p in w.store.sharp for p in w._burst(w.cur))), "sharpness not computed"
    w.jump_sharpest()
    assert w.cur in w._burst(w.order[1])
    w.show_pos(1)
    w.keep_best()
    assert w.session.counts() == (2, 4), w.session.counts()
    w.burst_act.setChecked(False)

    # undo whole keep-best
    w.undo()
    assert w.session.counts() == (1, 0), w.session.counts()

    # compare in a burst: sharpest pinned left, browse others, leaving the burst closes compare
    burst_b = w._burst(w.order[0])
    assert len(burst_b) == 6
    w.show_pos(2)
    pump(lambda: w._shown[1] is not None)
    w.compare_act.setChecked(True)
    assert pump(lambda: not w._pin_auto and w.pinned == w._sharpest(burst_b)), "sharpest not pinned"
    assert w.cur in burst_b and w.cur != w.pinned
    assert pump(lambda: w._shown2[1] is not None), "pinned image missing"
    w.view.zoom_to_percent(100)
    pump(timeout=0.5)
    assert not w.view2.is_fit(), "compare views not in sync"
    before_counts = w.session.counts()
    w.decide_pinned(PICK)
    pinned_changed = w.session.counts() != before_counts
    seen = set()
    for _ in range(8):
        if not w.pinned:
            break
        seen.add(w.cur)
        assert w.cur != w.pinned
        w.go(1)
        pump(timeout=0.2)
    assert w.pinned is None and w.cur not in burst_b, "compare did not close at the end of the burst"
    if pinned_changed:
        w.undo()                                   # undo pinned pick
    # single frame: pinned stays while browsing; closing continues from the right-hand photo
    w.show_pos(6)
    pump(lambda: w._shown[1] is not None)
    w.compare_act.setChecked(True)
    assert w.pinned == w.order[6] and w.pos == 7
    w.go(1)
    w.go(1)
    pump(timeout=0.3)
    assert w.pinned == w.order[6], "single-frame compare should stay open"
    last = w.cur
    w.compare_act.setChecked(False)
    assert w.cur == last and w.pinned is None

    # filters
    w.quick = {"min_rating": 4}
    w._rebuild_order()
    assert len(w.order) == 1, len(w.order)
    w.clear_filters()
    assert len(w.order) == 11

    w.show_pos(10)
    w.decide(REJECT)
    w.close()
    pump(timeout=0.5)

    picks = sorted(os.listdir(os.path.join(out, "Picks")))
    rejects = sorted(os.listdir(os.path.join(out, "Rejects")))
    print("Picks:", picks, "Rejects:", rejects)
    assert picks == ["DSC_0000.NEF", "DSC_0000.xmp"], picks
    assert rejects == ["DSC_0010.NEF"], rejects
    x = open(os.path.join(out, "Picks", "DSC_0000.xmp"), encoding="utf-8").read()
    assert 'xmp:Rating="4"' in x and 'xmp:Label="Red"' in x
    assert snapshot(inp) == before, "INPUT FOLDER CHANGED"
    assert not os.path.exists(os.path.join(tmp, "cache")) or not any(os.scandir(os.path.join(tmp, "cache"))), \
        "card cache not cleaned"
    s.clear()
    print("GUI smoke test passed")


if __name__ == "__main__":
    main()
    sys.exit(0)
