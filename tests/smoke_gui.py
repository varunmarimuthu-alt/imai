# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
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
QMessageBox.question = staticmethod(lambda *a, **k: QMessageBox.StandardButton.Yes)

from imai import mainwindow  # noqa: E402
from imai.mainwindow import MainWindow  # noqa: E402
from imai.loader import FULL  # noqa: E402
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
    def put(name, data):
        with open(os.path.join(inp, name), "wb") as f:
            f.write(data)

    for i in range(6):
        tex = "sharp" if i == 3 else "blur"
        put(f"DSC_{k:04d}.NEF", build_fake_nef("2026:12:08 07:00:01", f"{i}0", seed=k, af=False, texture=tex))
        k += 1
    put(f"DSC_{k:04d}.NEF", build_fake_nef("2026:12:08 07:05:00", "00", seed=k))
    k += 1
    for i in range(4):
        put(f"DSC_{k:04d}.NEF", build_fake_nef("2026:12:08 07:09:00", f"{i}5", seed=k, af=False))
        k += 1
    put("DSC_0000.JPG", b"jpeg to ignore")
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

    # first pass: sharp frame 3 is the burst keeper, its blurred neighbours look soft
    assert pump(lambda: w._suggest_done, 60), "first pass did not finish"
    assert w.suggest.get(w.files[3]) == "keeper", w.suggest
    assert w.suggest.get(w.files[1]) == "blurry", w.suggest
    assert w.store.sharp_loc.get(w.files[3]) is not None

    # focus point + zoom to it (frame 6 has a recorded Nikon AF area)
    w.show_pos(6)
    pump(lambda: w._shown[1] is not None)
    w._set_show_af(True)
    pump(timeout=0.3)
    assert w.view.af_center() is not None, "AF point not shown"
    w._toggle_zoom()
    pump(timeout=0.3)
    assert not w.view.is_fit() and abs(w.view.zoom_percent() - 100) < 2, w.view.zoom_percent()
    assert pump(lambda: w.store.has(w.cur, FULL)), "full-res not loaded on zoom"
    shots = os.environ.get("IMAI_SCREENSHOT_DIR")     # CI uploads these so reviewers can see the window
    if shots:
        os.makedirs(shots, exist_ok=True)
        w.grab().save(os.path.join(shots, f"smoke-{sys.platform}.png"))
    w._fit()

    # clipping overlay (RAW data unavailable for fake files -> JPEG fallback)
    w._set_show_clip(True)
    pump(timeout=1.0)
    assert w._clip_cache[1] is not None, "clip overlay not computed"
    assert pump(lambda: w.cur in w.store.rawstats, 10) and "JPEG" in w.panel.hist_caption.text()

    # focus peaking + close-up panel
    w._set_show_peak(True)
    pump(timeout=0.3)
    assert w.cur in w._peak_cache and w._peak_cache[w.cur] is not None, "peaking not computed"
    w.peak_act.setChecked(False)
    assert pump(lambda: w.panel.closeup.pixmap() is not None and not w.panel.closeup.pixmap().isNull(), 5), "no close-up"

    # hold-Space peek
    w.s.setValue("space_peek", True)
    w._apply_settings()
    w._peek(True)
    assert not w.view.is_fit()
    w._peek(False)
    assert w.view.is_fit()
    w.s.setValue("space_peek", False)
    w._apply_settings()
    w.show_pos(0)
    pump(lambda: w._shown[1] is not None)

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
    before_counts = w.session.counts()  # noqa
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

    # survey view: 3 frames, zoom each to its focus point, decide the active one, then leave
    w.show_pos(0)
    w.survey_act.setChecked(True)
    assert pump(lambda: all(v.has_image() for v in w.survey.views), 10), "survey images missing"
    assert w.survey.paths[0] == w.cur
    w._survey_zoom_toggle()
    pump(timeout=0.3)
    assert all(not v.is_fit() for v in w.survey.views), "survey zoom"
    w.go(1)
    w.go(1)
    w.go(1)
    pump(timeout=0.3)
    assert w.survey.paths[0] == w.order[3], w.survey.paths
    w.survey_act.setChecked(False)
    assert w.stack.currentWidget() is w.views

    # apply first-pass suggestions, then undo them in one go
    counts0 = w.session.counts()
    natural = list(w.order)
    w.apply_suggestions(confirm=False)
    assert w.session.counts()[1] > counts0[1], "nothing rejected"
    soft = [p for p in w.files if w.tail.get(p) == "first"]
    assert soft and w.order[-len(soft):] == soft, "soft frames not moved to the end"
    assert all(w._state(p) == REJECT for p in soft)
    from imai.widgets import BORDER_ROLE
    assert w.strip.item(len(w.order) - 1).data(BORDER_ROLE) == "reject"
    w.undo()
    assert w.session.counts() == counts0, (w.session.counts(), counts0)
    assert w.order == natural and not w.tail, "undo did not restore the order"

    # last pass auto-cull: a softer duplicate pick moves to the end, still picked, dashed red
    w.show_pos(w.order.index(w.files[3]))
    w.decide(PICK, advance=False)
    w.show_pos(w.order.index(w.files[1]))
    w.decide(PICK, advance=False)
    w._compute_last_pass()
    assert w.move_lastpass_to_end() >= 1
    assert w.files[1] in w.order[-3:] and w._state(w.files[1]) == PICK
    assert w._border(w.files[1]) == "culled" and w._border(w.files[3]) == "pick"
    w.undo()
    w.undo()
    assert w.files[1] not in w.tail, w.tail
    w.tail = {}
    w.flags = {}
    w._rebuild_order()

    # last pass flags undecided frames
    w.run_last_pass()
    assert w.flags, "last pass found nothing"

    # card import with backup + rename (no culling afterwards)
    imp_dest, imp_bak = os.path.join(tmp, "imported"), os.path.join(tmp, "backup")
    for k_, v_ in {"import_src": inp, "import_dest": imp_dest, "import_backup": imp_bak, "import_use_backup": True,
                   "import_template": "{date}_{name}", "import_dated": True, "import_cull": False}.items():
        w.s.setValue(k_, v_)
    mainwindow.ImportDialog.exec = lambda self: 1
    w.import_card()
    assert pump(lambda: w.importer is not None and w.importer.isFinished(), 30), "import did not finish"
    pump(timeout=0.3)
    got = sorted(os.listdir(os.path.join(imp_dest, "2026-12-08")))
    assert len(got) == 11 and got[0] == "20261208_DSC_0000.NEF", got
    assert sorted(os.listdir(os.path.join(imp_bak, "2026-12-08"))) == got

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
    with open(os.path.join(out, "Picks", "DSC_0000.xmp"), encoding="utf-8") as f:
        x = f.read()
    assert 'xmp:Rating="4"' in x and 'xmp:Label="Red"' in x
    after = snapshot(inp)
    if after != before:
        print("ADDED:", sorted(set(after) - set(before)), "REMOVED:", sorted(set(before) - set(after)),
              "CHANGED:", sorted(k for k in before if k in after and before[k] != after[k]))
        for k in sorted(set(after) - set(before)):
            fp = os.path.join(inp, k)
            with open(fp, "rb") as f:
                print(k, os.path.getsize(fp), f.read(300))
    assert after == before, "INPUT FOLDER CHANGED"
    assert not os.path.exists(os.path.join(tmp, "cache")) or not any(os.scandir(os.path.join(tmp, "cache"))), \
        "card cache not cleaned"
    s.clear()
    print("GUI smoke test passed")


if __name__ == "__main__":
    main()
    sys.exit(0)
