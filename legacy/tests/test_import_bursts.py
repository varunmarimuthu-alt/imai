# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Card import (copy + backup + rename, re-run skips) and burst grouping."""
import os

from conftest import snapshot, write


def test_group_bursts():
    from imai.background import group_bursts
    metas = {f"f{i}": {"date_original": f"2026:12:08 07:00:{i // 10:02d}", "subsec": str((i % 10) * 10).zfill(2),
                       "model": "Z8"} for i in range(25)}
    metas["f12"]["date_original"] = "2026:12:08 07:00:09"     # a frame out of step splits the run
    groups = group_bursts([f"f{i}" for i in range(25)], metas, 1.0)
    assert [len(g) for g in groups] == [12, 1, 12]


def test_import_card(tmp_path, qapp):
    from imai.importer import ImportWorker
    from test_rawfile import build_fake_nef
    card = str(tmp_path / "card")
    dcim = os.path.join(card, "DCIM", "100NZ8_")
    for i in range(3):
        write(os.path.join(dcim, f"DSC_{i:04d}.NEF"), build_fake_nef(f"2026:12:08 07:15:3{i}", "00", seed=i))
    write(os.path.join(dcim, "DSC_0001.xmp"), "x")
    write(os.path.join(dcim, "DSC_0002.JPG"), b"j")
    before = snapshot(card)
    dest, bak = str(tmp_path / "work"), str(tmp_path / "backup")

    res: dict = {}
    w = ImportWorker(card, dest, bak, "{date}_{seq}_{name}", True, False, True)
    w.done.connect(res.update)
    w.run()
    day = os.path.join(dest, "2026-12-08")
    assert sorted(os.listdir(day)) == ["20261208_0001_DSC_0000.NEF", "20261208_0002_DSC_0001.NEF",
                                       "20261208_0002_DSC_0001.xmp", "20261208_0003_DSC_0002.NEF"]
    assert sorted(os.listdir(os.path.join(bak, "2026-12-08"))) == sorted(os.listdir(day))

    res.clear()
    w.run()                                                   # second run copies nothing
    assert res["skipped"] == 3 and res["copied"] == 0
    assert snapshot(card) == before, "card changed"
